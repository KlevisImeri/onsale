use dioxus::prelude::*;

use crate::model::{GeoLocation, MarketSummary, StoreView};

#[derive(Clone, Copy)]
pub struct StorePrefs {
    pub saved_stores: Signal<Vec<StoreView>>,
    pub saved_location: Signal<Option<GeoLocation>>,
    pub radius_km: Signal<f64>,
    pub hydrated: Signal<bool>,
}

impl StorePrefs {
    pub fn provide() -> Self {
        let saved_stores = use_signal(Vec::<StoreView>::new);
        let saved_location = use_signal(|| Option::<GeoLocation>::None);
        let radius_km = use_signal(|| 3.0_f64);
        let hydrated = use_signal(|| false);

        let prefs = Self {
            saved_stores,
            saved_location,
            radius_km,
            hydrated,
        };

        // Load saved stores & location from localStorage once on the client.
        use_effect(move || {
            let mut stores_sig = saved_stores;
            let mut loc_sig = saved_location;
            let mut rad_sig = radius_km;
            let mut hyd_sig = hydrated;
            spawn(async move {
                let mut eval = document::eval(
                    r#"
                    try {
                        const stores = localStorage.getItem("onsale_my_stores_v1") || "[]";
                        const loc = localStorage.getItem("onsale_location_v1") || "null";
                        const rad = localStorage.getItem("onsale_radius_km_v1") || "3";
                        dioxus.send({ stores, loc, rad });
                    } catch (e) {
                        dioxus.send({ stores: "[]", loc: "null", rad: "3" });
                    }
                    "#,
                );
                if let Ok(val) = eval.recv::<serde_json::Value>().await {
                    if let Some(s_str) = val.get("stores").and_then(|v| v.as_str())
                        && let Ok(parsed) = serde_json::from_str::<Vec<StoreView>>(s_str)
                    {
                        stores_sig.set(parsed);
                    }
                    if let Some(l_str) = val.get("loc").and_then(|v| v.as_str())
                        && let Ok(parsed) = serde_json::from_str::<Option<GeoLocation>>(l_str)
                    {
                        loc_sig.set(parsed);
                    }
                    if let Some(r_str) = val.get("rad").and_then(|v| v.as_str())
                        && let Ok(r) = r_str.parse::<f64>()
                        && r.is_finite()
                        && (0.5..=30.0).contains(&r)
                    {
                        rad_sig.set(r);
                    }
                }
                hyd_sig.set(true);
            });
        });

        use_context_provider(|| prefs);
        prefs
    }

    pub fn is_saved(&self, store_id: &str) -> bool {
        self.saved_stores.read().iter().any(|s| s.id == store_id)
    }

    pub fn toggle_store(&mut self, store: StoreView) {
        {
            let mut list = self.saved_stores.write();
            if let Some(pos) = list.iter().position(|s| s.id == store.id) {
                list.remove(pos);
            } else {
                list.push(store);
            }
        }
        self.persist_stores();
    }

    pub fn add_stores(&mut self, stores: &[StoreView]) {
        {
            let mut list = self.saved_stores.write();
            for s in stores {
                if !list.iter().any(|existing| existing.id == s.id) {
                    list.push(s.clone());
                }
            }
        }
        self.persist_stores();
    }

    pub fn remove_store(&mut self, store_id: &str) {
        {
            let mut list = self.saved_stores.write();
            list.retain(|s| s.id != store_id);
        }
        self.persist_stores();
    }

    pub fn clear_stores(&mut self) {
        self.saved_stores.write().clear();
        self.persist_stores();
    }

    pub fn set_location(&mut self, loc: GeoLocation, radius_km: f64) {
        self.saved_location.set(Some(loc.clone()));
        self.radius_km.set(radius_km);
        let loc_json = serde_json::to_string(&loc).unwrap_or_else(|_| "null".to_string());
        let loc_escaped = serde_json::to_string(&loc_json).unwrap_or_else(|_| "\"null\"".to_string());
        let js = format!(
            "try {{ localStorage.setItem('onsale_location_v1', {loc_escaped}); localStorage.setItem('onsale_radius_km_v1', '{radius_km}'); }} catch (e) {{}}"
        );
        let _ = document::eval(&js);
    }

    fn persist_stores(&self) {
        let json = serde_json::to_string(&*self.saved_stores.read()).unwrap_or_else(|_| "[]".to_string());
        let escaped = serde_json::to_string(&json).unwrap_or_else(|_| "\"[]\"".to_string());
        let js = format!(
            "try {{ localStorage.setItem('onsale_my_stores_v1', {escaped}); }} catch (e) {{}}"
        );
        let _ = document::eval(&js);
    }
}

/// Build a whole-chain StoreView entry (external_id = "*") for 1-click presets like
/// "Add all CH stores" or toggling an entire supermarket chain.
pub fn whole_chain_store(m: &MarketSummary) -> StoreView {
    StoreView {
        id: StoreView::composite_id(&m.id, "*"),
        market_id: m.id.clone(),
        chain: m.chain.clone(),
        country: m.country.clone(),
        market_name: m.display_name.clone(),
        external_id: "*".to_string(),
        name: format!("All {}", m.display_name),
        street: None,
        zip: None,
        city: None,
        lat: 0.0,
        lng: 0.0,
        distance_km: None,
        opening_hours: None,
        is_megastore: false,
        is_pickup_possible: false,
    }
}
