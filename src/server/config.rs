use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub db_path: PathBuf,
    pub bind_addr: String,
    pub sync_interval_hours: u64,
    pub sync_on_start: bool,
    pub max_items_per_market: usize,
    pub enabled_markets: Option<Vec<String>>,
    pub migros_region_id: String,
    pub aldi_service_point: String,
    pub coop_user_agent: Option<String>,
    pub denner_jwt: Option<String>,
}

impl Config {
    pub fn from_env() -> Self {
        let db_path = std::env::var("DATABASE_PATH")
            .or_else(|_| std::env::var("ONSALE_DB_PATH"))
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("data/onsale.db"));

        let host = std::env::var("IP")
            .or_else(|_| std::env::var("HOST"))
            .unwrap_or_else(|_| "0.0.0.0".to_string());
        let port = std::env::var("PORT").unwrap_or_else(|_| "8080".to_string());
        let bind_addr = format!("{host}:{port}");

        let sync_interval_hours = std::env::var("ONSALE_SYNC_INTERVAL_HOURS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(12);

        let sync_on_start = std::env::var("ONSALE_SYNC_ON_START")
            .map(|v| !matches!(v.to_lowercase().as_str(), "0" | "false" | "no"))
            .unwrap_or(true);

        let max_items_per_market = std::env::var("ONSALE_MAX_ITEMS_PER_MARKET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1000);

        let enabled_markets = std::env::var("ONSALE_MARKETS").ok().map(|s| {
            s.split(',')
                .map(|x| x.trim().to_lowercase())
                .filter(|x| !x.is_empty())
                .collect()
        });

        let migros_region_id =
            std::env::var("ONSALE_MIGROS_REGION_ID").unwrap_or_else(|_| "2".to_string());

        let aldi_service_point =
            std::env::var("ONSALE_ALDI_SERVICE_POINT").unwrap_or_else(|_| "E172".to_string());

        let coop_user_agent = std::env::var("ONSALE_COOP_USER_AGENT").ok();
        let denner_jwt = std::env::var("DENNER_JWT").ok();

        Self {
            db_path,
            bind_addr,
            sync_interval_hours,
            sync_on_start,
            max_items_per_market,
            enabled_markets,
            migros_region_id,
            aldi_service_point,
            coop_user_agent,
            denner_jwt,
        }
    }
}
