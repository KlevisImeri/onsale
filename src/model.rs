use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketSummary {
    pub id: String,
    pub chain: String,
    pub country: String,
    pub currency: String,
    pub display_name: String,
    pub region_code: Option<String>,
    pub website_url: Option<String>,
    pub enabled: bool,
    pub active_offers: i64,
    pub total_offers: i64,
    pub total_products: i64,
    pub avg_discount_pct: Option<f64>,
    pub last_status: Option<String>,
    pub last_fetched_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DealView {
    pub offer_id: i64,
    pub product_id: i64,
    pub market_id: String,
    pub chain: String,
    pub country: String,
    pub market_name: String,
    pub external_id: String,
    pub secondary_id: Option<String>,
    pub gtin: Option<String>,
    pub name: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub brand: Option<String>,
    pub category_root: Option<String>,
    pub category_path: Option<String>,
    pub size_raw: Option<String>,
    pub base_quantity_g_or_ml: Option<f64>,
    pub multipack_count: Option<i64>,
    pub origin: Option<String>,
    pub image_url: Option<String>,
    pub product_url: Option<String>,
    pub labels: Option<String>,
    pub tags: Option<String>,
    pub is_organic: bool,
    pub is_vegan: bool,
    pub is_vegetarian: bool,
    pub is_gluten_free: bool,
    pub is_lactose_free: bool,
    pub is_regional: bool,
    pub is_alcohol: bool,
    pub is_online_only: bool,
    pub is_in_store: bool,
    pub average_rating: Option<f64>,
    pub energy_kcal: Option<f64>,
    pub protein_g: Option<f64>,
    pub price: f64,
    pub regular_price: Option<f64>,
    pub currency: String,
    pub discount_amount: Option<f64>,
    pub discount_pct: Option<f64>,
    pub unit_price: Option<f64>,
    pub unit_price_base: Option<String>,
    pub unit_price_raw: Option<String>,
    pub promo_type: Option<String>,
    pub promo_badge: Option<String>,
    pub promo_description: Option<String>,
    pub campaign_title: Option<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub valid_text: Option<String>,
    pub is_active: bool,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub times_seen: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DealFilter {
    pub query: Option<String>,
    pub country: Option<String>,
    pub market_id: Option<String>,
    /// Optional comma-separated list of market IDs (e.g. "ch:migros,ch:coop"), used by My Stores filter.
    pub market_ids: Option<String>,
    /// Optional purchase channel filter: "all" | "in_store" | "online" | "online_only".
    pub channel: Option<String>,
    pub category: Option<String>,
    pub tag: Option<String>,
    pub min_discount_pct: Option<f64>,
    pub max_price: Option<f64>,
    pub only_discounted: Option<bool>,
    pub hide_alcohol: Option<bool>,
    pub include_expired: Option<bool>,
    pub sort: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DealsPage {
    pub items: Vec<DealView>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FetchRunView {
    pub id: i64,
    pub market_id: String,
    pub chain: String,
    pub country: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub status: String,
    pub items_fetched: i64,
    pub offers_new: i64,
    pub offers_updated: i64,
    pub duration_ms: Option<i64>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SizeChangeView {
    pub id: i64,
    pub market_id: String,
    pub product_name: String,
    pub brand: Option<String>,
    pub old_size_raw: Option<String>,
    pub new_size_raw: Option<String>,
    pub old_base_qty: Option<f64>,
    pub new_base_qty: Option<f64>,
    pub detected_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CategoryStat {
    pub category: String,
    pub active_offers: i64,
    pub avg_discount_pct: Option<f64>,
    pub min_price: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DashboardStats {
    pub active_offers: i64,
    pub active_discounted_offers: i64,
    pub total_historical_offers: i64,
    pub total_products: i64,
    pub total_fetch_runs: i64,
    pub active_markets: i64,
    pub countries: Vec<String>,
    pub db_size_bytes: u64,
    pub sync_in_progress: bool,
    pub last_sync_at: Option<String>,
    pub next_sync_interval_hours: u64,
    pub top_categories: Vec<CategoryStat>,
    pub size_changes: Vec<SizeChangeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncTriggerResult {
    pub started: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DeliveryInfo {
    pub has_in_store: bool,
    pub has_online_delivery: bool,
    pub online_only_chain: bool,
    pub supports_live_stock: bool,
    pub min_order: Option<String>,
    pub shipping_cost: Option<String>,
    pub pickup_cost: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoreView {
    /// Stable composite key: "{market_id}::{external_id}".
    pub id: String,
    pub market_id: String,
    pub chain: String,
    pub country: String,
    pub market_name: String,
    pub external_id: String,
    pub name: String,
    pub street: Option<String>,
    pub zip: Option<String>,
    pub city: Option<String>,
    pub lat: f64,
    pub lng: f64,
    pub distance_km: Option<f64>,
    pub opening_hours: Option<String>,
    pub is_megastore: bool,
    pub is_pickup_possible: bool,
}

impl StoreView {
    pub fn composite_id(market_id: &str, external_id: &str) -> String {
        format!("{market_id}::{external_id}")
    }

    pub fn address_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(st) = self.street.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(st.to_string());
        }
        let city_part = match (
            self.zip.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            self.city.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        ) {
            (Some(z), Some(c)) => Some(format!("{z} {c}")),
            (Some(z), None) => Some(z.to_string()),
            (None, Some(c)) => Some(c.to_string()),
            (None, None) => None,
        };
        if let Some(cp) = city_part {
            parts.push(cp);
        }
        parts.join(", ")
    }

    pub fn google_maps_url(&self) -> String {
        if self.lat.abs() > 0.001 || self.lng.abs() > 0.001 {
            format!(
                "https://www.google.com/maps/search/?api=1&query={:.6},{:.6}",
                self.lat, self.lng
            )
        } else {
            let query = format!("{} {}", self.name, self.address_line());
            let encoded = percent_encode_query(&query);
            format!("https://www.google.com/maps/search/?api=1&query={encoded}")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GeoLocation {
    pub lat: f64,
    pub lng: f64,
    pub label: String,
    pub zip: Option<String>,
    pub city: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NearbyStoresRequest {
    pub query: Option<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub radius_km: Option<f64>,
    pub country: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NearbyStoresResponse {
    pub center: GeoLocation,
    pub radius_km: f64,
    pub stores: Vec<StoreView>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoreStockItem {
    pub store: StoreView,
    pub is_saved: bool,
    /// "in_stock" | "low_stock" | "out_of_stock" | "unknown"
    pub stock_status: String,
    pub quantity: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DealAvailabilityRequest {
    pub offer_id: i64,
    pub saved_store_ids: Vec<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub radius_km: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DealAvailability {
    pub offer_id: i64,
    pub market_id: String,
    pub delivery: DeliveryInfo,
    pub live_stock_checked: bool,
    pub live_stock_note: Option<String>,
    pub branches: Vec<StoreStockItem>,
}

pub fn delivery_info_for_market(chain: &str, country: &str) -> DeliveryInfo {
    match (chain.to_ascii_lowercase().as_str(), country.to_ascii_uppercase().as_str()) {
        ("migros", "CH") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: true,
            online_only_chain: false,
            supports_live_stock: true,
            min_order: Some("CHF 99".to_string()),
            shipping_cost: Some("CHF 7.90–12.90 (free ≥ CHF 200)".to_string()),
            pickup_cost: Some("PickMup from CHF 4.90".to_string()),
            note: "Buy in Migros branches or order via Migros Online (live shelf stock available).".to_string(),
        },
        ("coop", "CH") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: true,
            online_only_chain: false,
            supports_live_stock: true,
            min_order: Some("CHF 99.90".to_string()),
            shipping_cost: Some("CHF 9.90–17.90 (depends on slot & total)".to_string()),
            pickup_cost: Some("Click & Collect from CHF 4.90".to_string()),
            note: "Buy in Coop branches or order on coop.ch (live branch availability supported).".to_string(),
        },
        ("aldi", "CH") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: true,
            online_only_chain: false,
            supports_live_stock: false,
            min_order: Some("CHF 39 (ALDI NOW)".to_string()),
            shipping_cost: Some("CHF 6.90 in select cities (Zürich, etc.)".to_string()),
            pickup_cost: None,
            note: "Valid in all ALDI SUISSE branches; online delivery available in select cities via ALDI NOW.".to_string(),
        },
        ("denner", "CH") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: false,
            online_only_chain: false,
            supports_live_stock: false,
            min_order: None,
            shipping_cost: None,
            pickup_cost: None,
            note: "In-store only — Denner does not offer online grocery delivery (wine shop separate).".to_string(),
        },
        ("lidl", "CH") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: false,
            online_only_chain: false,
            supports_live_stock: false,
            min_order: None,
            shipping_cost: None,
            pickup_cost: None,
            note: "In-store only in Switzerland — weekly Aktionen valid across Lidl CH branches.".to_string(),
        },
        ("ottos", "CH") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: true,
            online_only_chain: false,
            supports_live_stock: true,
            min_order: Some("No minimum".to_string()),
            shipping_cost: Some("Parcel delivery from CHF 9.95".to_string()),
            pickup_cost: Some("Free branch pickup on select items".to_string()),
            note: "Buy in OTTO'S branches or order online (live per-branch stock supported).".to_string(),
        },
        ("volgshop", "CH") => DeliveryInfo {
            has_in_store: false,
            has_online_delivery: true,
            online_only_chain: true,
            supports_live_stock: false,
            min_order: Some("No minimum".to_string()),
            shipping_cost: Some("Flat parcel shipping (free ≥ CHF 150)".to_string()),
            pickup_cost: None,
            note: "Online delivery only (separate from physical village Volg stores).".to_string(),
        },
        ("lidl", "DE") | ("lidl", "FR") => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: true,
            online_only_chain: false,
            supports_live_stock: false,
            min_order: Some("No minimum".to_string()),
            shipping_cost: Some("Standard parcel shipping ~EUR 4.95–5.95".to_string()),
            pickup_cost: None,
            note: "In-store weekly offers plus Lidl online shop items (check Online only badge).".to_string(),
        },
        ("lidl", _) => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: false,
            online_only_chain: false,
            supports_live_stock: false,
            min_order: None,
            shipping_cost: None,
            pickup_cost: None,
            note: "In-store weekly offers valid at physical Lidl branches.".to_string(),
        },
        _ => DeliveryInfo {
            has_in_store: true,
            has_online_delivery: false,
            online_only_chain: false,
            supports_live_stock: false,
            min_order: None,
            shipping_cost: None,
            pickup_cost: None,
            note: "Check retailer website for branch and delivery availability.".to_string(),
        },
    }
}

pub fn deal_can_buy_online(deal: &DealView) -> bool {
    if deal.is_online_only {
        return true;
    }
    let info = delivery_info_for_market(&deal.chain, &deal.country);
    info.has_online_delivery
}

#[allow(dead_code)]
pub fn haversine_km(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let r = 6371.0_f64;
    let d_lat = (lat2 - lat1).to_radians();
    let d_lng = (lng2 - lng1).to_radians();
    let a = (d_lat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (d_lng / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().atan2((1.0 - a).max(0.0).sqrt());
    r * c
}

pub fn format_distance_km(km: f64) -> String {
    if km < 1.0 {
        format!("{} m", (km * 1000.0).round() as i64)
    } else {
        format!("{km:.1} km")
    }
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_info_accurately_reflects_swiss_and_eu_chains() {
        let migros = delivery_info_for_market("migros", "CH");
        assert!(migros.has_in_store && migros.has_online_delivery && migros.supports_live_stock);
        assert!(migros.shipping_cost.is_some());

        let denner = delivery_info_for_market("denner", "CH");
        assert!(denner.has_in_store && !denner.has_online_delivery && !denner.supports_live_stock);

        let volg = delivery_info_for_market("volgshop", "CH");
        assert!(!volg.has_in_store && volg.has_online_delivery && volg.online_only_chain);

        let lidl_ch = delivery_info_for_market("lidl", "CH");
        assert!(lidl_ch.has_in_store && !lidl_ch.has_online_delivery);

        let lidl_de = delivery_info_for_market("lidl", "DE");
        assert!(lidl_de.has_in_store && lidl_de.has_online_delivery);
    }

    #[test]
    fn store_view_formats_address_distance_and_google_maps_url() {
        let st = StoreView {
            id: StoreView::composite_id("ch:migros", "0150202"),
            market_id: "ch:migros".to_string(),
            chain: "migros".to_string(),
            country: "CH".to_string(),
            market_name: "Migros (CH)".to_string(),
            external_id: "0150202".to_string(),
            name: "Migros Zürich - City".to_string(),
            street: Some("Löwenstrasse 31-35".to_string()),
            zip: Some("8001".to_string()),
            city: Some("Zürich".to_string()),
            lat: 47.375286,
            lng: 8.536137,
            distance_km: Some(0.45),
            opening_hours: Some("09:00–20:00".to_string()),
            is_megastore: false,
            is_pickup_possible: false,
        };
        assert_eq!(st.id, "ch:migros::0150202");
        assert_eq!(st.address_line(), "Löwenstrasse 31-35, 8001 Zürich");
        assert_eq!(
            st.google_maps_url(),
            "https://www.google.com/maps/search/?api=1&query=47.375286,8.536137"
        );
        assert_eq!(format_distance_km(0.45), "450 m");
        assert_eq!(format_distance_km(2.34), "2.3 km");

        // Zurich HB to Oerlikon is ~3.8 km.
        let dist = haversine_km(47.3769, 8.5417, 47.4114, 8.5441);
        assert!(dist > 3.5 && dist < 4.2, "unexpected distance: {dist}");
    }
}
