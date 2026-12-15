use std::time::Duration;

use anyhow::Result;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    clean_html, compute_unit_price, derive_tags, join_non_empty, parse_price_from_text, parse_size,
    parse_unit_price_text,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const BASE: &str = "https://api.aldi-suisse.ch";
const UA: &str = "ALDI iOS App CH 9.2614.1 8";

pub struct AldiChAdapter {
    service_point: String,
}

impl AldiChAdapter {
    pub fn new(service_point: String) -> Self {
        Self { service_point }
    }
}

impl MarketAdapter for AldiChAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: "ch:aldi".to_string(),
            chain: "aldi".to_string(),
            country: "CH".to_string(),
            currency: "CHF".to_string(),
            display_name: "Aldi Suisse (CH)".to_string(),
            region_code: Some(self.service_point.clone()),
            website_url: Some("https://www.aldi-suisse.ch/de/aktionen.html".to_string()),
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
            headers.insert(USER_AGENT, HeaderValue::from_static(UA));
            headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
            headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("de_CH"));

            let page_size = 60usize;
            let mut offset = 0usize;
            let mut offers = Vec::new();

            while offers.len() < max_items {
                let url = format!(
                    "{BASE}/v3/product-search?q=&servicePoint={}&serviceType=walk-in&onlyPromotion=true&offset={offset}&limit={page_size}",
                    self.service_point
                );
                let res = client.get_json(&url, headers.clone()).await?;
                let list = res
                    .get("data")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if list.is_empty() {
                    break;
                }

                for raw in &list {
                    if let Some(o) = normalize_aldi_product(raw) {
                        offers.push(o);
                        if offers.len() >= max_items {
                            break;
                        }
                    }
                }

                let total = res
                    .pointer("/meta/pagination/totalCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                offset += page_size;
                if offset >= total {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }

            Ok(offers)
        })
    }
}

fn normalize_aldi_product(raw: &Value) -> Option<ScrapedOffer> {
    let sku = raw.get("sku").and_then(Value::as_str)?.to_string();
    let name = raw.get("name").and_then(Value::as_str)?.trim().to_string();
    if name.is_empty() {
        return None;
    }

    let price_obj = raw.get("price")?;
    let amount_rappen = price_obj
        .get("amount")
        .or_else(|| price_obj.get("amountRelevant"))
        .and_then(Value::as_f64)?;
    let price = (amount_rappen / 100.0 * 100.0).round() / 100.0;
    if price <= 0.0 {
        return None;
    }

    let was_display = price_obj
        .get("wasPriceDisplay")
        .and_then(Value::as_str)
        .map(str::to_string);
    let regular_price = was_display
        .as_deref()
        .and_then(parse_price_from_text)
        .filter(|r| *r > price);

    let discount_pct = regular_price.map(|r| (((r - price) / r) * 1000.0).round() / 10.0);

    let size_raw = raw
        .get("sellingSize")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let parsed_size = size_raw
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));

    let unit_price_raw = price_obj
        .get("comparisonDisplay")
        .or_else(|| price_obj.get("perUnitDisplay"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let (unit_price, unit_price_base) = unit_price_raw
        .as_deref()
        .and_then(parse_unit_price_text)
        .or_else(|| parsed_size.as_ref().and_then(|s| compute_unit_price(price, s)))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let brand = raw
        .get("brandName")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let categories: Vec<String> = raw
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let category_root = categories.first().cloned();
    let category_path = if categories.is_empty() {
        None
    } else {
        Some(categories.join(" > "))
    };
    let category_code = raw
        .get("categories")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|c| c.get("id").and_then(Value::as_str))
        .map(str::to_string);

    let badge_texts: Vec<String> = raw
        .get("badges")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .flat_map(|b| {
                    b.get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
                .filter_map(|i| i.get("displayText").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let slug = raw
        .get("urlSlugText")
        .and_then(Value::as_str)
        .unwrap_or(&sku);
    let image_url = raw
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|asset| asset.get("url").and_then(Value::as_str))
        .map(|u| u.replace("{width}", "400").replace("{slug}", slug));

    let product_url = raw
        .get("urlSlugText")
        .and_then(Value::as_str)
        .map(|sl| format!("https://www.aldi-suisse.ch/de/p.{sl}.{sku}.html"));

    let explicit_alcohol = raw.get("alcohol").is_some_and(|v| !v.is_null() && v != &Value::Bool(false));
    let derived = derive_tags(
        &name,
        brand.as_deref(),
        category_path.as_deref(),
        &badge_texts,
        false,
        false,
        false,
        false,
        false,
        explicit_alcohol,
    );

    let on_sale_date = raw
        .get("onSaleDate")
        .and_then(Value::as_str)
        .map(str::to_string);
    let on_sale_display = raw
        .get("onSaleDateDisplay")
        .and_then(Value::as_str)
        .map(str::to_string);
    let savings_display = price_obj
        .get("savingsDisplay")
        .and_then(Value::as_str)
        .map(str::to_string);

    let promo_badge = savings_display
        .clone()
        .or_else(|| discount_pct.map(|p| format!("-{p:.0}%")))
        .or_else(|| badge_texts.first().cloned())
        .or_else(|| if on_sale_date.is_some() { Some("Aktion".to_string()) } else { None });

    let promo_type = if regular_price.is_some() {
        Some("price_discount".to_string())
    } else {
        Some("special_offer".to_string())
    };

    let bottle_deposit = price_obj
        .get("bottleDeposit")
        .and_then(Value::as_f64)
        .filter(|d| *d > 0.0)
        .map(|d| d / 100.0);

    let age_restriction = raw
        .get("ageRestriction")
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));

    Some(ScrapedOffer {
        external_id: sku,
        secondary_id: raw.get("abstractSku").and_then(Value::as_str).map(str::to_string),
        name,
        description: raw
            .get("description")
            .and_then(Value::as_str)
            .map(clean_html)
            .filter(|s| !s.is_empty()),
        brand,
        category_root,
        category_path,
        category_code,
        size_raw,
        size_value: parsed_size.as_ref().map(|s| s.value),
        size_unit: parsed_size.as_ref().map(|s| s.unit.clone()),
        base_quantity_g_or_ml: parsed_size.as_ref().and_then(|s| s.base_quantity_g_or_ml),
        multipack_count: parsed_size.as_ref().and_then(|s| s.multipack_count),
        image_url,
        product_url,
        labels: join_non_empty(&badge_texts),
        tags: derived.tags_csv,
        is_organic: derived.is_organic,
        is_vegan: derived.is_vegan,
        is_vegetarian: derived.is_vegetarian,
        is_gluten_free: derived.is_gluten_free,
        is_lactose_free: derived.is_lactose_free,
        is_regional: derived.is_regional,
        is_alcohol: derived.is_alcohol,
        age_restriction,
        is_in_store: true,
        is_purchasable: !raw.get("notForSale").and_then(Value::as_bool).unwrap_or(false),
        energy_class: raw.get("energyClass").and_then(Value::as_str).map(str::to_string),
        bottle_deposit,
        campaign_title: Some("Aldi Suisse Aktionen".to_string()),
        price,
        regular_price,
        currency: "CHF".to_string(),
        discount_pct,
        unit_price,
        unit_price_base,
        unit_price_raw,
        promo_type,
        promo_badge,
        promo_description: was_display.map(|w| format!("Statt {w}")),
        min_quantity: raw.get("quantityMin").and_then(Value::as_i64).filter(|q| *q > 1),
        max_quantity: raw.get("quantityMax").and_then(Value::as_i64),
        valid_from: on_sale_date,
        valid_text: on_sale_display,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_aldi_rappen_was_price_and_asset_template() {
        let raw = json!({
            "sku": "000000000000294387",
            "abstractSku": "000000000000294387A",
            "name": "Jumpy's Paprika",
            "brandName": "CHIO",
            "urlSlugText": "chio-jumpy-s-paprika",
            "sellingSize": "300 g",
            "onSaleDate": "2026-12-07",
            "onSaleDateDisplay": "verfügbar seit 07.12.2026",
            "notForSale": false,
            "price": {
                "amount": 350,
                "wasPriceDisplay": "CHF 5.00",
                "comparisonDisplay": "CHF 1.17/100 g",
                "bottleDeposit": 0
            },
            "categories": [
                {"id": "1", "name": "Süssigkeiten & Snacks"},
                {"id": "2", "name": "Chips"}
            ],
            "assets": [
                {"url": "https://dm.emea.cms.aldi.cx/scaleWidth/{width}/abc/{slug}"}
            ],
            "badges": [
                {"items": [{"displayText": "Super Deal"}]}
            ]
        });

        let o = normalize_aldi_product(&raw).unwrap();
        assert_eq!(o.external_id, "000000000000294387");
        assert_eq!(o.price, 3.50);
        assert_eq!(o.regular_price, Some(5.00));
        assert_eq!(o.discount_pct, Some(30.0));
        assert_eq!(o.unit_price, Some(11.7));
        assert_eq!(o.unit_price_base.as_deref(), Some("kg"));
        assert_eq!(
            o.image_url.as_deref(),
            Some("https://dm.emea.cms.aldi.cx/scaleWidth/400/abc/chio-jumpy-s-paprika")
        );
        assert_eq!(o.valid_from.as_deref(), Some("2026-12-07"));
        assert_eq!(o.promo_type.as_deref(), Some("price_discount"));
    }
}
