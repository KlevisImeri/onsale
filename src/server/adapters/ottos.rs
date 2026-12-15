use std::collections::HashSet;
use std::time::Duration;

use anyhow::Result;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    clean_html, compute_unit_price, derive_tags, join_non_empty, parse_size, parse_unit_price_text,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const BASE: &str = "https://api.ottos.ch/occ/v2/ottos";
const IMAGE_BASE: &str = "https://api.ottos.ch";
const UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.3 Mobile/15E1";
const FIELDS: &str = "products(code,name,brand,description,url,unitName,purchasable,onlyOnline,numberOfReviews,productLabels,categories(name,code,excludeFromProductBreadcrumb),price(FULL),insteadOfPrice(FULL),basePrice(FULL),images(DEFAULT),stock(FULL)),pagination(DEFAULT)";

pub struct OttosChAdapter;

impl OttosChAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl MarketAdapter for OttosChAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: "ch:ottos".to_string(),
            chain: "ottos".to_string(),
            country: "CH".to_string(),
            currency: "CHF".to_string(),
            display_name: "OTTO'S (CH)".to_string(),
            region_code: Some("CH".to_string()),
            website_url: Some("https://www.ottos.ch/de/supermarkt-weine/c/m_10000".to_string()),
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
            headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
            headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("de-CH,de;q=0.9"));

            let roots = ["m_10000", "m_20000", "m_30000"];
            let mut offers = Vec::new();
            let mut seen = HashSet::new();

            for cat in roots {
                if offers.len() >= max_items {
                    break;
                }
                for page in 0..4usize {
                    if offers.len() >= max_items {
                        break;
                    }
                    let url = format!(
                        "{BASE}/products/search?query=:relevance:category:{cat}:priceLabels:priceDiscount&pageSize=80&currentPage={page}&lang=de&curr=CHF&fields={FIELDS}"
                    );
                    let res = match client.get_json(&url, headers.clone()).await {
                        Ok(v) => v,
                        Err(e) => {
                            tracing::warn!("ottos category {cat} page {page} failed: {e}");
                            break;
                        }
                    };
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
                        if let Some(o) = normalize_ottos_product(raw) {
                            offers.push(o);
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
            }

            Ok(offers)
        })
    }
}

fn normalize_ottos_product(raw: &Value) -> Option<ScrapedOffer> {
    let code = raw.get("code").and_then(Value::as_str)?.to_string();
    let name = clean_html(raw.get("name").and_then(Value::as_str)?);
    if name.is_empty() {
        return None;
    }

    let price = raw
        .pointer("/price/value")
        .and_then(Value::as_f64)
        .filter(|v| *v > 0.0)?;
    let regular_price = raw
        .pointer("/insteadOfPrice/value")
        .and_then(Value::as_f64)
        .filter(|v| *v > price);
    // Keep only genuine discounts on Otto's
    let regular = regular_price?;
    let discount_pct = Some((((regular - price) / regular) * 1000.0).round() / 10.0);

    let brand = raw
        .get("brand")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let description = raw
        .get("description")
        .and_then(Value::as_str)
        .map(clean_html)
        .filter(|s| !s.is_empty());

    let cats: Vec<String> = raw
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|c| !c.get("excludeFromProductBreadcrumb").and_then(Value::as_bool).unwrap_or(false))
                .filter_map(|c| c.get("name").and_then(Value::as_str))
                .filter(|n| !matches!(*n, "Root" | "Shop"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let category_root = cats.first().cloned();
    let category_path = if cats.is_empty() { None } else { Some(cats.join(" > ")) };
    let category_code = raw
        .get("categories")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|c| c.get("code").and_then(Value::as_str))
        .map(str::to_string);

    let label_texts: Vec<String> = raw
        .get("productLabels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|l| {
                    l.pointer("/message/raw")
                        .or_else(|| l.pointer("/message/key"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    let size_raw = raw
        .get("unitName")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let parsed_size = size_raw
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));

    let base_price_raw = raw.get("basePrice").and_then(|bp| {
        let val = bp.get("value").and_then(Value::as_f64)?;
        let amt = bp.get("amount").and_then(Value::as_str).unwrap_or("St");
        Some(format!("CHF {val:.2}/{amt}"))
    });
    let (unit_price, unit_price_base) = base_price_raw
        .as_deref()
        .and_then(parse_unit_price_text)
        .or_else(|| parsed_size.as_ref().and_then(|s| compute_unit_price(price, s)))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let image_url = raw.get("images").and_then(Value::as_array).and_then(|imgs| {
        let chosen = imgs
            .iter()
            .find(|i| {
                i.get("imageType").and_then(Value::as_str) == Some("PRIMARY")
                    && i.get("format").and_then(Value::as_str) == Some("product-main")
            })
            .or_else(|| imgs.first())?;
        let u = chosen.get("url").and_then(Value::as_str)?;
        Some(if u.starts_with("http") {
            u.to_string()
        } else {
            format!("{IMAGE_BASE}{u}")
        })
    });

    let product_url = raw.get("url").and_then(Value::as_str).map(|u| {
        if u.starts_with("http") {
            u.to_string()
        } else {
            format!("https://www.ottos.ch/de{u}")
        }
    });

    let derived = derive_tags(
        &name,
        brand.as_deref(),
        category_path.as_deref(),
        &label_texts,
        false,
        false,
        false,
        false,
        false,
        false,
    );

    let stock_status = raw
        .pointer("/stock/stockLevelStatus")
        .and_then(Value::as_str)
        .map(str::to_string);
    let is_online_only = raw.get("onlyOnline").and_then(Value::as_bool).unwrap_or(false);
    let is_purchasable = raw.get("purchasable").and_then(Value::as_bool).unwrap_or(true);
    let rating_count = raw.get("numberOfReviews").and_then(Value::as_i64).filter(|n| *n > 0);

    Some(ScrapedOffer {
        external_id: code,
        name,
        description,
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
        labels: join_non_empty(&label_texts),
        tags: derived.tags_csv,
        is_organic: derived.is_organic,
        is_vegan: derived.is_vegan,
        is_vegetarian: derived.is_vegetarian,
        is_gluten_free: derived.is_gluten_free,
        is_lactose_free: derived.is_lactose_free,
        is_regional: derived.is_regional,
        is_alcohol: derived.is_alcohol,
        is_online_only,
        is_in_store: !is_online_only,
        is_purchasable,
        stock_status,
        rating_count,
        campaign_title: Some("OTTO'S Aktionen".to_string()),
        price,
        regular_price: Some(regular),
        currency: "CHF".to_string(),
        discount_pct,
        unit_price,
        unit_price_base,
        unit_price_raw: base_price_raw,
        promo_type: Some("price_discount".to_string()),
        promo_badge: discount_pct.map(|p| format!("-{p:.0}%")),
        promo_description: Some(format!("Statt CHF {regular:.2}")),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_ottos_strips_html_and_prefixes_image_base() {
        let raw = json!({
            "code": "438099",
            "name": "<em>Olivenöl</em> Extra Vergine 1 l",
            "brand": "Bertolli",
            "description": "<p>Kaltgepresst &amp; mild</p>",
            "url": "/p/438099",
            "purchasable": true,
            "price": {"value": 9.95},
            "insteadOfPrice": {"value": 19.90},
            "categories": [
                {"code": "M_ROOT", "name": "Root"},
                {"code": "M_SHOP", "name": "Shop"},
                {"code": "m_10000", "name": "Supermarkt & Weine"},
                {"code": "m_10110", "name": "Öle"}
            ],
            "images": [
                {"imageType": "PRIMARY", "format": "product-main", "url": "/medias/img-438099.jpg"}
            ],
            "stock": {"stockLevelStatus": "inStock"}
        });

        let o = normalize_ottos_product(&raw).unwrap();
        assert_eq!(o.external_id, "438099");
        assert_eq!(o.name, "Olivenöl Extra Vergine 1 l");
        assert_eq!(o.description.as_deref(), Some("Kaltgepresst & mild"));
        assert_eq!(o.discount_pct, Some(50.0));
        assert_eq!(o.category_root.as_deref(), Some("Supermarkt & Weine"));
        assert_eq!(o.category_path.as_deref(), Some("Supermarkt & Weine > Öle"));
        assert_eq!(
            o.image_url.as_deref(),
            Some("https://api.ottos.ch/medias/img-438099.jpg")
        );
        assert_eq!(o.product_url.as_deref(), Some("https://www.ottos.ch/de/p/438099"));
        assert_eq!(o.unit_price, Some(9.95));
        assert_eq!(o.unit_price_base.as_deref(), Some("l"));
    }

    #[test]
    fn skips_ottos_without_real_discount() {
        let raw = json!({
            "code": "1",
            "name": "No Discount",
            "price": {"value": 10.0},
            "insteadOfPrice": {"value": 10.0}
        });
        assert!(normalize_ottos_product(&raw).is_none());
    }
}
