pub mod adapters;
pub mod config;
pub mod db;
pub mod scheduler;
pub mod stores;

use std::sync::OnceLock;

use anyhow::Result;
use dioxus::server::axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use dioxus::server::{DioxusRouterExt, ServeConfig};
use serde::Deserialize;

use crate::model::{
    DealAvailabilityRequest, DealFilter, NearbyStoresRequest, SyncTriggerResult,
};
use crate::server::config::Config;
use crate::server::db::Database;
use crate::server::scheduler::SyncEngine;
use crate::server::stores::StoreService;

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub db: Database,
    pub sync: SyncEngine,
    pub stores: StoreService,
}

static GLOBAL_STATE: OnceLock<AppState> = OnceLock::new();

pub fn init_global_state(config: Config) -> Result<AppState> {
    let db = Database::open(&config.db_path)?;
    let sync = SyncEngine::new(db.clone(), &config)?;
    let stores = StoreService::new(db.clone(), config.clone())?;
    let state = AppState {
        config,
        db,
        sync,
        stores,
    };
    let _ = GLOBAL_STATE.set(state.clone());
    Ok(state)
}

pub fn state() -> Result<&'static AppState, dioxus::prelude::ServerFnError> {
    GLOBAL_STATE
        .get()
        .ok_or_else(|| dioxus::prelude::ServerFnError::new("server state not initialized"))
}

#[derive(Debug, Deserialize)]
struct SyncQuery {
    market: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RunsQuery {
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct NearbyStoresQuery {
    query: Option<String>,
    q: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
    radius_km: Option<f64>,
    country: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AvailabilityQuery {
    saved: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
    radius_km: Option<f64>,
}

async fn api_health(State(st): State<AppState>) -> impl IntoResponse {
    let active = st.db.active_offer_count().unwrap_or(0);
    Json(serde_json::json!({
        "status": "ok",
        "active_offers": active,
        "sync_in_progress": st.sync.is_running(),
        "db_size_bytes": st.db.db_size_bytes(),
    }))
}

async fn api_deals(
    State(st): State<AppState>,
    Query(filter): Query<DealFilter>,
) -> impl IntoResponse {
    match st.db.query_deals(&filter) {
        Ok(page) => (StatusCode::OK, Json(serde_json::to_value(page).unwrap())),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_markets(State(st): State<AppState>) -> impl IntoResponse {
    match st.db.list_markets() {
        Ok(list) => (StatusCode::OK, Json(serde_json::to_value(list).unwrap())),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_stats(State(st): State<AppState>) -> impl IntoResponse {
    match st
        .db
        .dashboard_stats(st.sync.is_running(), st.config.sync_interval_hours)
    {
        Ok(stats) => (StatusCode::OK, Json(serde_json::to_value(stats).unwrap())),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_runs(
    State(st): State<AppState>,
    Query(q): Query<RunsQuery>,
) -> impl IntoResponse {
    match st.db.list_fetch_runs(q.limit.unwrap_or(50)) {
        Ok(runs) => (StatusCode::OK, Json(serde_json::to_value(runs).unwrap())),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_sync(
    State(st): State<AppState>,
    Query(q): Query<SyncQuery>,
) -> impl IntoResponse {
    let started = st.sync.trigger_background_sync(q.market.clone());
    let msg = if started {
        match q.market {
            Some(m) => format!("Started sync for {m}"),
            None => "Started sync for all enabled markets".to_string(),
        }
    } else {
        "A sync is already in progress".to_string()
    };
    Json(SyncTriggerResult {
        started,
        message: msg,
    })
}

async fn api_stores_nearby(
    State(st): State<AppState>,
    Query(q): Query<NearbyStoresQuery>,
) -> impl IntoResponse {
    let req = NearbyStoresRequest {
        query: q.query.or(q.q),
        lat: q.lat,
        lng: q.lng,
        radius_km: q.radius_km,
        country: q.country,
    };
    match st.stores.find_nearby(req).await {
        Ok(res) => (StatusCode::OK, Json(serde_json::to_value(res).unwrap())),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        ),
    }
}

async fn api_deal_availability(
    State(st): State<AppState>,
    Path(offer_id): Path<i64>,
    Query(q): Query<AvailabilityQuery>,
) -> impl IntoResponse {
    let saved_store_ids = q
        .saved
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let req = DealAvailabilityRequest {
        offer_id,
        saved_store_ids,
        lat: q.lat,
        lng: q.lng,
        radius_km: q.radius_km,
    };
    match st.stores.check_deal_availability(req).await {
        Ok(res) => (StatusCode::OK, Json(serde_json::to_value(res).unwrap())),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": e.to_string() })),
        ),
    }
}

pub fn build_api_router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(api_health))
        .route("/api/deals", get(api_deals))
        .route("/api/deals/{offer_id}/availability", get(api_deal_availability))
        .route("/api/markets", get(api_markets))
        .route("/api/stores/nearby", get(api_stores_nearby))
        .route("/api/stats", get(api_stats))
        .route("/api/runs", get(api_runs))
        .route("/api/sync", post(api_sync))
        .with_state(state)
}

pub async fn run_web_server(state: AppState) -> Result<()> {
    state.sync.spawn_periodic_scheduler(
        state.config.sync_interval_hours,
        state.config.sync_on_start,
    );

    let app = Router::new()
        .serve_dioxus_application(ServeConfig::new(), crate::ui::App)
        .merge(build_api_router(state.clone()));

    let addr = &state.config.bind_addr;
    tracing::info!(
        "OnSale server listening on http://{addr} (db={})",
        state.config.db_path.display()
    );
    let listener = tokio::net::TcpListener::bind(addr).await?;
    dioxus::server::axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("Received shutdown signal, exiting cleanly");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DashboardStats, DealsPage, FetchRunView, MarketSummary};
    use crate::server::adapters::{ScrapedOffer, build_registry};

    fn test_config(enabled_markets: Option<Vec<String>>) -> Config {
        Config {
            db_path: std::path::PathBuf::from(":memory:"),
            bind_addr: "127.0.0.1:0".to_string(),
            sync_interval_hours: 12,
            sync_on_start: false,
            max_items_per_market: 100,
            enabled_markets,
            migros_region_id: "2".to_string(),
            aldi_service_point: "E172".to_string(),
            coop_user_agent: None,
            denner_jwt: None,
        }
    }

    #[test]
    fn registry_registers_11_multi_country_markets_and_filters_cleanly() {
        let all = build_registry(&test_config(None));
        assert_eq!(all.len(), 11);

        let ch_only = build_registry(&test_config(Some(vec!["ch".into()])));
        assert_eq!(ch_only.len(), 7);
        assert!(ch_only.iter().all(|a| a.descriptor().country == "CH"));

        let lidl_only = build_registry(&test_config(Some(vec!["lidl".into()])));
        assert_eq!(lidl_only.len(), 5);
        assert!(lidl_only.iter().all(|a| a.descriptor().chain == "lidl"));

        let single = build_registry(&test_config(Some(vec!["ch:migros".into()])));
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].descriptor().id, "ch:migros");
    }

    #[tokio::test]
    async fn rest_api_endpoints_serve_seeded_data() {
        let cfg = test_config(None);
        let db = Database::open_in_memory().unwrap();
        let sync = SyncEngine::new(db.clone(), &cfg).unwrap();

        let run_id = db.start_fetch_run("ch:migros").unwrap();
        let summary = db
            .persist_market_offers(
                "ch:migros",
                run_id,
                &[ScrapedOffer {
                    external_id: "api-1".into(),
                    name: "Bio Lachsfilet".into(),
                    is_organic: true,
                    is_in_store: true,
                    is_purchasable: true,
                    price: 8.50,
                    regular_price: Some(12.50),
                    currency: "CHF".into(),
                    ..Default::default()
                }],
            )
            .unwrap();
        db.finish_fetch_run(run_id, "ok", &summary, 50, None)
            .unwrap();

        let stores = StoreService::new(db.clone(), cfg.clone()).unwrap();
        let state = AppState {
            config: cfg,
            db,
            sync,
            stores,
        };
        let app = build_api_router(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            let _ = dioxus::server::axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();

        // /api/health
        let health: serde_json::Value = client
            .get(format!("http://{addr}/api/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["status"], "ok");
        assert_eq!(health["active_offers"], 1);

        // /api/deals
        let deals: DealsPage = client
            .get(format!(
                "http://{addr}/api/deals?country=CH&query=lachs&min_discount_pct=20"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(deals.total, 1);
        assert_eq!(deals.items[0].name, "Bio Lachsfilet");

        // /api/deals?market_ids=...&channel=online
        let filtered: DealsPage = client
            .get(format!(
                "http://{addr}/api/deals?market_ids=ch:migros,ch:coop&channel=online"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(filtered.total, 1);

        // /api/deals/{offer_id}/availability (no saved stores -> returns delivery info cleanly)
        let offer_id = deals.items[0].offer_id;
        let avail: crate::model::DealAvailability = client
            .get(format!("http://{addr}/api/deals/{offer_id}/availability"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(avail.offer_id, offer_id);
        assert!(avail.delivery.has_online_delivery);
        assert!(avail.delivery.supports_live_stock);

        // /api/markets
        let markets: Vec<MarketSummary> = client
            .get(format!("http://{addr}/api/markets"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(markets.len(), 11);

        // /api/stats
        let stats: DashboardStats = client
            .get(format!("http://{addr}/api/stats"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(stats.active_offers, 1);
        assert_eq!(stats.total_fetch_runs, 1);

        // /api/runs
        let runs: Vec<FetchRunView> = client
            .get(format!("http://{addr}/api/runs?limit=10"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].market_id, "ch:migros");

        server_task.abort();
    }
}
