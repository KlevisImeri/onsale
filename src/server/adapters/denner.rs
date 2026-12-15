use std::collections::HashMap;

use anyhow::{Context, Result};
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT,
};
use serde_json::{Value, json};

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::parse::{
    compute_unit_price, derive_tags, join_non_empty, parse_percent_from_text, parse_size,
    parse_unit_price_text,
};
use crate::server::adapters::{BoxFuture, MarketAdapter, MarketDescriptor, ScrapedOffer};

const BASE: &str = "https://app-api.denner.ch";
const APP_ID: &str = "ch.denner.mobile.Denner";
const UA: &str =
    "DennerApp/6.1.00 (ch.denner.mobile.Denner; build:20260119.248; iOS 26.3.1) Alamofire/5.10.2";

pub struct DennerChAdapter {
    preconfigured_jwt: Option<String>,
}

impl DennerChAdapter {
    pub fn new(preconfigured_jwt: Option<String>) -> Self {
        Self { preconfigured_jwt }
    }

    fn base_headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(USER_AGENT, HeaderValue::from_static(UA));
        h.insert(ACCEPT, HeaderValue::from_static("*/*"));
        h.insert(
            ACCEPT_LANGUAGE,
            HeaderValue::from_static("en-US;q=1.0, de-CH;q=0.9"),
        );
        h
    }

    async fn get_access_token(&self, client: &HttpClient) -> Result<String> {
        if let Some(jwt) = self
            .preconfigured_jwt
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            return Ok(jwt.to_string());
        }
        let h = Self::base_headers();
        let signup = client
            .post_json(
                &format!("{BASE}/api/auth/m/signup"),
                h.clone(),
                &json!({ "appId": APP_ID }),
            )
            .await
            .context("denner anonymous signup")?;
        let client_id = signup
            .get("clientId")
            .and_then(Value::as_str)
            .context("missing clientId in denner signup")?;

        let signin = client
            .post_json(
                &format!("{BASE}/api/auth/m/signin"),
                h,
                &json!({ "appId": APP_ID, "clientId": client_id }),
            )
            .await
            .context("denner anonymous signin")?;
        let token = signin
            .get("accessToken")
            .and_then(Value::as_str)
            .context("missing accessToken in denner signin")?;
        Ok(token.to_string())
    }
}

impl MarketAdapter for DennerChAdapter {
    fn descriptor(&self) -> MarketDescriptor {
        MarketDescriptor {
            id: "ch:denner".to_string(),
            chain: "denner".to_string(),
            country: "CH".to_string(),
            currency: "CHF".to_string(),
            display_name: "Denner (CH)".to_string(),
            region_code: Some("CH".to_string()),
            website_url: Some("https://www.denner.ch/de/aktionen/".to_string()),
            enabled: true,
        }
    }

    fn fetch_offers<'a>(
        &'a self,
        client: &'a HttpClient,
        max_items: usize,
    ) -> BoxFuture<'a, Result<Vec<ScrapedOffer>>> {
        Box::pin(async move {
            let token = self.get_access_token(client).await?;
            let mut h = Self::base_headers();
            h.insert(AUTHORIZATION, HeaderValue::from_str(&format!("Bearer {token}"))?);

            let res = client
                .get_json(&format!("{BASE}/api/m/content/v2?v=0"), h)
                .await?;

            // Build lookup maps for groups, ecoLabels, and publications
            let mut groups: HashMap<String, String> = HashMap::new();
            if let Some(arr) = res.get("groups").and_then(Value::as_array) {
                for g in arr {
                    if let Some(id) = g.get("id").and_then(Value::as_str)
                        && let Some(title) = localized(g.get("title"), "de")
                    {
                        groups.insert(id.to_string(), title);
                    }
                }
            }

            let mut eco_labels: HashMap<String, String> = HashMap::new();
            if let Some(arr) = res.get("ecoLabels").and_then(Value::as_array) {
                for e in arr {
                    if let Some(id) = e.get("id").and_then(Value::as_str)
                        && let Some(name) = localized(e.get("name"), "de")
                    {
                        eco_labels.insert(id.to_string(), name);
                    }
                }
            }

            let mut pubs: HashMap<String, (String, Option<String>, Option<String>, Option<String>)> =
                HashMap::new();
            if let Some(arr) = res.get("publications").and_then(Value::as_array) {
                for p in arr {
                    if let Some(id) = p.get("id").and_then(Value::as_str) {
                        let title = localized(p.get("filter_title"), "de")
                            .or_else(|| localized(p.get("title"), "de"))
                            .unwrap_or_else(|| "Denner Aktionen".to_string());
                        let from = p.pointer("/validity/from").and_then(Value::as_str).map(str::to_string);
                        let to = p.pointer("/validity/to").and_then(Value::as_str).map(str::to_string);
                        let text = localized(p.pointer("/validity/text"), "de");
                        pubs.insert(id.to_string(), (title, from, to, text));
                    }
                }
            }

            let products = res
                .get("products")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let mut offers = Vec::new();
            for raw in products.iter().take(max_items) {
                if let Some(o) = normalize_denner_product(raw, &groups, &eco_labels, &pubs) {
                    offers.push(o);
                }
            }
            Ok(offers)
        })
    }
}

fn localized(val: Option<&Value>, lang: &str) -> Option<String> {
    let v = val?;
    if let Some(s) = v.as_str() {
        let t = s.trim();
        return if t.is_empty() { None } else { Some(t.to_string()) };
    }
    for key in [lang, "de", "fr", "it"] {
        if let Some(s) = v.get(key).and_then(Value::as_str) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn normalize_denner_product(
    raw: &Value,
    groups: &HashMap<String, String>,
    eco_labels: &HashMap<String, String>,
    pubs: &HashMap<String, (String, Option<String>, Option<String>, Option<String>)>,
) -> Option<ScrapedOffer> {
    let id = raw
        .get("id")
        .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))?;
    let name = localized(raw.get("title"), "de")?;
    let name_fr = localized(raw.get("title"), "fr").filter(|s| s != &name);
    let name_it = localized(raw.get("title"), "it").filter(|s| s != &name);
    let description = localized(raw.get("description"), "de");

    let price = raw
        .get("priceOverride")
        .and_then(Value::as_f64)
        .or_else(|| raw.get("priceDiscount").and_then(Value::as_f64))
        .filter(|v| *v > 0.0)?;
    let regular_price = raw
        .get("priceOrigin")
        .and_then(Value::as_f64)
        .filter(|v| *v > price);

    let stopper_text = localized(raw.pointer("/stopper/text"), "de")
        .or_else(|| localized(raw.pointer("/stopperShort/text"), "de"));
    let stopper_type = raw
        .pointer("/stopper/type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let discount_pct = stopper_text
        .as_deref()
        .and_then(parse_percent_from_text)
        .or_else(|| {
            regular_price.map(|r| (((r - price) / r) * 1000.0).round() / 10.0)
        });

    let group_names: Vec<String> = raw
        .get("groupIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().and_then(|gid| groups.get(gid)).cloned())
                .collect()
        })
        .unwrap_or_default();
    let category_root = group_names.first().cloned();
    let category_path = if group_names.is_empty() {
        None
    } else {
        Some(group_names.join(" > "))
    };
    let category_code = raw
        .get("articleGroupCode")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut label_names: Vec<String> = raw
        .get("ecoLabels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    v.as_str()
                        .map(|eid| eco_labels.get(eid).cloned().unwrap_or_else(|| eid.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(ml) = raw.get("marketingLabels").and_then(Value::as_array) {
        for m in ml {
            if let Some(s) = localized(Some(m), "de") {
                label_names.push(s);
            }
        }
    }

    let is_wine = raw.get("wine").is_some_and(|w| !w.is_null());
    let derived = derive_tags(
        &name,
        None,
        category_path.as_deref(),
        &label_names,
        false,
        false,
        false,
        false,
        false,
        is_wine,
    );

    let parsed_size = description
        .as_deref()
        .and_then(parse_size)
        .or_else(|| parse_size(&name));
    let unit_price_raw = localized(raw.get("unitPriceInfo"), "de");
    let (unit_price, unit_price_base) = unit_price_raw
        .as_deref()
        .and_then(parse_unit_price_text)
        .or_else(|| parsed_size.as_ref().and_then(|s| compute_unit_price(price, s)))
        .map(|(v, b)| (Some(v), Some(b)))
        .unwrap_or((None, None));

    let pub_id = raw
        .get("publicationId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let pub_info = pub_id.as_deref().and_then(|pid| pubs.get(pid));

    let valid_from = raw
        .get("validFrom")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| pub_info.and_then(|p| p.1.clone()));
    let valid_to = raw
        .get("validTo")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| pub_info.and_then(|p| p.2.clone()));
    let valid_text = pub_info.and_then(|p| p.3.clone());
    let campaign_title = pub_info.map(|p| p.0.clone());

    let article_id = raw
        .get("articleId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| raw.get("sapId").and_then(Value::as_i64).map(|n| n.to_string()));
    let image_url = raw
        .get("imageUrl")
        .and_then(Value::as_str)
        .map(str::to_string);
    let promo_description = localized(raw.get("priceInfo"), "de")
        .or_else(|| localized(raw.get("legalTexts"), "de"));
    let age_restriction = match raw.get("legalWarning").and_then(Value::as_str) {
        Some("alcohol18") | Some("tobacco18") => Some(18),
        Some("alcohol16") => Some(16),
        _ => None,
    };

    Some(ScrapedOffer {
        external_id: id,
        secondary_id: article_id,
        name,
        name_fr,
        name_it,
        description: description.clone(),
        category_root,
        category_path,
        category_code,
        size_raw: description,
        size_value: parsed_size.as_ref().map(|s| s.value),
        size_unit: parsed_size.as_ref().map(|s| s.unit.clone()),
        base_quantity_g_or_ml: parsed_size.as_ref().and_then(|s| s.base_quantity_g_or_ml),
        multipack_count: parsed_size.as_ref().and_then(|s| s.multipack_count),
        image_url,
        product_url: Some("https://www.denner.ch/de/aktionen/".to_string()),
        labels: join_non_empty(&label_names),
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
        is_purchasable: true,
        campaign_id: pub_id,
        campaign_title,
        price,
        regular_price,
        currency: "CHF".to_string(),
        discount_pct,
        unit_price,
        unit_price_base,
        unit_price_raw,
        promo_type: stopper_type,
        promo_badge: stopper_text,
        promo_description,
        valid_from,
        valid_to,
        valid_text,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_denner_product_with_lookups_and_multilingual() {
        let mut groups = HashMap::new();
        groups.insert("g1".to_string(), "Früchte & Gemüse".to_string());
        let mut eco = HashMap::new();
        eco.insert("suisse-garantie".to_string(), "Suisse Garantie".to_string());
        let mut pubs = HashMap::new();
        pubs.insert(
            "p1".to_string(),
            (
                "Wochenaktionen".to_string(),
                Some("2026-12-10".to_string()),
                Some("2026-12-16".to_string()),
                Some("10.12.–16.12.2026".to_string()),
            ),
        );

        let raw = json!({
            "id": "uuid-1",
            "publicationId": "p1",
            "articleId": "801089",
            "articleGroupCode": "06-70",
            "title": {"de": "Clementinen", "fr": "Clémentines", "it": "Clementine"},
            "description": {"de": "Herkunft Spanien, 1 kg"},
            "imageUrl": "https://denner.imgix.net/801089.png",
            "stopper": {"type": "x_percent", "text": {"de": "23%"}},
            "priceDiscount": 1.49,
            "priceOrigin": 1.95,
            "validFrom": "2026-12-10",
            "validTo": "2026-12-16",
            "ecoLabels": ["suisse-garantie"],
            "groupIds": ["g1"],
            "legalWarning": "none"
        });

        let o = normalize_denner_product(&raw, &groups, &eco, &pubs).unwrap();
        assert_eq!(o.external_id, "uuid-1");
        assert_eq!(o.secondary_id.as_deref(), Some("801089"));
        assert_eq!(o.name, "Clementinen");
        assert_eq!(o.name_fr.as_deref(), Some("Clémentines"));
        assert_eq!(o.name_it.as_deref(), Some("Clementine"));
        assert_eq!(o.category_root.as_deref(), Some("Früchte & Gemüse"));
        assert_eq!(o.labels.as_deref(), Some("Suisse Garantie"));
        assert_eq!(o.price, 1.49);
        assert_eq!(o.regular_price, Some(1.95));
        assert_eq!(o.discount_pct, Some(23.0));
        assert_eq!(o.unit_price, Some(1.49));
        assert_eq!(o.unit_price_base.as_deref(), Some("kg"));
        assert_eq!(o.campaign_title.as_deref(), Some("Wochenaktionen"));
    }

    #[test]
    fn denner_wine_sets_alcohol_and_age_restriction() {
        let raw = json!({
            "id": "wine-1",
            "title": {"de": "Rioja Reserva"},
            "description": {"de": "75 cl"},
            "priceDiscount": 9.95,
            "priceOrigin": 19.90,
            "wine": {"region": "Rioja"},
            "legalWarning": "alcohol18"
        });
        let o = normalize_denner_product(&raw, &HashMap::new(), &HashMap::new(), &HashMap::new()).unwrap();
        assert!(o.is_alcohol);
        assert_eq!(o.age_restriction, Some(18));
        assert_eq!(o.discount_pct, Some(50.0));
    }
}
