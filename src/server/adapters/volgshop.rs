use anyhow::Result;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::Value;

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    clean_html, compute_unit_price, derive_tags, join_non_empty, parse_size, parse_unit_price_text,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const BASE: &str = "https://www.volgshop.ch";

pub struct VolgshopChAdapter;

impl VolgshopChAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl MarketAdapter for VolgshopChAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: "ch:volgshop".to_string(),
            chain: "volgshop".to_string(),
            country: "CH".to_string(),
            currency: "CHF".to_string(),
            display_name: "Volgshop (CH)".to_string(),
            region_code: Some("CH".to_string()),
            website_url: Some("https://www.volgshop.ch".to_string()),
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
            headers.insert(USER_AGENT, HeaderValue::from_static("Mozilla/5.0 (compatible; onsale/0.1)"));
            headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
            headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("de-CH,de;q=0.9"));

            let mut offers = Vec::new();
            let per_page = 100usize;
            for page in 1..=5usize {
                if offers.len() >= max_items {
                    break;
                }
                let url = format!(
                    "{BASE}/wp-json/wc/store/v1/products?on_sale=true&per_page={per_page}&page={page}"
                );
                let res = client.get_json(&url, headers.clone()).await?;
                let list = match res.as_array() {
                    Some(arr) if !arr.is_empty() => arr,
                    _ => break,
                };
                for raw in list {
                    if let Some(o) = normalize_volgshop_product(raw) {
                        offers.push(o);
                        if offers.len() >= max_items {
                            break;
                        }
                    }
                }
                if list.len() < per_page {
                    break;
                }
            }
            Ok(offers)
        })
    }
}

fn parse_minor(val: Option<&Value>, minor_unit: u32) -> Option<f64> {
    let s = val?.as_str()?;
    let n: f64 = s.parse().ok()?;
    if !n.is_finite() || n <= 0.0 {
        return None;
    }
    Some(n / 10_f64.powi(minor_unit as i32))
}

fn find_attr(attrs: &[Value], needle: &[&str]) -> Option<String> {
    for a in attrs {
        let name = a.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase();
        if needle.iter().any(|k| name.contains(k))
            && let Some(term) = a
                .get("terms")
                .and_then(Value::as_array)
                .and_then(|t| t.first())
                .and_then(|t| t.get("name").and_then(Value::as_str))
        {
            return Some(clean_html(term));
        }
    }
    None
}

fn normalize_volgshop_product(raw: &Value) -> Option<ScrapedOffer> {
    let id = raw
        .get("id")
        .and_then(|v| v.as_i64().map(|n| n.to_string()).or_else(|| v.as_str().map(str::to_string)))?;
    let name = clean_html(raw.get("name").and_then(Value::as_str)?);
    if name.is_empty() {
        return None;
    }

    let prices = raw.get("prices")?;
    let minor = prices
        .get("currency_minor_unit")
        .and_then(Value::as_u64)
        .unwrap_or(2) as u32;
    let price = parse_minor(prices.get("sale_price"), minor)
        .or_else(|| parse_minor(prices.get("price"), minor))?;
    let regular_price = parse_minor(prices.get("regular_price"), minor).filter(|r| *r > price);
    let discount_pct = regular_price.map(|r| (((r - price) / r) * 1000.0).round() / 10.0);

    let attrs = raw
        .get("attributes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let size_raw = find_attr(&attrs, &["menge", "grösse", "grosse", "inhalt"]);
    let parsed_size = size_raw
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));

    let unit_price_raw = find_attr(&attrs, &["100", "grundpreis"]);
    let (unit_price, unit_price_base) = unit_price_raw
        .as_deref()
        .and_then(parse_unit_price_text)
        .or_else(|| parsed_size.as_ref().and_then(|s| compute_unit_price(price, s)))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let cats: Vec<String> = raw
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("name").and_then(Value::as_str).map(clean_html))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let category_root = cats.first().cloned();
    let category_path = if cats.is_empty() { None } else { Some(cats.join(" > ")) };

    let labels_vec: Vec<String> = raw
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(clean_html))
                .collect()
        })
        .unwrap_or_default();

    let brand = raw
        .get("brands")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|b| b.get("name").and_then(Value::as_str))
        .map(clean_html)
        .filter(|s| !s.is_empty());

    let derived = derive_tags(
        &name,
        brand.as_deref(),
        category_path.as_deref(),
        &labels_vec,
        false,
        false,
        false,
        false,
        false,
        false,
    );

    let description = raw
        .get("short_description")
        .or_else(|| raw.get("description"))
        .and_then(Value::as_str)
        .map(clean_html)
        .filter(|s| !s.is_empty());

    let image_url = raw
        .get("images")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|i| i.get("src").and_then(Value::as_str))
        .map(str::to_string);

    let in_stock = raw.get("is_in_stock").and_then(Value::as_bool).unwrap_or(true);
    let average_rating = raw
        .get("average_rating")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|r| *r > 0.0);

    Some(ScrapedOffer {
        external_id: id,
        secondary_id: raw.get("sku").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
        name,
        description,
        brand,
        category_root,
        category_path,
        size_raw,
        size_value: parsed_size.as_ref().map(|s| s.value),
        size_unit: parsed_size.as_ref().map(|s| s.unit.clone()),
        base_quantity_g_or_ml: parsed_size.as_ref().and_then(|s| s.base_quantity_g_or_ml),
        multipack_count: parsed_size.as_ref().and_then(|s| s.multipack_count),
        image_url,
        product_url: raw.get("permalink").and_then(Value::as_str).map(str::to_string),
        labels: join_non_empty(&labels_vec),
        tags: derived.tags_csv,
        is_organic: derived.is_organic,
        is_vegan: derived.is_vegan,
        is_vegetarian: derived.is_vegetarian,
        is_gluten_free: derived.is_gluten_free,
        is_lactose_free: derived.is_lactose_free,
        is_regional: derived.is_regional,
        is_alcohol: derived.is_alcohol,
        is_online_only: true,
        is_in_store: false,
        is_purchasable: raw.get("is_purchasable").and_then(Value::as_bool).unwrap_or(true),
        stock_status: Some(if in_stock { "inStock" } else { "outOfStock" }.to_string()),
        average_rating,
        campaign_title: Some("Volgshop Aktionen".to_string()),
        price,
        regular_price,
        currency: "CHF".to_string(),
        discount_pct,
        unit_price,
        unit_price_base,
        unit_price_raw,
        promo_type: Some("on_sale".to_string()),
        promo_badge: discount_pct.map(|p| format!("-{p:.0}%")),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_volgshop_minor_units_and_woocommerce_attributes() {
        let raw = json!({
            "id": 4242,
            "sku": "VG-4242",
            "name": "Alnatura Bio Feta",
            "permalink": "https://www.volgshop.ch/product/feta",
            "on_sale": true,
            "is_in_stock": true,
            "is_purchasable": true,
            "prices": {
                "price": "240",
                "sale_price": "240",
                "regular_price": "320",
                "currency_minor_unit": 2
            },
            "categories": [
                {"name": "Milch &amp; Käse"}
            ],
            "brands": [{"name": "Alnatura"}],
            "attributes": [
                {"name": "Mengeneinheit", "terms": [{"name": "180 g"}]},
                {"name": "100gr/100ml-Preis", "terms": [{"name": "100g=1,33"}]}
            ],
            "images": [{"src": "https://www.volgshop.ch/img/feta.jpg"}]
        });

        let o = normalize_volgshop_product(&raw).unwrap();
        assert_eq!(o.external_id, "4242");
        assert_eq!(o.price, 2.40);
        assert_eq!(o.regular_price, Some(3.20));
        assert_eq!(o.discount_pct, Some(25.0));
        assert_eq!(o.unit_price, Some(13.3));
        assert_eq!(o.unit_price_base.as_deref(), Some("kg"));
        assert_eq!(o.category_root.as_deref(), Some("Milch & Käse"));
        assert!(o.is_organic);
        assert!(o.is_online_only);
    }
}
