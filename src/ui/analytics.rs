use dioxus::prelude::*;

use crate::api::{get_fetch_runs, get_stats};
use crate::ui::format_bytes;

#[component]
pub fn AnalyticsView() -> Element {
    let stats_res = use_server_future(get_stats)?;
    let runs_res = use_server_future(|| get_fetch_runs(50))?;

    let stats = stats_res.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();
    let runs = runs_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();

    rsx! {
        if let Some(st) = stats.as_ref() {
            div { class: "kpi-strip",
                div { class: "kpi-card",
                    div { class: "kpi-label", "Active Offers" }
                    div { class: "kpi-value", "{st.active_offers}" }
                    div { class: "kpi-sub", "{st.active_discounted_offers} with % discount" }
                }
                div { class: "kpi-card",
                    div { class: "kpi-label", "Active Markets" }
                    div { class: "kpi-value", "{st.active_markets}" }
                    div { class: "kpi-sub", "Countries: {st.countries.join(\", \")}" }
                }
                div { class: "kpi-card",
                    div { class: "kpi-label", "Historical Archive" }
                    div { class: "kpi-value", "{st.total_historical_offers}" }
                    div { class: "kpi-sub", "{st.total_products} unique products" }
                }
                div { class: "kpi-card",
                    div { class: "kpi-label", "Fetch Runs Logged" }
                    div { class: "kpi-value", "{st.total_fetch_runs}" }
                    div { class: "kpi-sub", "Auto-sync every {st.next_sync_interval_hours}h" }
                }
                div { class: "kpi-card",
                    div { class: "kpi-label", "SQLite Database" }
                    div { class: "kpi-value", "{format_bytes(st.db_size_bytes)}" }
                    div { class: "kpi-sub",
                        if let Some(ts) = &st.last_sync_at {
                            "Last sync: {ts.chars().take(16).collect::<String>()} UTC"
                        } else {
                            "SQLite WAL + FTS5"
                        }
                    }
                }
            }

            div { class: "table-card",
                h2 { class: "section-title", "Active Offers by Category" }
                if st.top_categories.is_empty() {
                    p { style: "color: var(--text-muted);", "No category data yet." }
                } else {
                    table {
                        thead {
                            tr {
                                th { "Category" }
                                th { "Active Offers" }
                                th { "Avg Discount" }
                                th { "Lowest Price" }
                            }
                        }
                        tbody {
                            for cat in st.top_categories.iter() {
                                tr { key: "{cat.category}",
                                    td { "{cat.category}" }
                                    td { "{cat.active_offers}" }
                                    td {
                                        if let Some(avg) = cat.avg_discount_pct {
                                            "-{avg:.1}%"
                                        } else {
                                            "—"
                                        }
                                    }
                                    td {
                                        if let Some(minp) = cat.min_price {
                                            "{minp:.2}"
                                        } else {
                                            "—"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "table-card",
                h2 { class: "section-title", "Shrinkflation / Pack Size Changes Detected" }
                if st.size_changes.is_empty() {
                    p { style: "color: var(--text-muted); font-size: 13px;",
                        "No pack-size changes detected yet. Whenever an existing product's grams/ml changes between runs, it is automatically logged here."
                    }
                } else {
                    table {
                        thead {
                            tr {
                                th { "Market" }
                                th { "Product" }
                                th { "Old Size" }
                                th { "New Size" }
                                th { "Detected" }
                            }
                        }
                        tbody {
                            for sc in st.size_changes.iter() {
                                tr { key: "{sc.id}",
                                    td { "{sc.market_id}" }
                                    td { "{sc.product_name}" }
                                    td { "{sc.old_size_raw.as_deref().unwrap_or(\"—\")}" }
                                    td { "{sc.new_size_raw.as_deref().unwrap_or(\"—\")}" }
                                    td { "{sc.detected_at.chars().take(16).collect::<String>()}" }
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "table-card",
            h2 { class: "section-title", "Recent Fetch Runs" }
            if runs.is_empty() {
                p { style: "color: var(--text-muted);", "No fetch runs recorded yet." }
            } else {
                table {
                    thead {
                        tr {
                            th { "ID" }
                            th { "Market" }
                            th { "Status" }
                            th { "Fetched" }
                            th { "New" }
                            th { "Updated" }
                            th { "Duration" }
                            th { "Started (UTC)" }
                            th { "Error" }
                        }
                    }
                    tbody {
                        for r in runs.iter() {
                            tr { key: "{r.id}",
                                td { "#{r.id}" }
                                td { "{r.market_id}" }
                                td {
                                    span {
                                        class: match r.status.as_str() {
                                            "ok" => "status-pill status-ok",
                                            "running" => "status-pill status-running",
                                            _ => "status-pill status-error",
                                        },
                                        "{r.status}"
                                    }
                                }
                                td { "{r.items_fetched}" }
                                td { "{r.offers_new}" }
                                td { "{r.offers_updated}" }
                                td {
                                    if let Some(ms) = r.duration_ms {
                                        "{ms} ms"
                                    } else {
                                        "—"
                                    }
                                }
                                td { "{r.started_at.chars().take(19).collect::<String>()}" }
                                td { style: "color: #fca5a5; max-width: 260px; word-break: break-word;",
                                    "{r.error_message.as_deref().unwrap_or(\"\")}"
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "table-card",
            h2 { class: "section-title", "Direct SQLite & API Queries" }
            div { class: "code-block",
r#"# Top Swiss deals > 35% off via REST API
curl -s "http://localhost:8080/api/deals?country=CH&min_discount_pct=35&hide_alcohol=true&limit=20" | jq .

# Direct SQLite analytics on /data/onsale.db (price cadence & unit-price leaders)
sqlite3 /data/onsale.db "
  SELECT p.market_id, p.name, o.price, o.regular_price, o.discount_pct, o.unit_price, o.unit_price_base
  FROM offers o JOIN products p ON p.id = o.product_id
  WHERE o.is_active = 1 AND o.discount_pct >= 40
  ORDER BY o.discount_pct DESC LIMIT 25;
""#
            }
        }
    }
}
