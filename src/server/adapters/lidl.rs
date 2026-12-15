use std::collections::HashSet;
use std::time::Duration;

use anyhow::Result;
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use serde_json::Value;

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    compute_unit_price, derive_tags, join_non_empty, parse_eu_date_range, parse_percent_from_text,
    parse_size,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const UA: &str = "LidlSocialInternacional/16.47.15 (com.lidl.eci.lidl.plus; build:1445; iOS 26.3.1) Alamofire/5.10.2";

pub struct LidlAdapter {
    country: String,
    currency: String,
    language: String,
    display_name: String,
    website_url: String,
}

impl LidlAdapter {
    pub fn new(
        country: &str,
        currency: &str,
        language: &str,
        display_name: &str,
        website_url: &str,
    ) -> Self {
        Self {
            country: country.to_uppercase(),
            currency: currency.to_uppercase(),
            language: language.to_uppercase(),
            display_name: display_name.to_string(),
            website_url: website_url.to_string(),
        }
    }

    fn headers(&self) -> Result<HeaderMap> {
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_static(UA));
        h.insert(HeaderName::from_static("brand"), HeaderValue::from_static("Apple"));
        h.insert(
            HeaderName::from_static("app"),
            HeaderValue::from_static("com.lidl.eci.lidl.plus"),
        );
        h.insert(
            HeaderName::from_static("operating-system"),
            HeaderValue::from_static("iOS"),
        );
        h.insert(
            HeaderName::from_static("app-version"),
            HeaderValue::from_static("16.47.15"),
        );
        h.insert(ACCEPT_LANGUAGE, HeaderValue::from_str(&self.language)?);
        h.insert(ACCEPT, HeaderValue::from_static("*/*"));
        Ok(h)
    }
}

impl MarketAdapter for LidlAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: format!("{}:lidl", self.country.to_lowercase()),
            chain: "lidl".to_string(),
            country: self.country.clone(),
            currency: self.currency.clone(),
            display_name: self.display_name.clone(),
            region_code: Some(self.country.clone()),
            website_url: Some(self.website_url.clone()),
            enabled: true,
        }
    }

    fn fetch_offers<'a>(
        &'a self,
        client: &'a HttpClient,
        max_items: usize,
    ) -> BoxFuture<'a, Result<Vec<ScrapedOffer>>> {
        Box::pin(async move {
            let headers = self.headers()?;
            let groups_url = format!(
                "https://digital-leaflet.lidlplus.com/api/v1/{}/campaignGroups",
                self.country
            );
            let raw_groups = client.get_json(&groups_url, headers.clone()).await?;

            // Collect campaigns (group title + campaign id + campaign title)
            let mut campaign_refs: Vec<(String, String, String)> = Vec::new();
            let mut seen_campaigns = HashSet::new();
            if let Some(groups) = raw_groups.get("groups").and_then(Value::as_array) {
                for g in groups {
                    let g_title = g
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Lidl Angebote")
                        .to_string();
                    if let Some(camps) = g.get("campaigns").and_then(Value::as_array) {
                        for c in camps {
                            let cid = c
                                .get("id")
                                .or_else(|| c.get("campaignId"))
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let c_title = c
                                .get("title")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            if let Some(id) = cid
                                && seen_campaigns.insert(id.clone())
                            {
                                campaign_refs.push((g_title.clone(), id, c_title));
                            }
                        }
                    }
                }
            }

            let mut offers = Vec::new();
            let mut seen_products = HashSet::new();

            // Fetch up to 14 campaigns to cover all active weekly food & non-food leaflets
            for (g_title, cid, c_title) in campaign_refs.into_iter().take(14) {
                if offers.len() >= max_items {
                    break;
                }
                let camp_url = format!(
                    "https://digital-leaflet.lidlplus.com/api/v1/{}/campaigns/{}",
                    self.country, cid
                );
                let camp = match client.get_json(&camp_url, headers.clone()).await {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::debug!("lidl {} campaign {} skipped: {e}", self.country, cid);
                        continue;
                    }
                };

                let full_camp_title = camp
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|t| format!("{g_title} · {t}"))
                    .unwrap_or_else(|| {
                        if c_title.is_empty() {
                            g_title.clone()
                        } else {
                            format!("{g_title} · {c_title}")
                        }
                    });

                let prods = camp
                    .get("products")
                    .or_else(|| camp.get("items"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();

                for raw in &prods {
                    if offers.len() >= max_items {
                        break;
                    }
                    let pid = raw
                        .get("wawiId")
                        .or_else(|| raw.get("articleNumber"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| raw.get("id").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string();
                    if pid.is_empty() || !seen_products.insert(pid) {
                        continue;
                    }
                    if let Some(o) = normalize_lidl_product(
                        raw,
                        &self.currency,
                        &self.website_url,
                        &cid,
                        &full_camp_title,
                    ) {
                        offers.push(o);
                    }
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }

            Ok(offers)
        })
    }
}

fn normalize_lidl_product(
    raw: &Value,
    currency: &str,
    website_url: &str,
    campaign_id: &str,
    campaign_title: &str,
) -> Option<ScrapedOffer> {
    let id = raw
        .get("wawiId")
        .or_else(|| raw.get("articleNumber"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| raw.get("id").and_then(Value::as_str))?
        .to_string();
    let name = raw.get("title").and_then(Value::as_str)?.trim().to_string();
    if name.is_empty() {
        return None;
    }

    let mp = raw.get("mainPrice");
    let price = mp
        .and_then(|p| p.get("price"))
        .and_then(Value::as_f64)
        .or_else(|| raw.pointer("/price/price").and_then(Value::as_f64))
        .filter(|v| *v > 0.0)?;
    let regular_price = mp
        .and_then(|p| p.get("oldPrice"))
        .and_then(Value::as_f64)
        .or_else(|| raw.pointer("/price/oldPrice").and_then(Value::as_f64))
        .filter(|v| *v > price);

    let discount_str = mp
        .and_then(|p| p.get("discount"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let discount_pct = regular_price
        .map(|r| (((r - price) / r) * 1000.0).round() / 10.0)
        .or_else(|| discount_str.as_deref().and_then(parse_percent_from_text));

    let price_type = mp
        .and_then(|p| p.get("priceType"))
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let price_title = mp
        .and_then(|p| p.get("title"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let subtitle = raw
        .get("subtitle")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let additional_info = raw
        .get("additionalInfo")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let size_raw = subtitle.clone().or_else(|| additional_info.clone());
    let parsed_size = size_raw
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));
    let (unit_price, unit_price_base) = parsed_size
        .as_ref()
        .and_then(|s| compute_unit_price(price, s))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let brand = raw
        .get("brand")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut badge_titles = Vec::new();
    let mut valid_from = None;
    let mut valid_to = None;
    let mut valid_text = None;
    if let Some(badges) = raw.get("badges").and_then(Value::as_array) {
        for b in badges {
            let btitle = b.get("title").and_then(Value::as_str).unwrap_or("").trim();
            let btype = b.get("type").and_then(Value::as_str).unwrap_or("");
            if !btitle.is_empty() {
                badge_titles.push(btitle.to_string());
                if btype.contains("Available") || valid_text.is_none() {
                    let (vf, vt) = parse_eu_date_range(btitle);
                    if vf.is_some() || vt.is_some() {
                        valid_from = vf;
                        valid_to = vt;
                        valid_text = Some(btitle.to_string());
                    }
                }
            }
        }
    }

    let derived = derive_tags(
        &name,
        brand.as_deref(),
        Some(campaign_title),
        &badge_titles,
        false,
        false,
        false,
        false,
        false,
        false,
    );

    let promo_badge = discount_str
        .or_else(|| discount_pct.map(|p| format!("-{p:.0}%")))
        .or_else(|| price_title.clone());

    let image_url = raw
        .get("imageUrl")
        .and_then(Value::as_str)
        .or_else(|| {
            raw.get("imageUrls")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
        })
        .map(str::to_string);

    let secondary_id = raw
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| *s != id)
        .map(str::to_string);

    let is_store = raw.get("isStore").and_then(Value::as_bool).unwrap_or(true);
    let is_online = raw.get("isOnline").and_then(Value::as_bool).unwrap_or(false);
    let energy_class = raw
        .get("energeticTypes")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|e| e.as_str().or_else(|| e.get("title").and_then(Value::as_str)))
        .map(str::to_string);

    Some(ScrapedOffer {
        external_id: id,
        secondary_id,
        name,
        subtitle,
        description: additional_info,
        brand,
        category_root: Some(campaign_title.split(" · ").next().unwrap_or("Lidl").to_string()),
        category_path: Some(campaign_title.to_string()),
        size_raw,
        size_value: parsed_size.as_ref().map(|s| s.value),
        size_unit: parsed_size.as_ref().map(|s| s.unit.clone()),
        base_quantity_g_or_ml: parsed_size.as_ref().and_then(|s| s.base_quantity_g_or_ml),
        multipack_count: parsed_size.as_ref().and_then(|s| s.multipack_count),
        image_url,
        product_url: Some(website_url.to_string()),
        labels: join_non_empty(&badge_titles),
        tags: derived.tags_csv,
        is_organic: derived.is_organic,
        is_vegan: derived.is_vegan,
        is_vegetarian: derived.is_vegetarian,
        is_gluten_free: derived.is_gluten_free,
        is_lactose_free: derived.is_lactose_free,
        is_regional: derived.is_regional,
        is_alcohol: derived.is_alcohol,
        is_online_only: is_online && !is_store,
        is_in_store: is_store,
        is_purchasable: true,
        energy_class,
        campaign_id: Some(campaign_id.to_string()),
        campaign_title: Some(campaign_title.to_string()),
        price,
        regular_price,
        currency: currency.to_string(),
        discount_pct,
        unit_price,
        unit_price_base,
        promo_type: price_type,
        promo_badge,
        promo_description: price_title,
        valid_from,
        valid_to,
        valid_text,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_lidl_leaflet_uses_wawi_id_and_computes_accurate_discount() {
        let raw = json!({
            "id": "10020520_10063225",
            "wawiId": "0082518",
            "title": "Tomaten Mix",
            "subtitle": "500 g",
            "imageUrl": "https://imgproxy/tomaten.png",
            "isStore": true,
            "isOnline": false,
            "mainPrice": {
                "price": 1.69,
                "oldPrice": 2.95,
                "discount": "-70%",
                "priceType": "LidlPlus",
                "title": "Mit Lidl Plus"
            },
            "badges": [
                {"type": "AvailableInStoreFrom", "title": "10.12.2026 - 16.12.2026"}
            ]
        });

        let o = normalize_lidl_product(
            &raw,
            "CHF",
            "https://www.lidl.ch",
            "10020520",
            "Aktuelle Angebote · Lidl Plus",
        )
        .unwrap();
        assert_eq!(o.external_id, "0082518");
        assert_eq!(o.secondary_id.as_deref(), Some("10020520_10063225"));
        assert_eq!(o.price, 1.69);
        assert_eq!(o.regular_price, Some(2.95));
        // Real ratio (2.95 - 1.69) / 2.95 = 42.7%, not inflated "-70%" badge
        assert_eq!(o.discount_pct, Some(42.7));
        assert_eq!(o.unit_price, Some(3.38));
        assert_eq!(o.unit_price_base.as_deref(), Some("kg"));
        assert_eq!(o.valid_from.as_deref(), Some("2026-12-10"));
        assert_eq!(o.valid_to.as_deref(), Some("2026-12-16"));
        assert_eq!(o.promo_type.as_deref(), Some("lidlplus"));
    }

    #[test]
    fn supports_multi_country_eur_currency() {
        let adapter = LidlAdapter::new("DE", "EUR", "DE", "Lidl (DE)", "https://www.lidl.de");
        let desc = adapter.descriptor();
        assert_eq!(desc.id, "de:lidl");
        assert_eq!(desc.country, "DE");
        assert_eq!(desc.currency, "EUR");
    }
}
