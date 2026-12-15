use dioxus::prelude::*;

use crate::api::{get_markets, trigger_sync};
use crate::ui::chain_badge_class;

#[component]
pub fn MarketsView() -> Element {
    let mut markets_res = use_server_future(get_markets)?;
    let mut feedback = use_signal(|| Option::<String>::None);

    let markets = markets_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();

    rsx! {
        div { class: "results-bar",
            h2 { class: "section-title", "Connected Markets ({markets.len()})" }
            button {
                class: "btn btn-primary",
                onclick: move |_| async move {
                    match trigger_sync(None).await {
                        Ok(r) => feedback.set(Some(r.message)),
                        Err(e) => feedback.set(Some(format!("Error: {e}"))),
                    }
                    markets_res.restart();
                },
                "Sync All Markets"
            }
        }

        if let Some(msg) = feedback() {
            div { class: "notice", "{msg}" }
        }

        div { class: "cards-grid",
            for m in markets.iter() {
                {
                    let mid = m.id.clone();
                    let mid_sync = m.id.clone();
                    let status_cls = match m.last_status.as_deref() {
                        Some("ok") => "status-pill status-ok",
                        Some("running") => "status-pill status-running",
                        Some("error") => "status-pill status-error",
                        _ => "status-pill status-idle",
                    };
                    let status_label = m.last_status.as_deref().unwrap_or("not fetched");
                    rsx! {
                        article { key: "{mid}", class: "market-card",
                            div { class: "market-header",
                                div {
                                    span { class: chain_badge_class(&m.chain), style: "position: static; margin-right: 8px;", "{m.country}" }
                                    strong { "{m.display_name}" }
                                }
                                span { class: "{status_cls}", "{status_label}" }
                            }

                            div { class: "kpi-strip", style: "margin-bottom: 0; grid-template-columns: repeat(3, 1fr);",
                                div {
                                    div { class: "kpi-label", "Active" }
                                    div { style: "font-size: 18px; font-weight: 700;", "{m.active_offers}" }
                                }
                                div {
                                    div { class: "kpi-label", "History" }
                                    div { style: "font-size: 18px; font-weight: 700;", "{m.total_offers}" }
                                }
                                div {
                                    div { class: "kpi-label", "Avg Off" }
                                    div { style: "font-size: 18px; font-weight: 700; color: #6ee7b7;",
                                        if let Some(avg) = m.avg_discount_pct {
                                            "-{avg:.1}%"
                                        } else {
                                            "—"
                                        }
                                    }
                                }
                            }

                            div { style: "font-size: 12px; color: var(--text-muted);",
                                "ID: {m.id} · Currency: {m.currency} · Products tracked: {m.total_products}"
                            }

                            if let Some(ts) = &m.last_fetched_at {
                                div { style: "font-size: 12px; color: var(--text-dim);",
                                    "Last run: {ts.chars().take(19).collect::<String>()} UTC"
                                }
                            }

                            if let Some(err) = &m.last_error {
                                div { style: "font-size: 12px; color: #fca5a5; word-break: break-word;",
                                    "Last error: {err}"
                                }
                            }

                            div { style: "display: flex; justify-content: space-between; align-items: center; margin-top: auto; padding-top: 8px; border-top: 1px solid var(--border);",
                                if let Some(url) = &m.website_url {
                                    a {
                                        class: "deal-link",
                                        href: "{url}",
                                        target: "_blank",
                                        rel: "noopener noreferrer",
                                        "Store site →"
                                    }
                                } else {
                                    span {}
                                }
                                button {
                                    class: "btn",
                                    onclick: move |_| {
                                        let id = mid_sync.clone();
                                        async move {
                                            match trigger_sync(Some(id)).await {
                                                Ok(r) => feedback.set(Some(r.message)),
                                                Err(e) => feedback.set(Some(format!("Error: {e}"))),
                                            }
                                            markets_res.restart();
                                        }
                                    },
                                    "Sync"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
