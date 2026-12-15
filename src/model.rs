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
