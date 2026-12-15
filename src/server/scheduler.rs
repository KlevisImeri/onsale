use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::server::adapters::http::HttpClient;
use crate::server::adapters::{MarketAdapter, MarketDescriptor};
use crate::server::config::Config;
use crate::server::db::{Database, PersistSummary};

#[derive(Clone)]
pub struct SyncEngine {
    db: Database,
    http: HttpClient,
    adapters: Vec<Arc<dyn MarketAdapter>>,
    max_items_per_market: usize,
    running: Arc<AtomicBool>,
}

impl SyncEngine {
    pub fn new(db: Database, config: &Config) -> Result<Self> {
        let http = HttpClient::new()?;
        let adapters = crate::server::adapters::build_registry(config);
        let descriptors: Vec<MarketDescriptor> = adapters.iter().map(|a| a.descriptor()).collect();
        db.upsert_markets(&descriptors)?;
        Ok(Self {
            db,
            http,
            adapters,
            max_items_per_market: config.max_items_per_market,
            running: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Spawn a background sync if none is currently running. Returns true if started.
    pub fn trigger_background_sync(&self, market_filter: Option<String>) -> bool {
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }
        let engine = self.clone();
        tokio::spawn(async move {
            engine.run_sync_locked(market_filter.as_deref()).await;
            engine.running.store(false, Ordering::SeqCst);
        });
        true
    }

    /// Run a foreground sync (used by CLI `actions fetch`).
    pub async fn run_sync_blocking(&self, market_filter: Option<&str>) -> Result<()> {
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            anyhow::bail!("a sync is already in progress");
        }
        self.run_sync_locked(market_filter).await;
        self.running.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn run_sync_locked(&self, market_filter: Option<&str>) {
        let selected: Vec<Arc<dyn MarketAdapter>> = self
            .adapters
            .iter()
            .filter(|a| {
                let Some(f) = market_filter.map(str::trim).filter(|s| !s.is_empty()) else {
                    return true;
                };
                let d = a.descriptor();
                d.id.eq_ignore_ascii_case(f)
                    || d.chain.eq_ignore_ascii_case(f)
                    || d.country.eq_ignore_ascii_case(f)
            })
            .cloned()
            .collect();

        tracing::info!("Starting sync across {} market(s)", selected.len());

        // Fan out with bounded concurrency (4 markets at a time)
        use futures::stream::{self, StreamExt};
        let http = self.http.clone();
        let db = self.db.clone();
        let max_items = self.max_items_per_market;

        stream::iter(selected)
            .for_each_concurrent(4, |adapter| {
                let http = http.clone();
                let db = db.clone();
                async move {
                    let desc = adapter.descriptor();
                    let started = Instant::now();
                    let run_id = match db.start_fetch_run(&desc.id) {
                        Ok(id) => id,
                        Err(e) => {
                            tracing::error!("[{}] failed to create fetch_run: {e}", desc.id);
                            return;
                        }
                    };
                    match adapter.fetch_offers(&http, max_items).await {
                        Ok(offers) => {
                            let elapsed = started.elapsed().as_millis() as i64;
                            let db_clone = db.clone();
                            let mid = desc.id.clone();
                            let persist_res = tokio::task::spawn_blocking(move || {
                                db_clone.persist_market_offers(&mid, run_id, &offers)
                            })
                            .await;
                            match persist_res {
                                Ok(Ok(summary)) => {
                                    let _ = db.finish_fetch_run(run_id, "ok", &summary, elapsed, None);
                                    tracing::info!(
                                        "[{}] synced {} offers ({} new, {} updated) in {}ms",
                                        desc.id,
                                        summary.items_fetched,
                                        summary.offers_new,
                                        summary.offers_updated,
                                        elapsed
                                    );
                                }
                                Ok(Err(e)) => {
                                    let msg = e.to_string();
                                    let _ = db.finish_fetch_run(
                                        run_id,
                                        "error",
                                        &PersistSummary::default(),
                                        elapsed,
                                        Some(&msg),
                                    );
                                    tracing::error!("[{}] persist failed: {msg}", desc.id);
                                }
                                Err(e) => {
                                    let msg = format!("join error: {e}");
                                    let _ = db.finish_fetch_run(
                                        run_id,
                                        "error",
                                        &PersistSummary::default(),
                                        elapsed,
                                        Some(&msg),
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            let elapsed = started.elapsed().as_millis() as i64;
                            let msg = format!("{e:#}");
                            let _ = db.finish_fetch_run(
                                run_id,
                                "error",
                                &PersistSummary::default(),
                                elapsed,
                                Some(&msg),
                            );
                            tracing::warn!("[{}] fetch failed in {}ms: {msg}", desc.id, elapsed);
                        }
                    }
                }
            })
            .await;

        tracing::info!("Sync pass complete");
    }

    pub fn spawn_periodic_scheduler(&self, interval_hours: u64, sync_on_start: bool) {
        let engine = self.clone();
        let db = self.db.clone();
        tokio::spawn(async move {
            let active = db.active_offer_count().unwrap_or(0);
            if sync_on_start || active == 0 {
                tracing::info!(
                    "Triggering startup sync (active_offers={}, sync_on_start={})",
                    active,
                    sync_on_start
                );
                engine.trigger_background_sync(None);
            }

            let hours = interval_hours.max(1);
            let mut ticker = tokio::time::interval(Duration::from_secs(hours * 3600));
            // Consume immediate first tick so we wait `hours` after startup
            ticker.tick().await;
            loop {
                ticker.tick().await;
                tracing::info!("Periodic scheduler tick (every {hours}h) — starting sync");
                engine.trigger_background_sync(None);
            }
        });
    }
}
