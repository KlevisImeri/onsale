use dioxus::prelude::*;

use crate::api::{get_deals, get_markets, get_stats};
use crate::model::{DealFilter, DealView};
use crate::ui::{chain_badge_class, format_bytes};

const PAGE_SIZE: i64 = 48;

#[component]
pub fn DealsView() -> Element {
    let mut search = use_signal(String::new);
    let mut country = use_signal(|| "CH".to_string());
    let mut market_id = use_signal(|| "all".to_string());
    let mut tag = use_signal(|| "all".to_string());
    let mut min_discount = use_signal(|| 0.0_f64);
    let mut only_discounted = use_signal(|| true);
    let mut hide_alcohol = use_signal(|| false);
    let mut sort = use_signal(|| "discount_desc".to_string());
    let mut page = use_signal(|| 0_i64);

    let stats_res = use_server_future(get_stats)?;
    let markets_res = use_server_future(get_markets)?;

    let deals_res = use_server_future(move || {
        let filter = DealFilter {
            query: {
                let s = search();
                if s.trim().is_empty() { None } else { Some(s) }
            },
            country: Some(country()),
            market_id: Some(market_id()),
            category: None,
            tag: Some(tag()),
            min_discount_pct: if min_discount() > 0.0 {
                Some(min_discount())
            } else {
                None
            },
            max_price: None,
            only_discounted: Some(only_discounted()),
            hide_alcohol: Some(hide_alcohol()),
            include_expired: Some(false),
            sort: Some(sort()),
            limit: Some(PAGE_SIZE),
            offset: Some(page() * PAGE_SIZE),
        };
        async move { get_deals(filter).await }
    })?;

    let stats = stats_res.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();
    let markets = markets_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let visible_markets: Vec<_> = markets
        .iter()
        .filter(|m| country() == "all" || m.country == country())
        .cloned()
        .collect();

    let deals_data = deals_res.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();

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
                    div { class: "kpi-label", "SQLite Database" }
                    div { class: "kpi-value", "{format_bytes(st.db_size_bytes)}" }
                    div { class: "kpi-sub",
                        if let Some(ts) = &st.last_sync_at {
                            "Last sync: {ts.chars().take(16).collect::<String>()} UTC"
                        } else {
                            "Auto-sync every {st.next_sync_interval_hours}h"
                        }
                    }
                }
            }
        }

        section { class: "filter-panel",
            div { class: "filter-row",
                input {
                    class: "input search-input",
                    r#type: "search",
                    placeholder: "Search food, brands, categories (e.g. poulet, lachs, käse, bio, pasta)...",
                    value: "{search}",
                    oninput: move |e| {
                        search.set(e.value());
                        page.set(0);
                    },
                }

                select {
                    class: "select",
                    value: "{sort}",
                    onchange: move |e| {
                        sort.set(e.value());
                        page.set(0);
                    },
                    option { value: "discount_desc", "Sort: Biggest % off" }
                    option { value: "savings_desc", "Sort: Most money saved" }
                    option { value: "unit_price_asc", "Sort: Cheapest per kg / l" }
                    option { value: "price_asc", "Sort: Lowest price" }
                    option { value: "ending_soon", "Sort: Ending soon" }
                    option { value: "newest", "Sort: Newly spotted" }
                }

                select {
                    class: "select",
                    value: "{tag}",
                    onchange: move |e| {
                        tag.set(e.value());
                        page.set(0);
                    },
                    option { value: "all", "All diets & tags" }
                    option { value: "organic", "Organic / Bio" }
                    option { value: "vegan", "Vegan" }
                    option { value: "vegetarian", "Vegetarian" }
                    option { value: "gluten-free", "Gluten-free" }
                    option { value: "lactose-free", "Lactose-free" }
                    option { value: "regional", "Regional" }
                    option { value: "swiss-made", "Swiss-made" }
                }
            }

            div { class: "filter-row",
                div { class: "chips",
                    button {
                        class: if country() == "all" { "chip active" } else { "chip" },
                        onclick: move |_| {
                            country.set("all".to_string());
                            market_id.set("all".to_string());
                            page.set(0);
                        },
                        "All Countries"
                    }
                    if let Some(st) = stats.as_ref() {
                        for cc in st.countries.iter() {
                            {
                                let cc_owned = cc.clone();
                                let cc_click = cc.clone();
                                rsx! {
                                    button {
                                        key: "{cc_owned}",
                                        class: if country() == cc_owned { "chip active" } else { "chip" },
                                        onclick: move |_| {
                                            country.set(cc_click.clone());
                                            market_id.set("all".to_string());
                                            page.set(0);
                                        },
                                        "{cc_owned}"
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "chips",
                    for pct in [0.0_f64, 20.0, 30.0, 40.0, 50.0] {
                        button {
                            key: "{pct}",
                            class: if (min_discount() - pct).abs() < 0.1 { "chip active" } else { "chip" },
                            onclick: move |_| {
                                min_discount.set(pct);
                                page.set(0);
                            },
                            if pct == 0.0 { "Any %" } else { "{pct:.0}%+" }
                        }
                    }
                }

                label { class: "toggle-label",
                    input {
                        r#type: "checkbox",
                        checked: only_discounted(),
                        onchange: move |e| {
                            only_discounted.set(e.checked());
                            page.set(0);
                        }
                    }
                    "Only discounted"
                }

                label { class: "toggle-label",
                    input {
                        r#type: "checkbox",
                        checked: hide_alcohol(),
                        onchange: move |e| {
                            hide_alcohol.set(e.checked());
                            page.set(0);
                        }
                    }
                    "Hide alcohol"
                }
            }

            div { class: "chips",
                button {
                    class: if market_id() == "all" { "chip active" } else { "chip" },
                    onclick: move |_| {
                        market_id.set("all".to_string());
                        page.set(0);
                    },
                    "All Markets"
                }
                for m in visible_markets.iter() {
                    {
                        let mid = m.id.clone();
                        let mid_click = m.id.clone();
                        rsx! {
                            button {
                                key: "{mid}",
                                class: if market_id() == mid { "chip active" } else { "chip" },
                                onclick: move |_| {
                                    market_id.set(mid_click.clone());
                                    page.set(0);
                                },
                                "{m.display_name} ({m.active_offers})"
                            }
                        }
                    }
                }
            }
        }

        if let Some(data) = deals_data {
            div { class: "results-bar",
                span { "Showing {data.items.len()} of {data.total} matching deals" }
                if data.total > PAGE_SIZE {
                    span { "Page {page() + 1} of {(data.total + PAGE_SIZE - 1) / PAGE_SIZE}" }
                }
            }

            if data.items.is_empty() {
                div { class: "empty-state",
                    h3 { "No deals match these filters yet" }
                    p { "Try loosening your filters, switching countries, or click Sync Now to fetch fresh supermarket offers." }
                }
            } else {
                div { class: "deals-grid",
                    for deal in data.items.iter() {
                        DealCard { key: "{deal.offer_id}", deal: deal.clone() }
                    }
                }

                if data.total > PAGE_SIZE {
                    div { class: "pagination",
                        button {
                            class: "btn",
                            disabled: page() == 0,
                            onclick: move |_| page.set((page() - 1).max(0)),
                            "Previous"
                        }
                        span { "Page {page() + 1} / {(data.total + PAGE_SIZE - 1) / PAGE_SIZE}" }
                        button {
                            class: "btn",
                            disabled: (page() + 1) * PAGE_SIZE >= data.total,
                            onclick: move |_| page.set(page() + 1),
                            "Next"
                        }
                    }
                }
            }
        } else {
            div { class: "empty-state", "Loading deals..." }
        }
    }
}

#[component]
fn DealCard(deal: DealView) -> Element {
    let badge_text = if let Some(pct) = deal.discount_pct.filter(|p| *p > 0.0) {
        Some(format!("-{pct:.0}%"))
    } else {
        deal.promo_badge.clone()
    };

    let unit_str = match (deal.unit_price, deal.unit_price_base.as_deref()) {
        (Some(v), Some(b)) => Some(format!("{} {v:.2}/{b}", deal.currency)),
        _ => deal.unit_price_raw.clone(),
    };

    let valid_label = match (deal.valid_to.as_deref(), deal.valid_text.as_deref()) {
        (Some(vt), _) => Some(format!("until {vt}")),
        (None, Some(t)) => Some(t.to_string()),
        _ => None,
    };

    rsx! {
        article { class: "deal-card",
            div { class: "deal-media",
                if let Some(img) = &deal.image_url {
                    img { src: "{img}", alt: "{deal.name}", loading: "lazy" }
                } else {
                    div { class: "deal-media-empty", "{deal.market_name}" }
                }

                if let Some(badge) = badge_text {
                    span { class: "badge-discount", "{badge}" }
                }
                span { class: chain_badge_class(&deal.chain), "{deal.chain} · {deal.country}" }
            }

            div { class: "deal-body",
                div { class: "deal-meta-top",
                    span { class: "deal-brand",
                        if let Some(b) = &deal.brand { "{b}" } else { "{deal.market_name}" }
                    }
                    if let Some(sz) = &deal.size_raw {
                        span { "{sz}" }
                    }
                }

                div { class: "deal-name", title: "{deal.name}", "{deal.name}" }

                if let Some(cat) = deal.category_path.as_deref().or(deal.category_root.as_deref()) {
                    div { class: "deal-cat", title: "{cat}", "{cat}" }
                }

                div { class: "pill-list",
                    if deal.is_organic {
                        span { class: "mini-pill bio", "Bio" }
                    }
                    if deal.is_vegan {
                        span { class: "mini-pill bio", "Vegan" }
                    } else if deal.is_vegetarian {
                        span { class: "mini-pill", "Vegetarian" }
                    }
                    if deal.is_regional {
                        span { class: "mini-pill", "Regional" }
                    }
                    if let Some(prot) = deal.protein_g.filter(|p| *p >= 12.0) {
                        span { class: "mini-pill prot", "{prot:.0}g protein/100g" }
                    }
                    if let Some(rating) = deal.average_rating {
                        span { class: "mini-pill", "★ {rating:.1}" }
                    }
                }

                div { class: "deal-prices",
                    div {
                        span { class: "price-now", "{deal.currency} {deal.price:.2}" }
                        if let Some(reg) = deal.regular_price.filter(|r| *r > deal.price) {
                            span { class: "price-was", "{deal.currency} {reg:.2}" }
                        }
                    }
                    if let Some(up) = unit_str {
                        span { class: "unit-price", "{up}" }
                    }
                }

                div { class: "deal-footer",
                    span {
                        if let Some(v) = valid_label {
                            "{v}"
                        } else {
                            "Seen {deal.times_seen}x"
                        }
                    }
                    if let Some(url) = &deal.product_url {
                        a {
                            class: "deal-link",
                            href: "{url}",
                            target: "_blank",
                            rel: "noopener noreferrer",
                            "Open →"
                        }
                    }
                }
            }
        }
    }
}
