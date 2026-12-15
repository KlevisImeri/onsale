pub mod aldi;
pub mod coop;
pub mod denner;
pub mod http;
pub mod lidl;
pub mod migros;
pub mod ottos;
pub mod parse;
pub mod volgshop;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Result;

use crate::server::config::Config;

#[derive(Debug, Clone)]
pub struct MarketDescriptor {
    pub id: String,
    pub chain: String,
    pub country: String,
    pub currency: String,
    pub display_name: String,
    pub region_code: Option<String>,
    pub website_url: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ScrapedOffer {
    pub external_id: String,
    pub secondary_id: Option<String>,
    pub gtin: Option<String>,
    pub name: String,
    pub name_fr: Option<String>,
    pub name_it: Option<String>,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub brand: Option<String>,
    pub category_root: Option<String>,
    pub category_path: Option<String>,
    pub category_code: Option<String>,
    pub size_raw: Option<String>,
    pub size_value: Option<f64>,
    pub size_unit: Option<String>,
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
    pub age_restriction: Option<i64>,
    pub is_variable_weight: bool,
    pub is_online_only: bool,
    pub is_in_store: bool,
    pub is_purchasable: bool,
    pub stock_status: Option<String>,
    pub average_rating: Option<f64>,
    pub rating_count: Option<i64>,
    pub energy_class: Option<String>,
    pub bottle_deposit: Option<f64>,
    pub allergens: Option<String>,
    pub energy_kcal: Option<f64>,
    pub energy_kj: Option<f64>,
    pub fat_g: Option<f64>,
    pub saturated_fat_g: Option<f64>,
    pub carbs_g: Option<f64>,
    pub sugar_g: Option<f64>,
    pub fiber_g: Option<f64>,
    pub protein_g: Option<f64>,
    pub salt_g: Option<f64>,
    // Offer-level fields
    pub campaign_id: Option<String>,
    pub campaign_title: Option<String>,
    pub price: f64,
    pub regular_price: Option<f64>,
    pub currency: String,
    pub discount_pct: Option<f64>,
    pub unit_price: Option<f64>,
    pub unit_price_base: Option<String>,
    pub unit_price_raw: Option<String>,
    pub promo_type: Option<String>,
    pub promo_badge: Option<String>,
    pub promo_description: Option<String>,
    pub min_quantity: Option<i64>,
    pub max_quantity: Option<i64>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub valid_text: Option<String>,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait MarketAdapter: Send + Sync {
    fn descriptor(&self) -> MarketDescriptor;
    fn fetch_offers<'a>(
        &'a self,
        client: &'a http::HttpClient,
        max_items: usize,
    ) -> BoxFuture<'a, Result<Vec<ScrapedOffer>>>;
}

pub fn build_registry(config: &Config) -> Vec<Arc<dyn MarketAdapter>> {
    let mut all: Vec<Arc<dyn MarketAdapter>> = vec![
        Arc::new(migros::MigrosChAdapter::new(config.migros_region_id.clone())),
        Arc::new(coop::CoopChAdapter::new(config.coop_user_agent.clone())),
        Arc::new(denner::DennerChAdapter::new(config.denner_jwt.clone())),
        Arc::new(aldi::AldiChAdapter::new(config.aldi_service_point.clone())),
        Arc::new(lidl::LidlAdapter::new("CH", "CHF", "DE", "Lidl (CH)", "https://www.lidl.ch")),
        Arc::new(ottos::OttosChAdapter::new()),
        Arc::new(volgshop::VolgshopChAdapter::new()),
        Arc::new(lidl::LidlAdapter::new("DE", "EUR", "DE", "Lidl (DE)", "https://www.lidl.de")),
        Arc::new(lidl::LidlAdapter::new("AT", "EUR", "DE", "Lidl (AT)", "https://www.lidl.at")),
        Arc::new(lidl::LidlAdapter::new("IT", "EUR", "IT", "Lidl (IT)", "https://www.lidl.it")),
        Arc::new(lidl::LidlAdapter::new("FR", "EUR", "FR", "Lidl (FR)", "https://www.lidl.fr")),
    ];

    if let Some(enabled) = &config.enabled_markets {
        all.retain(|a| {
            let d = a.descriptor();
            enabled.iter().any(|e| {
                e == &d.id.to_lowercase()
                    || e == &d.chain.to_lowercase()
                    || e == &d.country.to_lowercase()
            })
        });
    }

    all
}
