use dioxus::prelude::*;

use crate::model::{
    DashboardStats, DealAvailability, DealAvailabilityRequest, DealFilter, DealsPage, FetchRunView,
    MarketSummary, NearbyStoresRequest, NearbyStoresResponse, SyncTriggerResult,
};

#[server]
pub async fn get_deals(filter: DealFilter) -> Result<DealsPage, ServerFnError> {
    let st = crate::server::state()?;
    let db = st.db.clone();
    tokio::task::spawn_blocking(move || db.query_deals(&filter))
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))?
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[server]
pub async fn get_markets() -> Result<Vec<MarketSummary>, ServerFnError> {
    let st = crate::server::state()?;
    let db = st.db.clone();
    tokio::task::spawn_blocking(move || db.list_markets())
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))?
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[server]
pub async fn get_stats() -> Result<DashboardStats, ServerFnError> {
    let st = crate::server::state()?;
    let db = st.db.clone();
    let running = st.sync.is_running();
    let interval = st.config.sync_interval_hours;
    tokio::task::spawn_blocking(move || db.dashboard_stats(running, interval))
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))?
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[server]
pub async fn get_fetch_runs(limit: i64) -> Result<Vec<FetchRunView>, ServerFnError> {
    let st = crate::server::state()?;
    let db = st.db.clone();
    tokio::task::spawn_blocking(move || db.list_fetch_runs(limit))
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))?
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[server]
pub async fn trigger_sync(market_id: Option<String>) -> Result<SyncTriggerResult, ServerFnError> {
    let st = crate::server::state()?;
    let started = st.sync.trigger_background_sync(market_id.clone());
    let message = if started {
        match market_id {
            Some(m) => format!("Sync started for {m}"),
            None => "Sync started for all markets".to_string(),
        }
    } else {
        "A sync is already running".to_string()
    };
    Ok(SyncTriggerResult { started, message })
}

#[server]
pub async fn find_nearby_stores(
    req: NearbyStoresRequest,
) -> Result<NearbyStoresResponse, ServerFnError> {
    let st = crate::server::state()?;
    st.stores
        .find_nearby(req)
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
}

#[server]
pub async fn get_deal_availability(
    req: DealAvailabilityRequest,
) -> Result<DealAvailability, ServerFnError> {
    let st = crate::server::state()?;
    st.stores
        .check_deal_availability(req)
        .await
        .map_err(|e| ServerFnError::new(e.to_string()))
}
