use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue,
    USER_AGENT,
};
use serde_json::{Value, json};

use crate::model::{
    DealAvailability, DealAvailabilityRequest, GeoLocation, NearbyStoresRequest,
    NearbyStoresResponse, StoreStockItem, StoreView, delivery_info_for_market, haversine_km,
};
use crate::server::adapters::http::HttpClient;
use crate::server::config::Config;
use crate::server::db::Database;

const MIGROS_BASE: &str = "https://www.migros.ch";
const MIGROS_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
const COOP_BASE: &str = "https://www.coop.ch/rest/v2/coopathome";
const COOP_DEFAULT_UA: &str = "CoopApp/1.0";
const ALDI_BASE: &str = "https://api.aldi-suisse.ch";
const ALDI_UA: &str = "ALDI iOS App CH 9.2614.1 8";
const DENNER_BASE: &str = "https://app-api.denner.ch";
const DENNER_APP_ID: &str = "ch.denner.mobile.Denner";
const DENNER_UA: &str =
    "DennerApp/6.1.00 (ch.denner.mobile.Denner; build:20260119.248; iOS 26.3.1) Alamofire/5.10.2";
const LIDL_UA: &str =
    "LidlSocialInternacional/16.47.15 (com.lidl.eci.lidl.plus; build:1445; iOS 26.3.1) Alamofire/5.10.2";
const OTTOS_BASE: &str = "https://api.ottos.ch/occ/v2/ottos";
const NOMINATIM_UA: &str = "OnSale/0.1 (+https://onsale.klevis.xyz)";

#[derive(Clone)]
pub struct StoreService {
    db: Database,
    client: HttpClient,
    config: Config,
    geo_cache: Arc<Mutex<HashMap<String, GeoLocation>>>,
    migros_token_cache: Arc<Mutex<Option<(String, Instant)>>>,
}

impl StoreService {
    pub fn new(db: Database, config: Config) -> Result<Self> {
        Ok(Self {
            db,
            client: HttpClient::new()?,
            config,
            geo_cache: Arc::new(Mutex::new(HashMap::new())),
            migros_token_cache: Arc::new(Mutex::new(None)),
        })
    }

    pub async fn find_nearby(&self, req: NearbyStoresRequest) -> Result<NearbyStoresResponse> {
        let radius_km = req.radius_km.unwrap_or(3.0).clamp(0.5, 30.0);
        let center = self
            .resolve_location(req.query.as_deref(), req.lat, req.lng, req.country.as_deref())
            .await?;

        let mut warnings = Vec::new();
        let lat = center.lat;
        let lng = center.lng;
        let zip = center.zip.clone();
        let city = center.city.clone();
        let country = req
            .country
            .as_deref()
            .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("all"))
            .unwrap_or("CH")
            .to_ascii_uppercase();

        let (migros_res, coop_res, aldi_res, denner_res, lidl_res, ottos_res) = tokio::join!(
            async {
                if country == "CH" {
                    tokio::time::timeout(
                        Duration::from_secs(12),
                        self.fetch_migros_stores(lat, lng, radius_km, zip.as_deref(), city.as_deref()),
                    )
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Migros store lookup timed out")))
                } else {
                    Ok(Vec::new())
                }
            },
            async {
                if country == "CH" {
                    tokio::time::timeout(
                        Duration::from_secs(12),
                        self.fetch_coop_stores(lat, lng, radius_km),
                    )
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Coop store lookup timed out")))
                } else {
                    Ok(Vec::new())
                }
            },
            async {
                if country == "CH" {
                    tokio::time::timeout(
                        Duration::from_secs(15),
                        self.fetch_aldi_stores(lat, lng, radius_km),
                    )
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Aldi store lookup timed out")))
                } else {
                    Ok(Vec::new())
                }
            },
            async {
                if country == "CH" {
                    tokio::time::timeout(
                        Duration::from_secs(15),
                        self.fetch_denner_stores(lat, lng, radius_km),
                    )
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Denner store lookup timed out")))
                } else {
                    Ok(Vec::new())
                }
            },
            async {
                tokio::time::timeout(
                    Duration::from_secs(15),
                    self.fetch_lidl_stores(&country, lat, lng, radius_km),
                )
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Lidl store lookup timed out")))
            },
            async {
                if country == "CH" {
                    tokio::time::timeout(
                        Duration::from_secs(12),
                        self.fetch_ottos_stores(lat, lng, radius_km),
                    )
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Otto's store lookup timed out")))
                } else {
                    Ok(Vec::new())
                }
            }
        );

        let mut discovered = Vec::new();
        for (label, res) in [
            ("Migros", migros_res),
            ("Coop", coop_res),
            ("Aldi", aldi_res),
            ("Denner", denner_res),
            ("Lidl", lidl_res),
            ("Otto's", ottos_res),
        ] {
            match res {
                Ok(list) => discovered.extend(list),
                Err(e) => {
                    tracing::warn!("store lookup failed for {label}: {e:#}");
                    warnings.push(format!("{label}: unavailable right now"));
                }
            }
        }

        // Persist all newly discovered stores in SQLite so future lookups and deal modal
        // stock checks have full store metadata even if an upstream API hiccups.
        if !discovered.is_empty() {
            let db = self.db.clone();
            let to_save = discovered.clone();
            let _ = tokio::task::spawn_blocking(move || db.upsert_stores(&to_save)).await;
        }

        // Merge with any cached stores in SQLite within the radius and deduplicate by composite id.
        let db = self.db.clone();
        let cached = tokio::task::spawn_blocking(move || {
            db.query_stores_near(lat, lng, radius_km, None)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();

        let mut by_id: HashMap<String, StoreView> = HashMap::new();
        for mut s in cached.into_iter().chain(discovered.into_iter()) {
            let dist = haversine_km(lat, lng, s.lat, s.lng);
            if dist <= radius_km {
                s.distance_km = Some((dist * 100.0).round() / 100.0);
                by_id.insert(s.id.clone(), s);
            }
        }

        let mut stores: Vec<StoreView> = by_id.into_values().collect();
        stores.sort_by(|a, b| {
            a.distance_km
                .unwrap_or(f64::MAX)
                .total_cmp(&b.distance_km.unwrap_or(f64::MAX))
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(NearbyStoresResponse {
            center,
            radius_km,
            stores,
            warnings,
        })
    }

    pub async fn check_deal_availability(
        &self,
        req: DealAvailabilityRequest,
    ) -> Result<DealAvailability> {
        let db = self.db.clone();
        let offer_id = req.offer_id;
        let deal = tokio::task::spawn_blocking(move || db.get_deal_by_offer_id(offer_id))
            .await
            .context("join get_deal_by_offer_id")??
            .context("offer not found")?;

        let delivery = delivery_info_for_market(&deal.chain, &deal.country);
        let radius_km = req.radius_km.unwrap_or(5.0).clamp(1.0, 25.0);

        // Load user's saved stores matching this deal's market from SQLite.
        let saved_ids_set: HashSet<String> = req.saved_store_ids.iter().cloned().collect();
        let market_id_for_db = deal.market_id.clone();
        let saved_ids_for_db = req.saved_store_ids.clone();
        let db = self.db.clone();
        let (saved_matching, cached_nearby) = tokio::task::spawn_blocking(move || {
            let saved = db
                .get_stores_by_ids(&saved_ids_for_db)?
                .into_iter()
                .filter(|s| s.market_id == market_id_for_db)
                .collect::<Vec<_>>();
            let nearby = if let (Some(lat), Some(lng)) = (req.lat, req.lng) {
                db.query_stores_near(lat, lng, radius_km, Some(&market_id_for_db))?
            } else {
                Vec::new()
            };
            Ok::<_, anyhow::Error>((saved, nearby))
        })
        .await
        .context("join store lookup")??;

        // Determine a geographic anchor (user's center -> first saved store -> Zurich default for CH).
        let anchor = req
            .lat
            .zip(req.lng)
            .or_else(|| saved_matching.first().map(|s| (s.lat, s.lng)));

        // If we have an anchor and no cached nearby stores for this market yet, fetch them on the fly.
        let mut candidates_by_id: HashMap<String, StoreView> = HashMap::new();
        for s in saved_matching.iter().chain(cached_nearby.iter()) {
            let mut st = s.clone();
            if let Some((alat, alng)) = anchor {
                st.distance_km = Some((haversine_km(alat, alng, st.lat, st.lng) * 100.0).round() / 100.0);
            }
            candidates_by_id.insert(st.id.clone(), st);
        }

        if candidates_by_id.is_empty()
            && let Some((alat, alng)) = anchor
        {
            let fetched = match deal.market_id.as_str() {
                "ch:migros" => {
                    let geo = self.reverse_geocode(alat, alng).await.ok();
                    self.fetch_migros_stores(
                        alat,
                        alng,
                        radius_km,
                        geo.as_ref().and_then(|g| g.zip.as_deref()),
                        geo.as_ref().and_then(|g| g.city.as_deref()),
                    )
                    .await
                    .unwrap_or_default()
                }
                "ch:coop" => self.fetch_coop_stores(alat, alng, radius_km).await.unwrap_or_default(),
                "ch:aldi" => self.fetch_aldi_stores(alat, alng, radius_km).await.unwrap_or_default(),
                "ch:denner" => self.fetch_denner_stores(alat, alng, radius_km).await.unwrap_or_default(),
                "ch:ottos" => self.fetch_ottos_stores(alat, alng, radius_km).await.unwrap_or_default(),
                mid if mid.ends_with(":lidl") => self
                    .fetch_lidl_stores(&deal.country, alat, alng, radius_km)
                    .await
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            if !fetched.is_empty() {
                let db = self.db.clone();
                let to_save = fetched.clone();
                let _ = tokio::task::spawn_blocking(move || db.upsert_stores(&to_save)).await;
                for s in fetched {
                    candidates_by_id.insert(s.id.clone(), s);
                }
            }
        }

        // Order candidate branches: saved stores first (by distance), then other nearby stores.
        let mut ordered_candidates: Vec<StoreView> = candidates_by_id.into_values().collect();
        ordered_candidates.sort_by(|a, b| {
            let a_saved = saved_ids_set.contains(&a.id);
            let b_saved = saved_ids_set.contains(&b.id);
            b_saved
                .cmp(&a_saved)
                .then_with(|| {
                    a.distance_km
                        .unwrap_or(f64::MAX)
                        .total_cmp(&b.distance_km.unwrap_or(f64::MAX))
                })
                .then_with(|| a.name.cmp(&b.name))
        });

        // Live per-branch stock enrichment where supported (Migros, Coop, Otto's).
        if deal.is_online_only || !delivery.has_in_store {
            return Ok(DealAvailability {
                offer_id: deal.offer_id,
                market_id: deal.market_id,
                delivery,
                live_stock_checked: false,
                live_stock_note: Some("This promotion is online delivery only.".to_string()),
                branches: Vec::new(),
            });
        }

        match deal.market_id.as_str() {
            "ch:migros" => {
                let catalog_id = deal.secondary_id.as_deref().unwrap_or(&deal.external_id);
                let top_branches: Vec<StoreView> = ordered_candidates.into_iter().take(15).collect();
                if top_branches.is_empty() {
                    return Ok(DealAvailability {
                        offer_id: deal.offer_id,
                        market_id: deal.market_id,
                        delivery,
                        live_stock_checked: false,
                        live_stock_note: Some(
                            "Pick your Migros stores on the map to check live shelf stock."
                                .to_string(),
                        ),
                        branches: Vec::new(),
                    });
                }
                let cost_centers: Vec<&str> = top_branches
                    .iter()
                    .map(|s| s.external_id.as_str())
                    .collect();
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    self.fetch_migros_stock(catalog_id, &cost_centers),
                )
                .await
                {
                    Ok(Ok(stock_map)) => {
                        let branches = top_branches
                            .into_iter()
                            .map(|store| {
                                let is_saved = saved_ids_set.contains(&store.id);
                                match stock_map.get(&store.external_id).copied() {
                                    Some(qty) if qty >= 5 => StoreStockItem {
                                        store,
                                        is_saved,
                                        stock_status: "in_stock".to_string(),
                                        quantity: Some(qty),
                                    },
                                    Some(qty) if qty > 0 => StoreStockItem {
                                        store,
                                        is_saved,
                                        stock_status: "low_stock".to_string(),
                                        quantity: Some(qty),
                                    },
                                    Some(0) => StoreStockItem {
                                        store,
                                        is_saved,
                                        stock_status: "out_of_stock".to_string(),
                                        quantity: Some(0),
                                    },
                                    _ => StoreStockItem {
                                        store,
                                        is_saved,
                                        stock_status: "unknown".to_string(),
                                        quantity: None,
                                    },
                                }
                            })
                            .collect();
                        return Ok(DealAvailability {
                            offer_id: deal.offer_id,
                            market_id: deal.market_id,
                            delivery,
                            live_stock_checked: true,
                            live_stock_note: Some(
                                "Live Migros shelf stock checked just now.".to_string(),
                            ),
                            branches,
                        });
                    }
                    other => {
                        tracing::debug!("migros live stock unavailable: {other:?}");
                        let branches = wrap_unknown_branches(top_branches, &saved_ids_set);
                        return Ok(DealAvailability {
                            offer_id: deal.offer_id,
                            market_id: deal.market_id,
                            delivery,
                            live_stock_checked: false,
                            live_stock_note: Some(
                                "Live stock check temporarily unavailable; showing matching Migros branches."
                                    .to_string(),
                            ),
                            branches,
                        });
                    }
                }
            }
            "ch:coop" => {
                let Some((alat, alng)) = anchor else {
                    return Ok(DealAvailability {
                        offer_id: deal.offer_id,
                        market_id: deal.market_id,
                        delivery,
                        live_stock_checked: false,
                        live_stock_note: Some(
                            "Pick your Coop stores on the map to check live branch availability."
                                .to_string(),
                        ),
                        branches: Vec::new(),
                    });
                };

                match tokio::time::timeout(
                    Duration::from_secs(8),
                    self.fetch_coop_stock(&deal.external_id, alat, alng),
                )
                .await
                {
                    Ok(Ok(in_stock_stores)) => {
                        let in_stock_ids: HashSet<String> =
                            in_stock_stores.iter().map(|s| s.id.clone()).collect();
                        let mut merged: HashMap<String, StoreStockItem> = HashMap::new();

                        // First include all saved Coop branches so the user sees whether their
                        // favorite branch has it in stock OR out of stock.
                        for s in ordered_candidates
                            .iter()
                            .filter(|s| saved_ids_set.contains(&s.id))
                        {
                            let has_stock = in_stock_ids.contains(&s.id);
                            merged.insert(
                                s.id.clone(),
                                StoreStockItem {
                                    store: s.clone(),
                                    is_saved: true,
                                    stock_status: if has_stock {
                                        "in_stock".to_string()
                                    } else {
                                        "out_of_stock".to_string()
                                    },
                                    quantity: None,
                                },
                            );
                        }

                        // Then add nearby in-stock branches returned by Coop.
                        for mut s in in_stock_stores {
                            let dist = haversine_km(alat, alng, s.lat, s.lng);
                            s.distance_km = Some((dist * 100.0).round() / 100.0);
                            let is_saved = saved_ids_set.contains(&s.id);
                            merged.entry(s.id.clone()).or_insert(StoreStockItem {
                                store: s,
                                is_saved,
                                stock_status: "in_stock".to_string(),
                                quantity: None,
                            });
                        }

                        let mut branches: Vec<StoreStockItem> = merged.into_values().collect();
                        branches.sort_by(|a, b| {
                            b.is_saved
                                .cmp(&a.is_saved)
                                .then_with(|| {
                                    (a.stock_status != "in_stock")
                                        .cmp(&(b.stock_status != "in_stock"))
                                })
                                .then_with(|| {
                                    a.store
                                        .distance_km
                                        .unwrap_or(f64::MAX)
                                        .total_cmp(&b.store.distance_km.unwrap_or(f64::MAX))
                                })
                        });
                        branches.truncate(15);

                        let note = if deal.promo_type.as_deref() == Some("megastore_promo") {
                            "Live Coop branch stock checked just now (Megastore promotion)."
                        } else {
                            "Live Coop branch stock checked just now."
                        };
                        return Ok(DealAvailability {
                            offer_id: deal.offer_id,
                            market_id: deal.market_id,
                            delivery,
                            live_stock_checked: true,
                            live_stock_note: Some(note.to_string()),
                            branches,
                        });
                    }
                    other => {
                        tracing::debug!("coop live stock unavailable: {other:?}");
                        let branches = wrap_unknown_branches(
                            ordered_candidates.into_iter().take(12).collect(),
                            &saved_ids_set,
                        );
                        return Ok(DealAvailability {
                            offer_id: deal.offer_id,
                            market_id: deal.market_id,
                            delivery,
                            live_stock_checked: false,
                            live_stock_note: Some(
                                "Live Coop stock check temporarily unavailable; showing nearby branches."
                                    .to_string(),
                            ),
                            branches,
                        });
                    }
                }
            }
            "ch:ottos" => {
                if let Some((alat, alng)) = anchor
                    && let Ok(Ok(stock_items)) = tokio::time::timeout(
                        Duration::from_secs(8),
                        self.fetch_ottos_stock(&deal.external_id, alat, alng, &saved_ids_set),
                    )
                    .await
                {
                    let mut branches = stock_items;
                    branches.sort_by(|a, b| {
                        b.is_saved
                            .cmp(&a.is_saved)
                            .then_with(|| {
                                a.store
                                    .distance_km
                                    .unwrap_or(f64::MAX)
                                    .total_cmp(&b.store.distance_km.unwrap_or(f64::MAX))
                            })
                    });
                    branches.truncate(15);
                    return Ok(DealAvailability {
                        offer_id: deal.offer_id,
                        market_id: deal.market_id,
                        delivery,
                        live_stock_checked: true,
                        live_stock_note: Some("Live OTTO'S branch stock checked just now.".to_string()),
                        branches,
                    });
                }
            }
            _ => {}
        }

        let branches = wrap_unknown_branches(
            ordered_candidates.into_iter().take(12).collect(),
            &saved_ids_set,
        );
        let note = if branches.is_empty() {
            "Pick your favorite stores on the My Stores map to see exact branches and directions here."
                .to_string()
        } else {
            format!(
                "{} runs nationwide in-store promotions and does not expose live per-shelf inventory.",
                deal.market_name
            )
        };
        Ok(DealAvailability {
            offer_id: deal.offer_id,
            market_id: deal.market_id,
            delivery,
            live_stock_checked: false,
            live_stock_note: Some(note),
            branches,
        })
    }

    async fn resolve_location(
        &self,
        query: Option<&str>,
        lat: Option<f64>,
        lng: Option<f64>,
        country: Option<&str>,
    ) -> Result<GeoLocation> {
        if let (Some(la), Some(ln)) = (lat, lng) {
            if let Ok(rev) = self.reverse_geocode(la, ln).await {
                return Ok(rev);
            }
            return Ok(GeoLocation {
                lat: la,
                lng: ln,
                label: format!("{la:.4}, {ln:.4}"),
                zip: None,
                city: None,
            });
        }

        let raw = query.map(str::trim).filter(|s| !s.is_empty());
        let Some(q) = raw else {
            // Default to Zürich HB when nothing specified.
            return Ok(GeoLocation {
                lat: 47.3769,
                lng: 8.5417,
                label: "8001 Zürich".to_string(),
                zip: Some("8001".to_string()),
                city: Some("Zürich".to_string()),
            });
        };

        // Support pasting a Google Maps URL or raw "lat, lng" coordinate pair!
        if let Some((la, ln)) = parse_google_maps_coords(q) {
            if let Ok(rev) = self.reverse_geocode(la, ln).await {
                return Ok(rev);
            }
            return Ok(GeoLocation {
                lat: la,
                lng: ln,
                label: format!("{la:.4}, {ln:.4}"),
                zip: None,
                city: None,
            });
        }

        if let Some(quick) = quick_swiss_location(q) {
            return Ok(quick);
        }

        let cache_key = format!(
            "fwd:{}:{}",
            country.unwrap_or("ch").to_ascii_lowercase(),
            q.to_ascii_lowercase()
        );
        if let Some(hit) = self
            .geo_cache
            .lock()
            .expect("geo cache poisoned")
            .get(&cache_key)
            .cloned()
        {
            return Ok(hit);
        }

        let loc = self.geocode_nominatim(q, country).await?;
        self.geo_cache
            .lock()
            .expect("geo cache poisoned")
            .insert(cache_key, loc.clone());
        Ok(loc)
    }

    async fn geocode_nominatim(&self, query: &str, country: Option<&str>) -> Result<GeoLocation> {
        let mut url = format!(
            "https://nominatim.openstreetmap.org/search?q={}&format=json&limit=1&addressdetails=1",
            url_encode(query)
        );
        if let Some(cc) = country
            .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("all"))
        {
            url.push_str("&countrycodes=");
            url.push_str(&cc.to_ascii_lowercase());
        } else {
            url.push_str("&countrycodes=ch,de,at,it,fr");
        }

        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_static(NOMINATIM_UA));
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let val = self
            .client
            .get_json(&url, h)
            .await
            .context("geocoding location via OpenStreetMap")?;
        let first = val
            .as_array()
            .and_then(|a| a.first())
            .with_context(|| format!("Could not find location \"{query}\""))?;

        let lat = first
            .get("lat")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<f64>().ok())
            .context("invalid latitude from geocoder")?;
        let lng = first
            .get("lon")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<f64>().ok())
            .context("invalid longitude from geocoder")?;

        let addr = first.get("address");
        let zip = addr
            .and_then(|a| a.get("postcode"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let city = addr
            .and_then(|a| {
                a.get("city")
                    .or_else(|| a.get("town"))
                    .or_else(|| a.get("village"))
                    .or_else(|| a.get("municipality"))
            })
            .and_then(Value::as_str)
            .map(str::to_string);
        let label = match (&zip, &city) {
            (Some(z), Some(c)) => format!("{z} {c}"),
            (None, Some(c)) => c.clone(),
            _ => first
                .get("display_name")
                .and_then(Value::as_str)
                .map(|s| s.split(',').take(2).collect::<Vec<_>>().join(","))
                .unwrap_or_else(|| query.to_string()),
        };

        Ok(GeoLocation {
            lat,
            lng,
            label,
            zip,
            city,
        })
    }

    async fn reverse_geocode(&self, lat: f64, lng: f64) -> Result<GeoLocation> {
        let key = format!("rev:{lat:.3},{lng:.3}");
        if let Some(hit) = self
            .geo_cache
            .lock()
            .expect("geo cache poisoned")
            .get(&key)
            .cloned()
        {
            return Ok(hit);
        }

        let url = format!(
            "https://nominatim.openstreetmap.org/reverse?lat={lat:.6}&lon={lng:.6}&format=json&addressdetails=1"
        );
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_static(NOMINATIM_UA));
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let val = self.client.get_json(&url, h).await?;
        let addr = val.get("address");
        let zip = addr
            .and_then(|a| a.get("postcode"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let city = addr
            .and_then(|a| {
                a.get("city")
                    .or_else(|| a.get("town"))
                    .or_else(|| a.get("village"))
                    .or_else(|| a.get("municipality"))
            })
            .and_then(Value::as_str)
            .map(str::to_string);
        let label = match (&zip, &city) {
            (Some(z), Some(c)) => format!("{z} {c}"),
            (None, Some(c)) => c.clone(),
            _ => format!("{lat:.4}, {lng:.4}"),
        };
        let loc = GeoLocation {
            lat,
            lng,
            label,
            zip,
            city,
        };
        self.geo_cache
            .lock()
            .expect("geo cache poisoned")
            .insert(key, loc.clone());
        Ok(loc)
    }

    async fn migros_token(&self) -> Result<String> {
        if let Some((tok, ts)) = self
            .migros_token_cache
            .lock()
            .expect("migros token mutex poisoned")
            .clone()
            && ts.elapsed() < Duration::from_secs(20 * 60)
        {
            return Ok(tok);
        }

        let url = format!(
            "{MIGROS_BASE}/authentication/public/v1/api/guest?authorizationNotRequired=true"
        );
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        h.insert(USER_AGENT, HeaderValue::from_static(MIGROS_UA));
        let resp = self.client.curl_raw("GET", &url, &h, None).await?;
        if !(200..300).contains(&resp.status) {
            bail!("migros guest auth HTTP {}", resp.status);
        }
        let token = resp
            .headers
            .get("leshopch")
            .cloned()
            .context("missing leshopch token")?;
        *self
            .migros_token_cache
            .lock()
            .expect("migros token mutex poisoned") = Some((token.clone(), Instant::now()));
        Ok(token)
    }

    fn migros_headers(token: &str) -> Result<HeaderMap> {
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
        h.insert(USER_AGENT, HeaderValue::from_static(MIGROS_UA));
        h.insert(
            HeaderName::from_static("leshopch"),
            HeaderValue::from_str(token)?,
        );
        Ok(h)
    }

    async fn fetch_migros_stores(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
        zip: Option<&str>,
        city: Option<&str>,
    ) -> Result<Vec<StoreView>> {
        let token = self.migros_token().await?;
        let headers = Self::migros_headers(&token)?;

        let mut queries: Vec<String> = Vec::new();
        if let Some(z) = zip.map(str::trim).filter(|s| !s.is_empty()) {
            queries.push(z.to_string());
        }
        if let Some(c) = city.map(str::trim).filter(|s| !s.is_empty())
            && !queries.iter().any(|q| q.eq_ignore_ascii_case(c))
        {
            queries.push(c.to_string());
        }
        if queries.is_empty() {
            queries.push("Zürich".to_string());
        }

        let mut by_id: HashMap<String, StoreView> = HashMap::new();
        for q in queries {
            let url = format!(
                "{MIGROS_BASE}/store/public/v1/stores/search?query={}",
                url_encode(&q)
            );
            let resp = self.client.curl_raw("GET", &url, &headers, None).await?;
            if !(200..300).contains(&resp.status) {
                continue;
            }
            if let Ok(val) = serde_json::from_slice::<Value>(&resp.body) {
                let arr = val
                    .as_array()
                    .or_else(|| val.get("stores").and_then(Value::as_array));
                if let Some(items) = arr {
                    for raw in items {
                        if let Some(mut st) = normalize_migros_store(raw) {
                            let dist = haversine_km(lat, lng, st.lat, st.lng);
                            if dist <= radius_km {
                                st.distance_km = Some((dist * 100.0).round() / 100.0);
                                by_id.insert(st.id.clone(), st);
                            }
                        }
                    }
                }
            }
        }
        Ok(by_id.into_values().collect())
    }

    async fn fetch_migros_stock(
        &self,
        catalog_item_id: &str,
        cost_center_ids: &[&str],
    ) -> Result<HashMap<String, i64>> {
        if cost_center_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let token = self.migros_token().await?;
        let headers = Self::migros_headers(&token)?;
        let ids_param = cost_center_ids.join(",");
        let url = format!(
            "{MIGROS_BASE}/store-availability/public/v2/availabilities/products/{}?costCenterIds={}",
            url_encode(catalog_item_id),
            url_encode(&ids_param)
        );
        let resp = self.client.curl_raw("GET", &url, &headers, None).await?;
        if !(200..300).contains(&resp.status) {
            bail!("migros stock HTTP {}", resp.status);
        }
        let val: Value = serde_json::from_slice(&resp.body)?;
        Ok(parse_migros_stock_response(&val))
    }

    async fn fetch_coop_stores(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
    ) -> Result<Vec<StoreView>> {
        let ua = self
            .config
            .coop_user_agent
            .as_deref()
            .unwrap_or(COOP_DEFAULT_UA);
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_str(ua)?);
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let url = format!(
            "{COOP_BASE}/locations/searchAroundCoordinates?latitude={lat:.6}&longitude={lng:.6}&currentPage=0&pageSize=50&lang=de"
        );
        let val = self.client.get_json(&url, h).await?;
        let list = val
            .get("locations")
            .or_else(|| val.get("stores"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut out = Vec::new();
        for raw in &list {
            if let Some(mut st) = normalize_coop_store(raw) {
                let dist = haversine_km(lat, lng, st.lat, st.lng);
                if dist <= radius_km {
                    st.distance_km = Some((dist * 100.0).round() / 100.0);
                    out.push(st);
                }
            }
        }
        Ok(out)
    }

    async fn fetch_coop_stock(
        &self,
        product_code: &str,
        lat: f64,
        lng: f64,
    ) -> Result<Vec<StoreView>> {
        let ua = self
            .config
            .coop_user_agent
            .as_deref()
            .unwrap_or(COOP_DEFAULT_UA);
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_str(ua)?);
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let url = format!(
            "{COOP_BASE}/locations/searchAroundCoordinates?latitude={lat:.6}&longitude={lng:.6}&availabilityProductId={}&onlyWithAvailableProductId=true&currentPage=0&pageSize=40&lang=de",
            url_encode(product_code)
        );
        let val = self.client.get_json(&url, h).await?;
        let list = val
            .get("locations")
            .or_else(|| val.get("stores"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        Ok(list.iter().filter_map(normalize_coop_store).collect())
    }

    async fn fetch_aldi_stores(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
    ) -> Result<Vec<StoreView>> {
        let db = self.db.clone();
        let cached_count =
            tokio::task::spawn_blocking(move || db.store_count_for_market("ch:aldi"))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(0);

        if cached_count < 100 {
            let mut h = HeaderMap::new();
            h.insert(USER_AGENT, HeaderValue::from_static(ALDI_UA));
            h.insert(ACCEPT, HeaderValue::from_static("*/*"));
            h.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("de_CH"));

            let mut all_stores = Vec::new();
            let mut offset = 0usize;
            let page_size = 60usize;
            for _ in 0..8 {
                let url = format!(
                    "{ALDI_BASE}/v2/service-points?limit={page_size}&offset={offset}"
                );
                let val = self.client.get_json(&url, h.clone()).await?;
                let list = val
                    .get("data")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if list.is_empty() {
                    break;
                }
                for raw in &list {
                    if let Some(st) = normalize_aldi_store(raw) {
                        all_stores.push(st);
                    }
                }
                let total = val
                    .pointer("/meta/pagination/totalCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                offset += page_size;
                if offset >= total {
                    break;
                }
            }
            if !all_stores.is_empty() {
                let db = self.db.clone();
                let to_save = all_stores.clone();
                let _ = tokio::task::spawn_blocking(move || db.upsert_stores(&to_save)).await;
            }
        }

        let db = self.db.clone();
        tokio::task::spawn_blocking(move || db.query_stores_near(lat, lng, radius_km, Some("ch:aldi")))
            .await
            .context("join aldi store query")?
    }

    async fn fetch_denner_stores(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
    ) -> Result<Vec<StoreView>> {
        let db = self.db.clone();
        let cached_count =
            tokio::task::spawn_blocking(move || db.store_count_for_market("ch:denner"))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(0);

        if cached_count < 100 {
            let token = self.denner_access_token().await?;
            let mut h = HeaderMap::new();
            h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            h.insert(USER_AGENT, HeaderValue::from_static(DENNER_UA));
            h.insert(ACCEPT, HeaderValue::from_static("*/*"));
            h.insert(
                ACCEPT_LANGUAGE,
                HeaderValue::from_static("en-US;q=1.0, de-CH;q=0.9"),
            );
            h.insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {token}"))?,
            );

            let val = self
                .client
                .get_json(&format!("{DENNER_BASE}/api/m/stores"), h)
                .await?;
            let list = val
                .get("stores")
                .and_then(Value::as_array)
                .or_else(|| val.as_array())
                .cloned()
                .unwrap_or_default();
            let all_stores: Vec<StoreView> = list.iter().filter_map(normalize_denner_store).collect();
            if !all_stores.is_empty() {
                let db = self.db.clone();
                let to_save = all_stores;
                let _ = tokio::task::spawn_blocking(move || db.upsert_stores(&to_save)).await;
            }
        }

        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            db.query_stores_near(lat, lng, radius_km, Some("ch:denner"))
        })
        .await
        .context("join denner store query")?
    }

    async fn denner_access_token(&self) -> Result<String> {
        if let Some(jwt) = self
            .config
            .denner_jwt
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            return Ok(jwt.to_string());
        }
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        h.insert(USER_AGENT, HeaderValue::from_static(DENNER_UA));
        h.insert(ACCEPT, HeaderValue::from_static("*/*"));
        let signup = self
            .client
            .post_json(
                &format!("{DENNER_BASE}/api/auth/m/signup"),
                h.clone(),
                &json!({ "appId": DENNER_APP_ID }),
            )
            .await?;
        let client_id = signup
            .get("clientId")
            .and_then(Value::as_str)
            .context("missing denner clientId")?;
        let signin = self
            .client
            .post_json(
                &format!("{DENNER_BASE}/api/auth/m/signin"),
                h,
                &json!({ "appId": DENNER_APP_ID, "clientId": client_id }),
            )
            .await?;
        signin
            .get("accessToken")
            .and_then(Value::as_str)
            .map(str::to_string)
            .context("missing denner accessToken")
    }

    async fn fetch_lidl_stores(
        &self,
        country: &str,
        lat: f64,
        lng: f64,
        radius_km: f64,
    ) -> Result<Vec<StoreView>> {
        let cc = country.to_ascii_uppercase();
        let market_id = format!("{}:lidl", cc.to_ascii_lowercase());
        let db = self.db.clone();
        let mid_check = market_id.clone();
        let cached_count =
            tokio::task::spawn_blocking(move || db.store_count_for_market(&mid_check))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(0);

        if cached_count < 20 {
            let mut h = HeaderMap::new();
            h.insert(USER_AGENT, HeaderValue::from_static(LIDL_UA));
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
            h.insert(ACCEPT, HeaderValue::from_static("*/*"));

            let url = format!("https://stores.lidlplus.com/api/v4/{cc}");
            let val = self.client.get_json(&url, h).await?;
            let list = val.as_array().cloned().unwrap_or_default();
            let all_stores: Vec<StoreView> = list
                .iter()
                .filter_map(|raw| normalize_lidl_store(raw, &cc))
                .collect();
            if !all_stores.is_empty() {
                let db = self.db.clone();
                let _ = tokio::task::spawn_blocking(move || db.upsert_stores(&all_stores)).await;
            }
        }

        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            db.query_stores_near(lat, lng, radius_km, Some(&market_id))
        })
        .await
        .context("join lidl store query")?
    }

    async fn fetch_ottos_stores(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
    ) -> Result<Vec<StoreView>> {
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_static(MIGROS_UA));
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let url = format!(
            "{OTTOS_BASE}/stores?latitude={lat:.6}&longitude={lng:.6}&radius={radius_km:.1}&fields=FULL"
        );
        let val = self.client.get_json(&url, h).await?;
        let list = val
            .get("stores")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for raw in &list {
            if let Some(mut st) = normalize_ottos_store(raw) {
                let dist = haversine_km(lat, lng, st.lat, st.lng);
                if dist <= radius_km {
                    st.distance_km = Some((dist * 100.0).round() / 100.0);
                    out.push(st);
                }
            }
        }
        Ok(out)
    }

    async fn fetch_ottos_stock(
        &self,
        product_code: &str,
        lat: f64,
        lng: f64,
        saved_ids: &HashSet<String>,
    ) -> Result<Vec<StoreStockItem>> {
        let mut h = HeaderMap::new();
        h.insert(USER_AGENT, HeaderValue::from_static(MIGROS_UA));
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let url = format!(
            "{OTTOS_BASE}/products/{}/stock?latitude={lat:.6}&longitude={lng:.6}&onlyOpen=false&hideOutOfStock=false&currentPage=0&lang=de&curr=CHF&fields=DEFAULT,stores(DEFAULT,features)",
            url_encode(product_code)
        );
        let val = self.client.get_json(&url, h).await?;
        Ok(parse_ottos_stock_response(&val, lat, lng, saved_ids))
    }
}

fn wrap_unknown_branches(
    stores: Vec<StoreView>,
    saved_ids: &HashSet<String>,
) -> Vec<StoreStockItem> {
    stores
        .into_iter()
        .map(|store| {
            let is_saved = saved_ids.contains(&store.id);
            StoreStockItem {
                store,
                is_saved,
                stock_status: "unknown".to_string(),
                quantity: None,
            }
        })
        .collect()
}

pub fn normalize_migros_store(raw: &Value) -> Option<StoreView> {
    let ext_id = raw
        .get("costCenterId")
        .or_else(|| raw.get("storeId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let raw_name = raw
        .get("storeName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let name = if raw_name.to_ascii_lowercase().contains("migros")
        || raw_name.to_ascii_lowercase().contains("daily")
    {
        raw_name.to_string()
    } else {
        format!("Migros {raw_name}")
    };
    let loc = raw.get("location")?;
    let lat = loc.get("latitude").and_then(Value::as_f64)?;
    let lng = loc.get("longitude").and_then(Value::as_f64)?;
    if lat.abs() < 0.01 && lng.abs() < 0.01 {
        return None;
    }

    let opening_hours = raw
        .get("openingHours")
        .and_then(Value::as_array)
        .and_then(|days| days.first())
        .and_then(|day| day.get("hours"))
        .and_then(Value::as_array)
        .and_then(|hours| {
            hours
                .iter()
                .find(|h| !h.get("invalidated").and_then(Value::as_bool).unwrap_or(false))
        })
        .and_then(|slot| {
            let o = slot.get("open").and_then(Value::as_str)?;
            let c = slot.get("close").and_then(Value::as_str)?;
            let ot = o.split_whitespace().last().unwrap_or(o);
            let ct = c.split_whitespace().last().unwrap_or(c);
            Some(format!("{ot}–{ct}"))
        });

    Some(StoreView {
        id: StoreView::composite_id("ch:migros", &ext_id),
        market_id: "ch:migros".to_string(),
        chain: "migros".to_string(),
        country: "CH".to_string(),
        market_name: "Migros (CH)".to_string(),
        external_id: ext_id,
        name,
        street: non_empty(loc.get("address").and_then(Value::as_str)),
        zip: non_empty(loc.get("zip").and_then(Value::as_str)),
        city: non_empty(loc.get("city").and_then(Value::as_str)),
        lat,
        lng,
        distance_km: None,
        opening_hours,
        is_megastore: false,
        is_pickup_possible: false,
    })
}

pub fn normalize_coop_store(raw: &Value) -> Option<StoreView> {
    let ext_id = raw
        .get("vstId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let name = raw
        .get("displayName")
        .or_else(|| raw.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let gp = raw.get("geoPoint")?;
    let lat = gp.get("latitude").and_then(Value::as_f64)?;
    let lng = gp.get("longitude").and_then(Value::as_f64)?;
    if lat.abs() < 0.01 && lng.abs() < 0.01 {
        return None;
    }

    let addr = raw.get("address");
    let street = {
        let l1 = addr.and_then(|a| a.get("line1")).and_then(Value::as_str).unwrap_or("").trim();
        let l2 = addr.and_then(|a| a.get("line2")).and_then(Value::as_str).unwrap_or("").trim();
        let joined = [l1, l2].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        if joined.is_empty() { None } else { Some(joined) }
    };

    Some(StoreView {
        id: StoreView::composite_id("ch:coop", &ext_id),
        market_id: "ch:coop".to_string(),
        chain: "coop".to_string(),
        country: "CH".to_string(),
        market_name: "Coop (CH)".to_string(),
        external_id: ext_id,
        name,
        street,
        zip: non_empty(addr.and_then(|a| a.get("postalCode")).and_then(Value::as_str)),
        city: non_empty(addr.and_then(|a| a.get("town")).and_then(Value::as_str)),
        lat,
        lng,
        distance_km: raw.get("distance").and_then(Value::as_f64),
        opening_hours: non_empty(raw.get("currentOpeningHours").and_then(Value::as_str)),
        is_megastore: raw.get("isMegastore").and_then(Value::as_bool).unwrap_or(false),
        is_pickup_possible: raw
            .get("isPickupPossible")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

pub fn normalize_aldi_store(raw: &Value) -> Option<StoreView> {
    let ext_id = raw
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let addr = raw.get("address")?;
    let lat = parse_json_f64(addr.get("latitude"))?;
    let lng = parse_json_f64(addr.get("longitude"))?;
    if lat.abs() < 0.01 && lng.abs() < 0.01 {
        return None;
    }

    let raw_name = non_empty(raw.get("name").and_then(Value::as_str));
    let city = non_empty(addr.get("city").and_then(Value::as_str));
    let name = match (city.as_deref(), raw_name.as_deref()) {
        (Some(c), Some(n)) if !n.to_ascii_lowercase().contains(&c.to_ascii_lowercase()) => {
            format!("ALDI {c} ({n})")
        }
        (_, Some(n)) => format!("ALDI {n}"),
        (Some(c), None) => format!("ALDI {c}"),
        (None, None) => format!("ALDI {ext_id}"),
    };

    Some(StoreView {
        id: StoreView::composite_id("ch:aldi", &ext_id),
        market_id: "ch:aldi".to_string(),
        chain: "aldi".to_string(),
        country: "CH".to_string(),
        market_name: "Aldi Suisse (CH)".to_string(),
        external_id: ext_id,
        name,
        street: non_empty(addr.get("address1").and_then(Value::as_str)),
        zip: non_empty(addr.get("zipCode").and_then(Value::as_str)),
        city,
        lat,
        lng,
        distance_km: None,
        opening_hours: None,
        is_megastore: false,
        is_pickup_possible: false,
    })
}

pub fn normalize_denner_store(raw: &Value) -> Option<StoreView> {
    let ext_id = raw
        .get("id")
        .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string())))
        .filter(|s| !s.trim().is_empty())?;
    let coord = raw.get("coord")?;
    let lat = coord.get("lat").and_then(Value::as_f64)?;
    let lng = coord.get("lng").and_then(Value::as_f64)?;
    if lat.abs() < 0.01 && lng.abs() < 0.01 {
        return None;
    }
    let addr = raw.get("address");
    let street = {
        let st = addr.and_then(|a| a.get("street")).and_then(Value::as_str).unwrap_or("").trim();
        let nr = addr.and_then(|a| a.get("number")).and_then(Value::as_str).unwrap_or("").trim();
        let joined = [st, nr].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        if joined.is_empty() { None } else { Some(joined) }
    };
    let city = non_empty(addr.and_then(|a| a.get("city")).and_then(Value::as_str));
    let kind = raw
        .get("type")
        .and_then(|t| {
            t.as_str()
                .or_else(|| t.get("de").and_then(Value::as_str))
                .or_else(|| t.get("fr").and_then(Value::as_str))
                .or_else(|| t.get("it").and_then(Value::as_str))
        })
        .unwrap_or("Denner");
    let name = match (city.as_deref(), street.as_deref()) {
        (Some(c), Some(s)) => format!("{kind} {c} ({s})"),
        (Some(c), None) => format!("{kind} {c}"),
        _ => kind.to_string(),
    };

    Some(StoreView {
        id: StoreView::composite_id("ch:denner", &ext_id),
        market_id: "ch:denner".to_string(),
        chain: "denner".to_string(),
        country: "CH".to_string(),
        market_name: "Denner (CH)".to_string(),
        external_id: ext_id,
        name,
        street,
        zip: non_empty(addr.and_then(|a| a.get("zipCode")).and_then(Value::as_str)),
        city,
        lat,
        lng,
        distance_km: None,
        opening_hours: None,
        is_megastore: false,
        is_pickup_possible: false,
    })
}

pub fn normalize_lidl_store(raw: &Value, country: &str) -> Option<StoreView> {
    let ext_id = raw
        .get("storeKey")
        .or_else(|| raw.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let loc = raw.get("location").or_else(|| raw.get("coordinates"))?;
    let lat = loc.get("latitude").and_then(Value::as_f64)?;
    let lng = loc.get("longitude").and_then(Value::as_f64)?;
    if lat.abs() < 0.01 && lng.abs() < 0.01 {
        return None;
    }

    let cc = country.to_ascii_uppercase();
    let market_id = format!("{}:lidl", cc.to_ascii_lowercase());
    let raw_name = non_empty(raw.get("name").and_then(Value::as_str));
    let city = non_empty(raw.get("locality").and_then(Value::as_str));
    let name = match raw_name {
        Some(n) if n.to_ascii_lowercase().contains("lidl") => n,
        Some(n) => format!("Lidl {n}"),
        None => format!("Lidl {}", city.as_deref().unwrap_or(&ext_id)),
    };

    Some(StoreView {
        id: StoreView::composite_id(&market_id, &ext_id),
        market_id,
        chain: "lidl".to_string(),
        country: cc.clone(),
        market_name: format!("Lidl ({cc})"),
        external_id: ext_id,
        name,
        street: non_empty(raw.get("address").and_then(Value::as_str)),
        zip: non_empty(raw.get("postalCode").and_then(Value::as_str)),
        city,
        lat,
        lng,
        distance_km: None,
        opening_hours: non_empty(raw.get("schedule").and_then(Value::as_str)),
        is_megastore: false,
        is_pickup_possible: false,
    })
}

pub fn normalize_ottos_store(raw: &Value) -> Option<StoreView> {
    let ext_id = raw
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let name = raw
        .get("displayName")
        .or_else(|| raw.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let gp = raw.get("geoPoint")?;
    let lat = gp.get("latitude").and_then(Value::as_f64)?;
    let lng = gp.get("longitude").and_then(Value::as_f64)?;
    if lat.abs() < 0.01 && lng.abs() < 0.01 {
        return None;
    }

    let addr = raw.get("address");
    let street = {
        let l1 = addr.and_then(|a| a.get("line1")).and_then(Value::as_str).unwrap_or("").trim();
        let l2 = addr.and_then(|a| a.get("line2")).and_then(Value::as_str).unwrap_or("").trim();
        let joined = [l1, l2].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        if joined.is_empty() { None } else { Some(joined) }
    };

    let opening_hours = raw
        .get("todaySchedule")
        .and_then(|sched| {
            if sched.get("closed").and_then(Value::as_bool).unwrap_or(false) {
                return Some("Closed today".to_string());
            }
            let o = sched.pointer("/openingTime/formattedHour").and_then(Value::as_str)?;
            let c = sched.pointer("/closingTime/formattedHour").and_then(Value::as_str)?;
            Some(format!("{o}–{c}"))
        });

    Some(StoreView {
        id: StoreView::composite_id("ch:ottos", &ext_id),
        market_id: "ch:ottos".to_string(),
        chain: "ottos".to_string(),
        country: "CH".to_string(),
        market_name: "OTTO'S (CH)".to_string(),
        external_id: ext_id,
        name,
        street,
        zip: non_empty(addr.and_then(|a| a.get("postalCode")).and_then(Value::as_str)),
        city: non_empty(addr.and_then(|a| a.get("town")).and_then(Value::as_str)),
        lat,
        lng,
        distance_km: None,
        opening_hours,
        is_megastore: false,
        is_pickup_possible: true,
    })
}

pub fn parse_migros_stock_response(val: &Value) -> HashMap<String, i64> {
    let mut map = HashMap::new();
    if let Some(arr) = val.get("availabilities").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str)
                && let Some(stock) = item.get("stock").and_then(Value::as_i64)
            {
                map.insert(id.to_string(), stock);
            }
        }
    }
    map
}

pub fn parse_ottos_stock_response(
    val: &Value,
    lat: f64,
    lng: f64,
    saved_ids: &HashSet<String>,
) -> Vec<StoreStockItem> {
    let mut out = Vec::new();
    if let Some(arr) = val.get("stores").and_then(Value::as_array) {
        for raw in arr {
            if let Some(mut store) = normalize_ottos_store(raw) {
                store.distance_km =
                    Some((haversine_km(lat, lng, store.lat, store.lng) * 100.0).round() / 100.0);
                let raw_status = raw
                    .pointer("/stockInfo/stockLevelStatus")
                    .and_then(Value::as_str)
                    .unwrap_or("outOfStock");
                let stock_status = match raw_status {
                    "inStock" => "in_stock",
                    "lowStock" => "low_stock",
                    "outOfStock" => "out_of_stock",
                    _ => "unknown",
                }
                .to_string();
                let quantity = raw.pointer("/stockInfo/stockLevel").and_then(Value::as_i64);
                let is_saved = saved_ids.contains(&store.id);
                out.push(StoreStockItem {
                    store,
                    is_saved,
                    stock_status,
                    quantity,
                });
            }
        }
    }
    out
}

/// Extract (lat, lng) from a pasted Google Maps URL (`@lat,lng`, `!3dLAT!4dLNG`, `q=lat,lng`,
/// `query=lat,lng`, `ll=lat,lng`) or plain `"lat, lng"` text.
pub fn parse_google_maps_coords(input: &str) -> Option<(f64, f64)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }

    // Pattern 1: !3d<lat>!4d<lng> (exact pin coordinate in Google Maps place URLs)
    if let Some(i3) = s.find("!3d") {
        let after3 = &s[i3 + 3..];
        if let Some(i4) = after3.find("!4d") {
            let lat_str = &after3[..i4];
            let rest4 = &after3[i4 + 3..];
            let lng_str: String = rest4
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            if let (Ok(la), Ok(ln)) = (lat_str.parse::<f64>(), lng_str.parse::<f64>())
                && valid_coords(la, ln)
            {
                return Some((la, ln));
            }
        }
    }

    // Pattern 2: @<lat>,<lng>
    if let Some(at) = s.find('@') {
        let rest = &s[at + 1..];
        let mut parts = rest.split(',');
        if let (Some(la_s), Some(ln_s)) = (parts.next(), parts.next()) {
            let ln_clean: String = ln_s
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                .collect();
            if let (Ok(la), Ok(ln)) = (la_s.parse::<f64>(), ln_clean.parse::<f64>())
                && valid_coords(la, ln)
            {
                return Some((la, ln));
            }
        }
    }

    // Pattern 3: query=, q=, ll=
    for key in ["query=", "q=", "ll="] {
        if let Some(idx) = s.find(key) {
            let rest = &s[idx + key.len()..];
            let token = rest.split('&').next().unwrap_or(rest).replace("%2C", ",").replace("%2c", ",");
            if let Some(pair) = parse_plain_lat_lng(&token) {
                return Some(pair);
            }
        }
    }

    // Pattern 4: plain "47.3769, 8.5417"
    parse_plain_lat_lng(s)
}

fn parse_plain_lat_lng(s: &str) -> Option<(f64, f64)> {
    let mut parts = s.split(',');
    let la = parts.next()?.trim().parse::<f64>().ok()?;
    let ln = parts.next()?.trim().parse::<f64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if valid_coords(la, ln) {
        Some((la, ln))
    } else {
        None
    }
}

fn valid_coords(lat: f64, lng: f64) -> bool {
    lat.is_finite() && lng.is_finite() && (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lng)
}

/// Instant built-in lookup for common Swiss PLZs and cities so frequent searches need 0ms.
pub fn quick_swiss_location(query: &str) -> Option<GeoLocation> {
    let q = query.trim().to_ascii_lowercase();
    let table: &[(&str, &str, &str, f64, f64)] = &[
        ("8001", "8001", "Zürich", 47.3769, 8.5417),
        ("8002", "8002", "Zürich", 47.3647, 8.5312),
        ("8003", "8003", "Zürich", 47.3712, 8.5177),
        ("8004", "8004", "Zürich", 47.3765, 8.5249),
        ("8005", "8005", "Zürich", 47.3865, 8.5256),
        ("8006", "8006", "Zürich", 47.3869, 8.5453),
        ("8008", "8008", "Zürich", 47.3586, 8.5553),
        ("8032", "8032", "Zürich", 47.3679, 8.5579),
        ("8037", "8037", "Zürich", 47.3947, 8.5253),
        ("8038", "8038", "Zürich", 47.3435, 8.5318),
        ("8045", "8045", "Zürich", 47.3627, 8.5162),
        ("8046", "8046", "Zürich", 47.4193, 8.5082),
        ("8047", "8047", "Zürich", 47.3759, 8.4976),
        ("8048", "8048", "Zürich", 47.3895, 8.4886),
        ("8049", "8049", "Zürich", 47.4021, 8.4979),
        ("8050", "8050", "Zürich", 47.4114, 8.5441),
        ("8051", "8051", "Zürich", 47.4055, 8.5736),
        ("8052", "8052", "Zürich", 47.4203, 8.5469),
        ("8055", "8055", "Zürich", 47.3679, 8.5094),
        ("8057", "8057", "Zürich", 47.3999, 8.5419),
        ("zürich", "8001", "Zürich", 47.3769, 8.5417),
        ("zurich", "8001", "Zürich", 47.3769, 8.5417),
        ("oerlikon", "8050", "Zürich", 47.4114, 8.5441),
        ("winterthur", "8400", "Winterthur", 47.4988, 8.7237),
        ("8400", "8400", "Winterthur", 47.4988, 8.7237),
        ("basel", "4001", "Basel", 47.5596, 7.5886),
        ("4001", "4001", "Basel", 47.5596, 7.5886),
        ("4051", "4051", "Basel", 47.5546, 7.5897),
        ("bern", "3011", "Bern", 46.9480, 7.4474),
        ("3011", "3011", "Bern", 46.9480, 7.4474),
        ("genf", "1201", "Genève", 46.2044, 6.1432),
        ("geneva", "1201", "Genève", 46.2044, 6.1432),
        ("genève", "1201", "Genève", 46.2044, 6.1432),
        ("1201", "1201", "Genève", 46.2044, 6.1432),
        ("lausanne", "1003", "Lausanne", 46.5197, 6.6323),
        ("1003", "1003", "Lausanne", 46.5197, 6.6323),
        ("luzern", "6003", "Luzern", 47.0502, 8.3093),
        ("lucerne", "6003", "Luzern", 47.0502, 8.3093),
        ("6003", "6003", "Luzern", 47.0502, 8.3093),
        ("zug", "6300", "Zug", 47.1724, 8.5172),
        ("6300", "6300", "Zug", 47.1724, 8.5172),
        ("st. gallen", "9000", "St. Gallen", 47.4245, 9.3767),
        ("9000", "9000", "St. Gallen", 47.4245, 9.3767),
        ("baden", "5400", "Baden", 47.4733, 8.3059),
        ("5400", "5400", "Baden", 47.4733, 8.3059),
        ("uster", "8610", "Uster", 47.3471, 8.7209),
        ("8610", "8610", "Uster", 47.3471, 8.7209),
        ("dübendorf", "8600", "Dübendorf", 47.3970, 8.6184),
        ("8600", "8600", "Dübendorf", 47.3970, 8.6184),
        ("wallisellen", "8304", "Wallisellen", 47.4149, 8.5944),
        ("8304", "8304", "Wallisellen", 47.4149, 8.5944),
        ("kloten", "8302", "Kloten", 47.4514, 8.5849),
        ("8302", "8302", "Kloten", 47.4514, 8.5849),
        ("dietikon", "8953", "Dietikon", 47.4017, 8.4002),
        ("8953", "8953", "Dietikon", 47.4017, 8.4002),
        ("lugano", "6900", "Lugano", 46.0037, 8.9511),
        ("6900", "6900", "Lugano", 46.0037, 8.9511),
    ];

    for (key, zip, city, lat, lng) in table {
        if q == *key {
            return Some(GeoLocation {
                lat: *lat,
                lng: *lng,
                label: format!("{zip} {city}"),
                zip: Some((*zip).to_string()),
                city: Some((*city).to_string()),
            });
        }
    }
    None
}

fn parse_json_f64(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    val.as_f64()
        .or_else(|| val.as_str().and_then(|s| s.parse::<f64>().ok()))
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_google_maps_urls_and_plain_coordinates() {
        let (la, ln) = parse_google_maps_coords(
            "https://www.google.com/maps/place/Migros/@47.375286,8.536137,17z/data=!3m1!4b1!4m6!3m5!1s0x0!8m2!3d47.375100!4d8.536200",
        )
        .unwrap();
        assert!((la - 47.3751).abs() < 1e-6);
        assert!((ln - 8.5362).abs() < 1e-6);

        let (la2, ln2) =
            parse_google_maps_coords("https://www.google.com/maps/@47.3769,8.5417,15z").unwrap();
        assert!((la2 - 47.3769).abs() < 1e-6);
        assert!((ln2 - 8.5417).abs() < 1e-6);

        let (la3, ln3) =
            parse_google_maps_coords("https://maps.google.com/?q=47.3865,8.5256").unwrap();
        assert!((la3 - 47.3865).abs() < 1e-6);
        assert!((ln3 - 8.5256).abs() < 1e-6);

        let (la4, ln4) = parse_google_maps_coords("47.3769, 8.5417").unwrap();
        assert!((la4 - 47.3769).abs() < 1e-6);
        assert!((ln4 - 8.5417).abs() < 1e-6);

        assert!(parse_google_maps_coords("8001").is_none());
        assert!(parse_google_maps_coords("Zürich").is_none());
    }

    #[test]
    fn quick_swiss_location_matches_zip_and_city() {
        let zh = quick_swiss_location("8001").unwrap();
        assert_eq!(zh.city.as_deref(), Some("Zürich"));
        assert_eq!(zh.zip.as_deref(), Some("8001"));

        let oerlikon = quick_swiss_location("Oerlikon").unwrap();
        assert_eq!(oerlikon.zip.as_deref(), Some("8050"));
    }

    #[test]
    fn normalizes_all_six_chain_store_payloads() {
        let migros = normalize_migros_store(&json!({
            "costCenterId": "0150202",
            "storeName": "Zürich - City",
            "location": {
                "address": "Löwenstrasse 31-35",
                "zip": "8001",
                "city": "Zürich",
                "latitude": 47.375286,
                "longitude": 8.536137
            },
            "openingHours": [{
                "date": "2026-12-19",
                "hours": [{"open": "2026-12-19 09:00", "close": "2026-12-19 20:00", "invalidated": false}]
            }]
        }))
        .unwrap();
        assert_eq!(migros.id, "ch:migros::0150202");
        assert_eq!(migros.name, "Migros Zürich - City");
        assert_eq!(migros.opening_hours.as_deref(), Some("09:00–20:00"));

        let coop = normalize_coop_store(&json!({
            "vstId": "1905",
            "name": "Coop Supermarkt Zürich Bahnhofbrücke",
            "isMegastore": true,
            "isPickupPossible": true,
            "currentOpeningHours": "06:00 - 22:00",
            "address": {"line1": "Bahnhofbrücke", "line2": "1", "postalCode": "8001", "town": "Zürich"},
            "geoPoint": {"latitude": 47.3767, "longitude": 8.5421}
        }))
        .unwrap();
        assert_eq!(coop.id, "ch:coop::1905");
        assert!(coop.is_megastore);
        assert!(coop.is_pickup_possible);
        assert_eq!(coop.street.as_deref(), Some("Bahnhofbrücke 1"));

        let aldi = normalize_aldi_store(&json!({
            "id": "E102",
            "name": "Weststrasse 22",
            "address": {
                "address1": "Weststrasse 22",
                "city": "Weinfelden",
                "zipCode": "8570",
                "latitude": "47.568471",
                "longitude": "9.095735"
            }
        }))
        .unwrap();
        assert_eq!(aldi.id, "ch:aldi::E102");
        assert_eq!(aldi.name, "ALDI Weinfelden (Weststrasse 22)");

        let denner = normalize_denner_store(&json!({
            "id": "bcb8a388",
            "type": {"de": "Denner"},
            "address": {"street": "Werdstrasse", "number": "36", "zipCode": "8004", "city": "Zürich"},
            "coord": {"lat": 47.3728, "lng": 8.5295}
        }))
        .unwrap();
        assert_eq!(denner.id, "ch:denner::bcb8a388");
        assert_eq!(denner.street.as_deref(), Some("Werdstrasse 36"));

        let lidl = normalize_lidl_store(
            &json!({
                "storeKey": "CH0100",
                "name": "Arbon (Fil.Nr. 0100)",
                "address": "Pündtstrasse 7",
                "postalCode": "9320",
                "locality": "Arbon",
                "location": {"latitude": 47.49878, "longitude": 9.42071}
            }),
            "CH",
        )
        .unwrap();
        assert_eq!(lidl.id, "ch:lidl::CH0100");
        assert_eq!(lidl.name, "Lidl Arbon (Fil.Nr. 0100)");

        let ottos = normalize_ottos_store(&json!({
            "name": "0074",
            "displayName": "OTTO'S Wettingen",
            "address": {"line1": "Landstrasse", "line2": "99", "postalCode": "5430", "town": "Wettingen"},
            "geoPoint": {"latitude": 47.465, "longitude": 8.325},
            "todaySchedule": {"closed": false, "openingTime": {"formattedHour": "08:30"}, "closingTime": {"formattedHour": "19:00"}}
        }))
        .unwrap();
        assert_eq!(ottos.id, "ch:ottos::0074");
        assert_eq!(ottos.opening_hours.as_deref(), Some("08:30–19:00"));
    }

    #[test]
    fn parses_migros_and_ottos_live_stock_responses() {
        let m = parse_migros_stock_response(&json!({
            "availabilities": [
                {"id": "0150202", "stock": 199},
                {"id": "0150362", "stock": 0}
            ],
            "catalogItemId": 100005503
        }));
        assert_eq!(m.get("0150202"), Some(&199));
        assert_eq!(m.get("0150362"), Some(&0));

        let saved: HashSet<String> = ["ch:ottos::0074".to_string()].into_iter().collect();
        let o = parse_ottos_stock_response(
            &json!({
                "stores": [{
                    "name": "0074",
                    "displayName": "OTTO'S Wettingen",
                    "geoPoint": {"latitude": 47.465, "longitude": 8.325},
                    "stockInfo": {"stockLevel": 14, "stockLevelStatus": "inStock"}
                }]
            }),
            47.46,
            8.32,
            &saved,
        );
        assert_eq!(o.len(), 1);
        assert!(o[0].is_saved);
        assert_eq!(o[0].stock_status, "in_stock");
        assert_eq!(o[0].quantity, Some(14));
    }
}
