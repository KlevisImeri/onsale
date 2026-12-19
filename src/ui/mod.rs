pub mod analytics;
pub mod deals;
pub mod markets;
pub mod store_prefs;
pub mod stores;

use dioxus::prelude::*;

use crate::api::{get_stats, trigger_sync};

#[derive(Routable, Clone, PartialEq)]
pub enum Route {
    #[layout(Shell)]
    #[route("/")]
    DealsPage {},
    #[route("/stores")]
    StoresPage {},
    #[route("/markets")]
    MarketsPage {},
    #[route("/analytics")]
    AnalyticsPage {},
}

#[component]
pub fn App() -> Element {
    rsx! {
        document::Title { "OnSale — Grocery Discounts & Price Archive" }
        document::Link { rel: "icon", r#type: "image/svg+xml", href: asset!("/assets/logo.svg") }
        document::Stylesheet { href: "https://unpkg.com/leaflet@1.9.4/dist/leaflet.css" }
        document::Stylesheet { href: asset!("/assets/style.css") }
        document::Script { src: "https://unpkg.com/leaflet@1.9.4/dist/leaflet.js" }
        document::Script { src: asset!("/assets/map.js") }
        Router::<Route> {}
    }
}

#[component]
fn Shell() -> Element {
    let route = use_route::<Route>();
    let prefs = store_prefs::StorePrefs::provide();
    let mut stats_res = use_server_future(get_stats)?;
    let mut sync_banner = use_signal(|| Option::<String>::None);
    let mut triggering = use_signal(|| false);

    let saved_count = prefs.saved_stores.read().len();

    let sync_running = stats_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map(|s| s.sync_in_progress)
        .unwrap_or(false);

    let on_sync = move |_| async move {
        triggering.set(true);
        match trigger_sync(None).await {
            Ok(res) => sync_banner.set(Some(res.message)),
            Err(e) => sync_banner.set(Some(format!("Sync failed: {e}"))),
        }
        triggering.set(false);
        stats_res.restart();
    };

    rsx! {
        div { class: "shell",
            header { class: "topbar",
                div { class: "topbar-inner",
                    Link { to: Route::DealsPage {}, class: "brand",
                        img {
                            class: "brand-logo",
                            src: asset!("/assets/logo.svg"),
                            alt: "OnSale logo",
                            width: "38",
                            height: "38",
                        }
                        div {
                            div { class: "brand-title", "OnSale" }
                            div { class: "brand-sub", "All your supermarket discounts in one place" }
                        }
                    }

                    nav { class: "nav",
                        Link {
                            to: Route::DealsPage {},
                            class: if matches!(route, Route::DealsPage {}) { "nav-link active" } else { "nav-link" },
                            "Today's Deals"
                        }
                        Link {
                            to: Route::StoresPage {},
                            class: if matches!(route, Route::StoresPage {}) { "nav-link active" } else { "nav-link" },
                            if saved_count > 0 {
                                "My Stores ({saved_count})"
                            } else {
                                "Add Stores"
                            }
                        }
                        Link {
                            to: Route::MarketsPage {},
                            class: if matches!(route, Route::MarketsPage {}) { "nav-link active" } else { "nav-link" },
                            "Markets & Sync"
                        }
                        Link {
                            to: Route::AnalyticsPage {},
                            class: if matches!(route, Route::AnalyticsPage {}) { "nav-link active" } else { "nav-link" },
                            "History & Analytics"
                        }
                    }

                    div { class: "top-actions",
                        a {
                            class: "btn",
                            href: "/api/deals?country=CH&only_discounted=true&limit=25",
                            target: "_blank",
                            "JSON API"
                        }
                        button {
                            class: "btn btn-primary",
                            disabled: triggering() || sync_running,
                            onclick: on_sync,
                            if sync_running || triggering() {
                                "Syncing..."
                            } else {
                                "Sync Now"
                            }
                        }
                    }
                }
            }

            main { class: "main",
                if let Some(msg) = sync_banner() {
                    div { class: "notice", "{msg}" }
                }
                Outlet::<Route> {}
            }

            footer { class: "site-footer",
                span { "OnSale — Built by " }
                a {
                    href: "https://github.com/KlevisImeri",
                    target: "_blank",
                    rel: "noopener noreferrer",
                    "Klevis Imeri"
                }
                span { " · " }
                a {
                    href: "https://github.com/KlevisImeri/onsale",
                    target: "_blank",
                    rel: "noopener noreferrer",
                    "Source (Apache-2.0)"
                }
            }
        }
    }
}

#[component]
fn DealsPage() -> Element {
    rsx! { deals::DealsView {} }
}

#[component]
fn StoresPage() -> Element {
    rsx! { stores::StoresView {} }
}

#[component]
fn MarketsPage() -> Element {
    rsx! { markets::MarketsView {} }
}

#[component]
fn AnalyticsPage() -> Element {
    rsx! { analytics::AnalyticsView {} }
}

pub fn chain_badge_class(chain: &str) -> &'static str {
    match chain {
        "migros" => "badge-chain chain-migros",
        "coop" => "badge-chain chain-coop",
        "denner" => "badge-chain chain-denner",
        "aldi" => "badge-chain chain-aldi",
        "lidl" => "badge-chain chain-lidl",
        "ottos" => "badge-chain chain-ottos",
        "volgshop" => "badge-chain chain-volgshop",
        _ => "badge-chain chain-default",
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
