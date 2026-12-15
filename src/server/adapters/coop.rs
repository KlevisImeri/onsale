use std::collections::HashSet;
use std::time::Duration;

use anyhow::Result;
use chrono::{Datelike, Duration as ChronoDuration, Utc};
use chrono_tz::Europe::Zurich;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    compute_unit_price, derive_tags, join_non_empty, parse_percent_from_text, parse_size,
    parse_unit_price_text,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const BASE: &str = "https://www.coop.ch/rest/v2/coopathome";
const DEFAULT_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";

pub struct CoopChAdapter {
    user_agent: String,
}

impl CoopChAdapter {
    pub fn new(user_agent: Option<String>) -> Self {
        Self {
            user_agent: user_agent.unwrap_or_else(|| DEFAULT_UA.to_string()),
        }
    }
}

fn next_sunday_zurich() -> String {
    let today = Utc::now().with_timezone(&Zurich).date_naive();
    let days_until_sun = (7 - today.weekday().number_from_monday()) as i64;
    let sun = today + ChronoDuration::days(days_until_sun);
    sun.format("%Y-%m-%d").to_string()
}

fn monday_zurich() -> String {
    let today = Utc::now().with_timezone(&Zurich).date_naive();
    let days_since_mon = (today.weekday().number_from_monday() - 1) as i64;
    let mon = today - ChronoDuration::days(days_since_mon);
    mon.format("%Y-%m-%d").to_string()
}

impl MarketAdapter for CoopChAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: "ch:coop".to_string(),
            chain: "coop".to_string(),
            country: "CH".to_string(),
            currency: "CHF".to_string(),
            display_name: "Coop (CH)".to_string(),
            region_code: Some("CH".to_string()),
            website_url: Some("https://www.coop.ch/de/aktionen/c/m_1011".to_string()),
            enabled: true,
        }
    }

    fn fetch_offers<'a>(
        &'a self,
        client: &'a HttpClient,
        max_items: usize,
    ) -> BoxFuture<'a, Result<Vec<ScrapedOffer>>> {
        Box::pin(async move {
            let mut headers = HeaderMap::new();
            headers.insert(USER_AGENT, HeaderValue::from_str(&self.user_agent)?);
            headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
            headers.insert(
                ACCEPT_LANGUAGE,
                HeaderValue::from_static("de-CH,de;q=0.9,en;q=0.8"),
            );

            let valid_from = monday_zurich();
            let valid_to = next_sunday_zurich();
            let page_size = 100usize;
            let max_pages = (max_items / page_size).max(1) + 2;

            let mut offers = Vec::new();
            let mut seen = HashSet::new();

            for page in 0..max_pages {
                if offers.len() >= max_items {
                    break;
                }
                let url = format!(
                    "{BASE}/products/category/m_1011?currentPage={page}&pageSize={page_size}&query=availableOnline:false&language=de"
                );
                let res = client.get_json(&url, headers.clone()).await?;
                let products = res
                    .get("products")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if products.is_empty() {
                    break;
                }

                for raw in &products {
                    let code = match raw.get("code").and_then(Value::as_str) {
                        Some(c) if !c.is_empty() => c.to_string(),
                        _ => continue,
                    };
                    if !seen.insert(code) {
                        continue;
                    }
                    if let Some(offer) = normalize_coop_product(raw, &valid_from, &valid_to) {
                        offers.push(offer);
                        if offers.len() >= max_items {
                            break;
                        }
                    }
                }

                let total_pages = res
                    .pointer("/pagination/totalPages")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as usize;
                if page + 1 >= total_pages {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }

            Ok(offers)
        })
    }
}

fn normalize_coop_product(raw: &Value, valid_from: &str, valid_to: &str) -> Option<ScrapedOffer> {
    let code = raw.get("code").and_then(Value::as_str)?.to_string();
    let name = raw
        .get("title")
        .or_else(|| raw.get("name"))
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if name.is_empty() {
        return None;
    }

    let price = raw
        .pointer("/price/value")
        .and_then(Value::as_f64)
        .filter(|v| *v > 0.0)?;
    let regular_price = raw
        .pointer("/originalPrice/value")
        .and_then(Value::as_f64)
        .filter(|v| *v > price);

    let has_promo = raw.get("hasPromotion").and_then(Value::as_bool).unwrap_or(false);
    let week_promo = raw.get("weekPromotion").and_then(Value::as_bool).unwrap_or(false);
    let weekend_promo = raw.get("weekendPromotion").and_then(Value::as_bool).unwrap_or(false);
    let weekstart_promo = raw.get("weekstartPromotion").and_then(Value::as_bool).unwrap_or(false);
    let butcher_hit = raw.get("butcherHitPromotion").and_then(Value::as_bool).unwrap_or(false);
    let assortment_hit = raw.get("assortmentHitPromotion").and_then(Value::as_bool).unwrap_or(false);
    let megastore_promo = raw.get("megaStorePromotion").and_then(Value::as_bool).unwrap_or(false);
    let superprice = raw.get("superprice").and_then(Value::as_bool).unwrap_or(false);

    let list_promos: Vec<String> = raw
        .get("listPromotions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let is_real_promo = regular_price.is_some()
        || has_promo
        || week_promo
        || weekend_promo
        || weekstart_promo
        || butcher_hit
        || assortment_hit
        || !list_promos.is_empty();
    if !is_real_promo {
        return None;
    }

    let explicit_pct = raw
        .get("discountPercentage")
        .and_then(Value::as_f64)
        .filter(|v| *v > 0.0);
    let discount_pct = explicit_pct
        .or_else(|| {
            list_promos
                .iter()
                .find_map(|s| parse_percent_from_text(s))
        })
        .or_else(|| {
            regular_price.map(|r| (((r - price) / r) * 1000.0).round() / 10.0)
        });

    let promo_type = if butcher_hit {
        Some("butcher_hit".to_string())
    } else if weekend_promo {
        Some("weekend_promo".to_string())
    } else if weekstart_promo {
        Some("weekstart_promo".to_string())
    } else if week_promo {
        Some("week_promo".to_string())
    } else if assortment_hit {
        Some("assortment_hit".to_string())
    } else if megastore_promo {
        Some("megastore_promo".to_string())
    } else if superprice {
        Some("superprice".to_string())
    } else {
        Some("promotion".to_string())
    };

    let promo_badge = list_promos.first().cloned().or_else(|| {
        discount_pct.map(|p| format!("-{p:.0}%"))
    });
    let promo_description = if list_promos.len() > 1 {
        Some(list_promos.join(" · "))
    } else {
        raw.pointer("/selectedPromotion/text")
            .and_then(Value::as_str)
            .map(str::to_string)
    };

    let content = raw.get("content").and_then(Value::as_str);
    let content_unit = raw.get("contentUnit").and_then(Value::as_str);
    let size_raw = match (content, content_unit) {
        (Some(c), Some(u)) if !c.is_empty() && !u.is_empty() => Some(format!("{c} {u}")),
        (Some(c), _) if !c.is_empty() => Some(c.to_string()),
        _ => None,
    };
    let parsed_size = size_raw
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));

    let base_price_val = raw.pointer("/basePrice/value").and_then(Value::as_f64);
    let base_cap = raw.get("baseCapacity").and_then(Value::as_str);
    let base_unit = raw.get("basePriceUnit").and_then(Value::as_str);
    let unit_price_raw = match (base_price_val, base_cap, base_unit) {
        (Some(v), Some(cap), Some(u)) => Some(format!("CHF {v:.2}/{cap}{u}")),
        (Some(v), None, Some(u)) => Some(format!("CHF {v:.2}/{u}")),
        _ => None,
    };
    let (unit_price, unit_price_base) = unit_price_raw
        .as_deref()
        .and_then(parse_unit_price_text)
        .or_else(|| parsed_size.as_ref().and_then(|s| compute_unit_price(price, s)))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let cat_tracking = raw
        .get("categoryPathForTracking")
        .and_then(Value::as_str)
        .map(|s| s.split('/').collect::<Vec<_>>());
    let primary_cat_name = raw
        .pointer("/primaryCategory/name")
        .and_then(Value::as_str)
        .map(str::to_string);
    let category_path = cat_tracking
        .as_ref()
        .map(|parts| parts.join(" > "))
        .or_else(|| primary_cat_name.clone());
    let category_root = primary_cat_name.or_else(|| {
        cat_tracking
            .as_ref()
            .and_then(|parts| parts.get(1).or(parts.first()))
            .map(|s| s.to_string())
    });
    let category_code = raw
        .pointer("/primaryCategory/id")
        .and_then(Value::as_str)
        .map(str::to_string);

    let labels_vec: Vec<String> = raw
        .get("labels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    l.as_str()
                        .or_else(|| l.get("name").and_then(Value::as_str))
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    let is_vegan = raw.get("vegan").and_then(Value::as_bool).unwrap_or(false);
    let is_vegetarian = raw.get("vegetarian").and_then(Value::as_bool).unwrap_or(false);
    let is_gluten_free = raw.get("glutenFree").and_then(Value::as_bool).unwrap_or(false);
    let is_lactose_free = raw.get("lactoseFree").and_then(Value::as_bool).unwrap_or(false);
    let is_regional = raw.get("regionalProduct").and_then(Value::as_bool).unwrap_or(false);
    let is_wine = raw.get("wine").and_then(Value::as_bool).unwrap_or(false)
        || raw.get("exclusiveWine").and_then(Value::as_bool).unwrap_or(false);

    let derived = derive_tags(
        &name,
        None,
        category_path.as_deref(),
        &labels_vec,
        is_vegan,
        is_vegetarian,
        is_gluten_free,
        is_lactose_free,
        is_regional,
        is_wine,
    );

    let image_url = raw
        .get("images")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|i| i.get("url").and_then(Value::as_str))
        .map(str::to_string);

    let product_url = Some(format!("https://www.coop.ch/de/p/{code}"));
    let gtin = raw.get("ean").and_then(Value::as_str).map(str::to_string);
    let origin = raw
        .get("originText")
        .or_else(|| raw.get("fishOrigin"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let available = raw.get("available").and_then(Value::as_bool).unwrap_or(true);
    let is_online_only = raw
        .get("onlyOnlinePromotion")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_purchasable = raw
        .get("purchasable")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let is_variable_weight = raw
        .get("variableAmount")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let average_rating = raw
        .get("averageRating")
        .and_then(Value::as_f64)
        .filter(|r| *r > 0.0);
    let rating_count = raw.get("numberOfRatings").and_then(Value::as_i64);
    let max_quantity = raw.get("maxQuantity").and_then(Value::as_i64);

    Some(ScrapedOffer {
        external_id: code,
        gtin,
        name,
        category_root,
        category_path,
        category_code,
        size_raw,
        size_value: parsed_size.as_ref().map(|s| s.value),
        size_unit: parsed_size.as_ref().map(|s| s.unit.clone()),
        base_quantity_g_or_ml: parsed_size.as_ref().and_then(|s| s.base_quantity_g_or_ml),
        multipack_count: parsed_size.as_ref().and_then(|s| s.multipack_count),
        origin,
        image_url,
        product_url,
        labels: join_non_empty(&labels_vec),
        tags: derived.tags_csv,
        is_organic: derived.is_organic,
        is_vegan: derived.is_vegan,
        is_vegetarian: derived.is_vegetarian,
        is_gluten_free: derived.is_gluten_free,
        is_lactose_free: derived.is_lactose_free,
        is_regional: derived.is_regional,
        is_alcohol: derived.is_alcohol,
        is_variable_weight,
        is_online_only,
        is_in_store: !is_online_only,
        is_purchasable,
        stock_status: Some(if available { "inStock" } else { "outOfStock" }.to_string()),
        average_rating,
        rating_count,
        campaign_title: Some("Coop Aktuelle Highlights".to_string()),
        price,
        regular_price,
        currency: "CHF".to_string(),
        discount_pct,
        unit_price,
        unit_price_base,
        unit_price_raw,
        promo_type,
        promo_badge,
        promo_description,
        max_quantity,
        valid_from: Some(valid_from.to_string()),
        valid_to: Some(valid_to.to_string()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_coop_promo_with_dietary_flags() {
        let raw = json!({
            "code": "3853853",
            "ean": "7610845001234",
            "title": "Naturaplan Bio Peperoni Mix",
            "price": {"value": 2.95},
            "originalPrice": {"value": 3.95},
            "discountPercentage": 25.0,
            "hasPromotion": true,
            "weekPromotion": true,
            "listPromotions": ["25%"],
            "content": "500",
            "contentUnit": "g",
            "baseCapacity": "100",
            "basePrice": {"value": 0.59},
            "basePriceUnit": "g",
            "categoryPathForTracking": "lebensmittel/fruechte-gemuese/peperoni",
            "primaryCategory": {"id": "m_001", "name": "Gemüse"},
            "labels": [{"id": "LABEL_ZBIO", "name": "Bio"}],
            "vegan": true,
            "glutenFree": true,
            "lactoseFree": true,
            "originText": "Spanien",
            "averageRating": 4.5,
            "numberOfRatings": 18,
            "images": [{"url": "https://www.coop.ch/img/3853853.jpg"}]
        });
        let o = normalize_coop_product(&raw, "2026-12-14", "2026-12-20").unwrap();
        assert_eq!(o.external_id, "3853853");
        assert_eq!(o.price, 2.95);
        assert_eq!(o.regular_price, Some(3.95));
        assert_eq!(o.discount_pct, Some(25.0));
        assert_eq!(o.unit_price, Some(5.9));
        assert_eq!(o.unit_price_base.as_deref(), Some("kg"));
        assert!(o.is_organic);
        assert!(o.is_vegan);
        assert!(o.is_gluten_free);
        assert!(o.is_lactose_free);
        assert_eq!(o.promo_type.as_deref(), Some("week_promo"));
        assert_eq!(o.origin.as_deref(), Some("Spanien"));
        assert_eq!(o.average_rating, Some(4.5));
        assert_eq!(o.rating_count, Some(18));
    }

    #[test]
    fn skips_non_promotional_coop_item() {
        let raw = json!({
            "code": "999",
            "title": "Regular Item",
            "price": {"value": 5.00},
            "hasPromotion": false
        });
        assert!(normalize_coop_product(&raw, "2026-12-14", "2026-12-20").is_none());
    }
}
