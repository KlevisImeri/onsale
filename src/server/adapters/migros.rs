use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use serde_json::{Value, json};

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    clean_html, compute_unit_price, derive_tags, join_non_empty, parse_first_number,
    parse_percent_from_text, parse_size, parse_unit_price_text,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const BASE: &str = "https://www.migros.ch";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

pub struct MigrosChAdapter {
    region_id: String,
}

impl MigrosChAdapter {
    pub fn new(region_id: String) -> Self {
        Self { region_id }
    }

    async fn fetch_guest_token(&self, client: &HttpClient) -> Result<String> {
        let url = format!("{BASE}/authentication/public/v1/api/guest?authorizationNotRequired=true");
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        h.insert(USER_AGENT, HeaderValue::from_static(UA));
        let resp = client
            .curl_raw("GET", &url, &h, None)
            .await
            .context("migros guest auth request")?;
        if !(200..300).contains(&resp.status) {
            bail!("migros guest auth returned HTTP {}", resp.status);
        }
        let token = resp
            .headers
            .get("leshopch")
            .cloned()
            .context("missing leshopch header in migros guest auth response")?;
        Ok(token)
    }

    fn auth_headers(token: &str) -> Result<HeaderMap> {
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        h.insert(USER_AGENT, HeaderValue::from_static(UA));
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(
            HeaderName::from_static("leshopch"),
            HeaderValue::from_str(token)?,
        );
        Ok(h)
    }
}

impl MarketAdapter for MigrosChAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: "ch:migros".to_string(),
            chain: "migros".to_string(),
            country: "CH".to_string(),
            currency: "CHF".to_string(),
            display_name: "Migros (CH)".to_string(),
            region_code: Some(self.region_id.clone()),
            website_url: Some("https://www.migros.ch/de/offers/home".to_string()),
            enabled: true,
        }
    }

    fn fetch_offers<'a>(
        &'a self,
        client: &'a HttpClient,
        max_items: usize,
    ) -> BoxFuture<'a, Result<Vec<ScrapedOffer>>> {
        Box::pin(async move {
            let token = self.fetch_guest_token(client).await?;
            let headers = Self::auth_headers(&token)?;

            let mut product_ids: Vec<String> = Vec::new();
            let mut seen_ids: HashSet<String> = HashSet::new();
            let mut campaign_start: Option<String> = None;
            let mut campaign_end: Option<String> = None;

            let page_size = 100usize;
            let mut from = 0usize;
            let max_pages = (max_items / page_size).max(1) + 4;

            for _ in 0..max_pages {
                if product_ids.len() >= max_items {
                    break;
                }
                let body = json!({
                    "storeType": "OFFLINE",
                    "period": "CURRENT",
                    "language": "de",
                    "filters": {},
                    "sortFields": ["CATEGORY_LEVEL"],
                    "sortOrder": "ASC",
                    "from": from,
                    "until": from + page_size,
                    "region": "national",
                    "warehouse": "1"
                });

                let url = format!("{BASE}/product-display/public/web/v2/products/promotion/search");
                let res = client.post_json(&url, headers.clone(), &body).await?;
                if campaign_start.is_none() {
                    campaign_start = res.get("startDate").and_then(Value::as_str).map(str::to_string);
                }
                if campaign_end.is_none() {
                    campaign_end = res.get("endDate").and_then(Value::as_str).map(str::to_string);
                }

                let items = res
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if items.is_empty() {
                    break;
                }

                for it in &items {
                    let typ = it.get("type").and_then(Value::as_str).unwrap_or("PRODUCT");
                    if typ != "PRODUCT" {
                        continue;
                    }
                    let id_str = it
                        .get("id")
                        .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())));
                    if let Some(id) = id_str
                        && seen_ids.insert(id.clone())
                    {
                        product_ids.push(id);
                        if product_ids.len() >= max_items {
                            break;
                        }
                    }
                }

                let total = res
                    .get("numberOfItems")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                from += page_size;
                if from >= total {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
            }

            let mut offers = Vec::with_capacity(product_ids.len());
            for chunk in product_ids.chunks(40) {
                let uids = chunk.join(",");
                let detail_url = format!(
                    "{BASE}/product-display/public/v2/product-detail?uids={uids}&storeType=OFFLINE&region=national&warehouseId=1"
                );
                let det = match client.get_json(&detail_url, headers.clone()).await {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::warn!("migros detail batch failed: {e}");
                        continue;
                    }
                };

                let raw_products: Vec<&Value> = if let Some(arr) = det.as_array() {
                    arr.iter().collect()
                } else if let Some(obj) = det.as_object() {
                    obj.values().collect()
                } else {
                    Vec::new()
                };

                for raw in raw_products {
                    if let Some(offer) = normalize_migros_product(
                        raw,
                        campaign_start.as_deref(),
                        campaign_end.as_deref(),
                    ) {
                        offers.push(offer);
                    }
                }

                tokio::time::sleep(Duration::from_millis(120)).await;
            }

            Ok(offers)
        })
    }
}

fn sanitize_rokka_url(url: &str) -> String {
    url.replace('{', "%7B").replace('}', "%7D")
}

fn normalize_migros_product(
    raw: &Value,
    campaign_start: Option<&str>,
    campaign_end: Option<&str>,
) -> Option<ScrapedOffer> {
    let uid = raw.get("uid").and_then(Value::as_i64).map(|n| n.to_string());
    let migros_id = raw.get("migrosId").and_then(Value::as_str).map(str::to_string);
    let external_id = migros_id.clone().or_else(|| uid.clone())?;
    let name = raw
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| raw.get("title").and_then(Value::as_str))?
        .trim()
        .to_string();
    if name.is_empty() {
        return None;
    }

    let offer = raw.get("offer");
    let promo_price_obj = offer.and_then(|o| o.get("promotionPrice"));
    let base_price_obj = offer.and_then(|o| o.get("price"));

    let promo_val = promo_price_obj
        .and_then(|p| p.get("effectiveValue").or_else(|| p.get("advertisedValue")))
        .and_then(Value::as_f64)
        .filter(|v| *v > 0.0);
    let base_val = base_price_obj
        .and_then(|p| p.get("effectiveValue").or_else(|| p.get("advertisedValue")))
        .and_then(Value::as_f64)
        .filter(|v| *v > 0.0);

    let (price, regular_price) = match (promo_val, base_val) {
        (Some(p), Some(r)) if r > p => (p, Some(r)),
        (Some(p), _) => (p, None),
        (None, Some(p)) => {
            let adv = base_price_obj
                .and_then(|o| o.get("advertisedValue"))
                .and_then(Value::as_f64)
                .filter(|v| *v > p);
            (p, adv)
        }
        (None, None) => return None,
    };

    let size_raw = offer
        .and_then(|o| o.get("quantity"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let parsed_size = size_raw
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));

    // Unit price: prefer promotionPrice.unitPrice, then price.unitPrice, then computed
    let up_obj = promo_price_obj
        .and_then(|p| p.get("unitPrice"))
        .or_else(|| base_price_obj.and_then(|p| p.get("unitPrice")));
    let unit_price_raw = up_obj.and_then(|u| {
        let v = u.get("value").and_then(Value::as_f64)?;
        let unit = u.get("unit").and_then(Value::as_str)?;
        Some(format!("CHF {v:.2}/{unit}"))
    });
    let (unit_price, unit_price_base) = unit_price_raw
        .as_deref()
        .and_then(parse_unit_price_text)
        .or_else(|| parsed_size.as_ref().and_then(|s| compute_unit_price(price, s)))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let brand = raw
        .get("brand")
        .and_then(Value::as_str)
        .or_else(|| {
            raw.pointer("/productInformation/mainInformation/brand/name")
                .and_then(Value::as_str)
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let breadcrumbs: Vec<String> = raw
        .get("breadcrumb")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| b.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let category_root = breadcrumbs.first().cloned();
    let category_path = if breadcrumbs.is_empty() {
        None
    } else {
        Some(breadcrumbs.join(" > "))
    };
    let category_code = raw
        .get("breadcrumb")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|b| b.get("id").and_then(Value::as_str))
        .map(str::to_string);

    let labels_vec: Vec<String> = raw
        .pointer("/productInformation/mainInformation/labels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|l| l.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let badges = offer
        .and_then(|o| o.get("badges"))
        .and_then(Value::as_array);
    let promo_badge = badges.and_then(|arr| {
        arr.iter()
            .find_map(|b| {
                b.get("description")
                    .or_else(|| b.get("rawDescription"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
    });
    let promo_type = badges
        .and_then(|arr| arr.first())
        .and_then(|b| b.get("type"))
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());

    let discount_pct = promo_badge
        .as_deref()
        .and_then(parse_percent_from_text)
        .or_else(|| {
            regular_price
                .filter(|r| *r > price)
                .map(|r| (((r - price) / r) * 1000.0).round() / 10.0)
        });

    let valid_from = offer
        .and_then(|o| o.pointer("/promotionDateRange/startDate"))
        .and_then(Value::as_str)
        .or(campaign_start)
        .map(str::to_string);
    let valid_to = offer
        .and_then(|o| o.pointer("/promotionDateRange/endDate"))
        .and_then(Value::as_str)
        .or(campaign_end)
        .map(str::to_string);

    let image_url = raw
        .get("images")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|i| i.get("url").and_then(Value::as_str))
        .map(sanitize_rokka_url);

    let product_url = raw
        .get("productUrls")
        .and_then(Value::as_str)
        .map(str::to_string);

    let gtin = raw
        .get("gtins")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_string);

    let origin = raw
        .pointer("/productInformation/mainInformation/origin")
        .and_then(Value::as_str)
        .map(clean_html)
        .filter(|s| !s.is_empty());

    let allergens = raw
        .pointer("/productInformation/mainInformation/allergens")
        .and_then(Value::as_str)
        .map(clean_html)
        .filter(|s| !s.is_empty());

    let description = raw
        .get("description")
        .and_then(Value::as_str)
        .map(clean_html)
        .filter(|s| !s.is_empty());

    let subtitle = raw
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != name)
        .map(str::to_string);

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

    // Extract nutrition table rows (per 100g/100ml) when present
    let mut energy_kcal = None;
    let mut energy_kj = None;
    let mut fat_g = None;
    let mut saturated_fat_g = None;
    let mut carbs_g = None;
    let mut sugar_g = None;
    let mut fiber_g = None;
    let mut protein_g = None;
    let mut salt_g = None;

    if let Some(rows) = raw
        .pointer("/productInformation/nutrientsInformation/nutrientsTable/rows")
        .and_then(Value::as_array)
    {
        for row in rows {
            let label = row
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let val_str = row
                .get("values")
                .and_then(Value::as_array)
                .and_then(|v| v.first())
                .and_then(Value::as_str)
                .unwrap_or("");
            if label.contains("energie") || label.contains("energy") {
                // Format: "287 kJ (69 kcal)"
                for part in val_str.split('(') {
                    let pl = part.to_lowercase();
                    if pl.contains("kcal") {
                        energy_kcal = parse_first_number(part);
                    } else if pl.contains("kj") {
                        energy_kj = parse_first_number(part);
                    }
                }
            } else if label.contains("gesättigte") || label.contains("saturated") {
                saturated_fat_g = parse_first_number(val_str);
            } else if label == "fett" || label == "fat" {
                fat_g = parse_first_number(val_str);
            } else if label.contains("kohlenhydrate") || label.contains("carb") {
                carbs_g = parse_first_number(val_str);
            } else if label.contains("zucker") || label.contains("sugar") {
                sugar_g = parse_first_number(val_str);
            } else if label.contains("ballaststoffe") || label.contains("nahrungsfasern") || label.contains("fiber") {
                fiber_g = parse_first_number(val_str);
            } else if label.contains("eiweiss") || label.contains("protein") {
                protein_g = parse_first_number(val_str);
            } else if label.contains("salz") || label.contains("salt") {
                salt_g = parse_first_number(val_str);
            }
        }
    }

    let is_variable_weight = offer
        .and_then(|o| o.get("isVariableWeight"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max_quantity = offer
        .and_then(|o| o.get("maxOrderableQuantityV2"))
        .and_then(Value::as_i64);
    let min_quantity = promo_price_obj
        .or(base_price_obj)
        .and_then(|p| p.get("multiplier"))
        .and_then(Value::as_i64)
        .filter(|m| *m > 1);
    let promo_description = offer
        .and_then(|o| o.get("priceInsteadOfLabel"))
        .and_then(Value::as_str)
        .zip(regular_price)
        .map(|(lbl, reg)| format!("{lbl} CHF {reg:.2}"));

    Some(ScrapedOffer {
        external_id,
        secondary_id: uid,
        gtin,
        name,
        subtitle,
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
        is_in_store: true,
        is_purchasable: true,
        allergens,
        energy_kcal,
        energy_kj,
        fat_g,
        saturated_fat_g,
        carbs_g,
        sugar_g,
        fiber_g,
        protein_g,
        salt_g,
        campaign_title: Some("Migros Wochenaktionen".to_string()),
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
        min_quantity,
        max_quantity,
        valid_from,
        valid_to,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_migros_promo_with_nutrition_and_rokka_url() {
        let raw = json!({
            "uid": 100005300,
            "migrosId": "212380700000",
            "name": "Grana Padano DOP",
            "brand": "Da Emilio",
            "title": "Da Emilio · Grana Padano DOP · gerieben",
            "gtins": ["7610200068323"],
            "images": [{"url": "https://image.migros.ch/d/{stack}/abc/grana.jpg"}],
            "productUrls": "https://www.migros.ch/de/product/212380700000",
            "breadcrumb": [
                {"id": "1", "name": "Milchprodukte"},
                {"id": "2", "name": "Käse"}
            ],
            "offer": {
                "quantity": "250 g",
                "price": {"effectiveValue": 4.95, "advertisedValue": 4.95},
                "promotionPrice": {
                    "effectiveValue": 4.20,
                    "unitPrice": {"value": 1.68, "unit": "100g"}
                },
                "priceInsteadOfLabel": "statt",
                "promotionDateRange": {"startDate": "2026-12-10", "endDate": "2026-12-16"},
                "badges": [{"type": "PERCENTAGE_PROMOTION", "description": "15%"}]
            },
            "productInformation": {
                "mainInformation": {
                    "labels": [{"name": "Bio Suisse Knospe"}],
                    "origin": "Italien"
                },
                "nutrientsInformation": {
                    "nutrientsTable": {
                        "rows": [
                            {"label": "Energie", "values": ["1654 kJ (398 kcal)"]},
                            {"label": "Fett", "values": ["29 g"]},
                            {"label": "davon gesättigte Fettsäuren", "values": ["18 g"]},
                            {"label": "Kohlenhydrate", "values": ["0 g"]},
                            {"label": "Eiweiss", "values": ["33 g"]},
                            {"label": "Salz", "values": ["1.5 g"]}
                        ]
                    }
                }
            }
        });

        let o = normalize_migros_product(&raw, Some("2026-12-08"), Some("2026-12-14")).unwrap();
        assert_eq!(o.external_id, "212380700000");
        assert_eq!(o.secondary_id.as_deref(), Some("100005300"));
        assert_eq!(o.gtin.as_deref(), Some("7610200068323"));
        assert_eq!(o.price, 4.20);
        assert_eq!(o.regular_price, Some(4.95));
        assert_eq!(o.discount_pct, Some(15.0));
        assert_eq!(o.unit_price, Some(16.8));
        assert_eq!(o.unit_price_base.as_deref(), Some("kg"));
        assert_eq!(o.valid_from.as_deref(), Some("2026-12-10"));
        assert_eq!(o.valid_to.as_deref(), Some("2026-12-16"));
        assert_eq!(
            o.image_url.as_deref(),
            Some("https://image.migros.ch/d/%7Bstack%7D/abc/grana.jpg")
        );
        assert!(o.is_organic);
        assert_eq!(o.origin.as_deref(), Some("Italien"));
        assert_eq!(o.energy_kcal, Some(398.0));
        assert_eq!(o.energy_kj, Some(1654.0));
        assert_eq!(o.protein_g, Some(33.0));
        assert_eq!(o.fat_g, Some(29.0));
        assert_eq!(o.saturated_fat_g, Some(18.0));
        assert_eq!(o.salt_g, Some(1.5));
    }

    #[test]
    fn skips_migros_product_without_price() {
        let raw = json!({"uid": 1, "name": "No Price Item", "offer": {}});
        assert!(normalize_migros_product(&raw, None, None).is_none());
    }
}
