use std::collections::HashSet;

use dioxus::prelude::*;

use crate::api::{get_deal_availability, get_deals, get_markets};
use crate::model::{
    DealAvailability, DealAvailabilityRequest, DealFilter, DealView, StoreView,
    deal_can_buy_online, delivery_info_for_market, format_distance_km,
};
use crate::ui::store_prefs::{StorePrefs, whole_chain_store};
use crate::ui::{Route, chain_badge_class};

const PAGE_SIZE: i64 = 48;

#[component]
pub fn DealsView() -> Element {
    let mut prefs = use_context::<StorePrefs>();

    let mut search = use_signal(String::new);
    let mut selected_store_id = use_signal(|| "all".to_string());
    let mut channel = use_signal(|| "all".to_string());
    let mut tag = use_signal(|| "all".to_string());
    let mut min_discount = use_signal(|| 0.0_f64);
    let mut only_discounted = use_signal(|| true);
    let mut hide_alcohol = use_signal(|| false);
    let mut sort = use_signal(|| "discount_desc".to_string());
    let mut page = use_signal(|| 0_i64);
    let mut active_deal = use_signal(|| Option::<DealView>::None);

    let markets_res = use_server_future(get_markets)?;

    let deals_res = use_server_future(move || {
        let saved = prefs.saved_stores.read().clone();
        let sel_store = selected_store_id();

        let (country_filter, market_id_filter, market_ids_filter) = if saved.is_empty() {
            // Until the user adds stores, default to CH so the landing page is immediately useful.
            (Some("CH".to_string()), None, None)
        } else if sel_store != "all"
            && let Some(chosen) = saved.iter().find(|s| s.id == sel_store)
        {
            (None, Some(chosen.market_id.clone()), None)
        } else {
            let mut seen = HashSet::new();
            let ids: Vec<String> = saved
                .iter()
                .filter_map(|s| {
                    if seen.insert(s.market_id.clone()) {
                        Some(s.market_id.clone())
                    } else {
                        None
                    }
                })
                .collect();
            (None, None, Some(ids.join(",")))
        };

        let filter = DealFilter {
            query: {
                let s = search();
                if s.trim().is_empty() { None } else { Some(s) }
            },
            country: country_filter,
            market_id: market_id_filter,
            market_ids: market_ids_filter,
            channel: Some(channel()),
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

    let markets = markets_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let ch_markets: Vec<_> = markets.iter().filter(|m| m.country == "CH").cloned().collect();

    let saved_stores = prefs.saved_stores.read().clone();
    let deals_data = deals_res.read().as_ref().and_then(|r| r.as_ref().ok()).cloned();

    // If the currently selected store chip was removed from My Stores, reset to "all".
    if selected_store_id() != "all" && !saved_stores.iter().any(|s| s.id == selected_store_id()) {
        selected_store_id.set("all".to_string());
    }

    rsx! {
        if saved_stores.is_empty() && *prefs.hydrated.read() {
            div { class: "setup-banner",
                div {
                    strong { "Personalize your feed to the stores you actually visit" }
                    p { class: "muted-sub",
                        "Pick exact supermarkets on the map (or add all Swiss chains in one click) so OnSale only shows deals you can walk to or order."
                    }
                }
                div { class: "stores-header-actions",
                    Link { to: Route::StoresPage {}, class: "btn btn-primary",
                        "📍 Pick Stores on Map"
                    }
                    if !ch_markets.is_empty() {
                        button {
                            class: "btn",
                            onclick: {
                                let list = ch_markets.clone();
                                move |_| {
                                    let entries: Vec<StoreView> =
                                        list.iter().map(whole_chain_store).collect();
                                    prefs.add_stores(&entries);
                                    page.set(0);
                                }
                            },
                            "+ Add all CH chains"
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

            // Channel & discount filters
            div { class: "filter-row",
                div { class: "chips",
                    for (code, label) in [
                        ("all", "All channels"),
                        ("in_store", "In-store"),
                        ("online", "Can buy online"),
                        ("online_only", "Online only"),
                    ] {
                        button {
                            key: "{code}",
                            class: if channel() == code { "chip active" } else { "chip" },
                            onclick: move |_| {
                                channel.set(code.to_string());
                                page.set(0);
                            },
                            "{label}"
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

            // My Stores filter bar: shows ONLY the stores the user added!
            div { class: "chips",
                if saved_stores.is_empty() {
                    span { class: "muted-sub", "Showing all Swiss markets · " }
                    Link { to: Route::StoresPage {}, class: "chip active",
                        "+ Add your stores on map"
                    }
                } else {
                    button {
                        class: if selected_store_id() == "all" { "chip active" } else { "chip" },
                        onclick: move |_| {
                            selected_store_id.set("all".to_string());
                            page.set(0);
                        },
                        "All My Stores ({saved_stores.len()})"
                    }
                    for st in saved_stores.iter() {
                        {
                            let sid = st.id.clone();
                            let sid_click = st.id.clone();
                            rsx! {
                                button {
                                    key: "{sid}",
                                    class: if selected_store_id() == sid { "chip active" } else { "chip" },
                                    onclick: move |_| {
                                        selected_store_id.set(sid_click.clone());
                                        page.set(0);
                                    },
                                    span { class: format!("chain-dot-sm {}", chain_badge_class(&st.chain)) }
                                    "{st.name}"
                                }
                            }
                        }
                    }
                    Link { to: Route::StoresPage {}, class: "chip chip-add-store",
                        "+ Add / Edit Stores"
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
                    h3 { "No deals match these filters" }
                    p { "Try loosening your filters, switching channels, or adding more stores on the Add Stores page." }
                }
            } else {
                div { class: "deals-grid",
                    for deal in data.items.iter() {
                        {
                            let store_hint = matching_store_hint(deal, &saved_stores);
                            let d_click = deal.clone();
                            rsx! {
                                DealCard {
                                    key: "{deal.offer_id}",
                                    deal: deal.clone(),
                                    store_hint,
                                    on_select: move |_| active_deal.set(Some(d_click.clone())),
                                }
                            }
                        }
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

        if let Some(selected) = active_deal() {
            DealDetailModal {
                deal: selected,
                on_close: move |_| active_deal.set(None),
            }
        }
    }
}

fn matching_store_hint(deal: &DealView, saved_stores: &[StoreView]) -> String {
    if deal.is_online_only {
        return "Online only".to_string();
    }
    let matching_physical: Vec<&StoreView> = saved_stores
        .iter()
        .filter(|s| s.market_id == deal.market_id && s.external_id != "*")
        .collect();
    if let Some(first) = matching_physical.first() {
        if matching_physical.len() > 1 {
            return format!("📍 {} +{}", first.name, matching_physical.len() - 1);
        }
        return format!("📍 {}", first.name);
    }
    if deal_can_buy_online(deal) {
        "In-store & online".to_string()
    } else {
        "In-store only".to_string()
    }
}

#[component]
fn DealCard(deal: DealView, store_hint: String, on_select: EventHandler<()>) -> Element {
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
        article {
            class: "deal-card deal-card-link",
            role: "button",
            tabindex: "0",
            onclick: move |_| on_select.call(()),
            onkeydown: move |e| {
                if e.key() == Key::Enter || e.key() == Key::Character(" ".to_string()) {
                    e.prevent_default();
                    on_select.call(());
                }
            },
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
                    if deal.is_online_only {
                        span { class: "mini-pill online", "Online only" }
                    } else if deal.promo_type.as_deref() == Some("megastore_promo") {
                        span { class: "mini-pill online", "Megastore" }
                    }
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
                    span { class: "deal-store-hint", title: "{store_hint}", "{store_hint}" }
                }
            }
        }
    }
}

#[component]
fn DealDetailModal(deal: DealView, on_close: EventHandler<()>) -> Element {
    let prefs = use_context::<StorePrefs>();
    let mut availability = use_signal(|| Option::<DealAvailability>::None);
    let mut loading = use_signal(|| true);
    let mut load_err = use_signal(|| Option::<String>::None);

    let offer_id = deal.offer_id;
    use_effect(move || {
        loading.set(true);
        load_err.set(None);
        let saved_store_ids: Vec<String> = prefs
            .saved_stores
            .read()
            .iter()
            .filter(|s| s.external_id != "*")
            .map(|s| s.id.clone())
            .collect();
        let loc = prefs.saved_location.read().clone();
        let rad = *prefs.radius_km.read();

        spawn(async move {
            let req = DealAvailabilityRequest {
                offer_id,
                saved_store_ids,
                lat: loc.as_ref().map(|l| l.lat),
                lng: loc.as_ref().map(|l| l.lng),
                radius_km: Some(rad.max(5.0)),
            };
            match get_deal_availability(req).await {
                Ok(avail) => availability.set(Some(avail)),
                Err(e) => load_err.set(Some(format!("Could not load store stock: {e}"))),
            }
            loading.set(false);
        });
    });

    let delivery = delivery_info_for_market(&deal.chain, &deal.country);
    let product_url = deal
        .product_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string);

    let unit_str = match (deal.unit_price, deal.unit_price_base.as_deref()) {
        (Some(v), Some(b)) => Some(format!("{} {v:.2}/{b}", deal.currency)),
        _ => deal.unit_price_raw.clone(),
    };

    rsx! {
        div {
            class: "modal-backdrop",
            tabindex: "-1",
            onclick: move |_| on_close.call(()),
            onkeydown: move |e| {
                if e.key() == Key::Escape {
                    on_close.call(());
                }
            },
            div {
                class: "modal-dialog",
                onclick: move |e| e.stop_propagation(),

                div { class: "modal-header",
                    div { class: "modal-header-badges",
                        span { class: format!("modal-chain-pill {}", chain_badge_class(&deal.chain)),
                            "{deal.market_name}"
                        }
                        if let Some(pct) = deal.discount_pct.filter(|p| *p > 0.0) {
                            span { class: "modal-discount-pill", "-{pct:.0}%" }
                        }
                        if deal.is_online_only {
                            span { class: "mini-pill online", "Online only" }
                        } else if deal.promo_type.as_deref() == Some("megastore_promo") {
                            span { class: "mini-pill online", "Coop Megastore" }
                        }
                    }
                    button {
                        class: "modal-close",
                        title: "Close",
                        onclick: move |_| on_close.call(()),
                        "×"
                    }
                }

                div { class: "modal-product-top",
                    div { class: "modal-thumb",
                        if let Some(img) = &deal.image_url {
                            img { src: "{img}", alt: "{deal.name}" }
                        } else {
                            div { class: "deal-media-empty", "{deal.market_name}" }
                        }
                    }
                    div { class: "modal-product-info",
                        div { class: "deal-meta-top",
                            span { class: "deal-brand",
                                if let Some(b) = &deal.brand { "{b}" } else { "{deal.market_name}" }
                            }
                            if let Some(sz) = &deal.size_raw {
                                span { "{sz}" }
                            }
                        }
                        h2 { class: "modal-title", "{deal.name}" }
                        if let Some(cat) = deal.category_path.as_deref().or(deal.category_root.as_deref()) {
                            div { class: "deal-cat", "{cat}" }
                        }

                        div { class: "modal-price-row",
                            span { class: "price-now", style: "font-size: 26px;",
                                "{deal.currency} {deal.price:.2}"
                            }
                            if let Some(reg) = deal.regular_price.filter(|r| *r > deal.price) {
                                span { class: "price-was", "{deal.currency} {reg:.2}" }
                            }
                            if let Some(up) = unit_str {
                                span { class: "unit-price", "({up})" }
                            }
                        }

                        div { class: "pill-list", style: "margin-top: 8px;",
                            if let Some(vt) = &deal.valid_to {
                                span { class: "mini-pill", "Valid until {vt}" }
                            } else if let Some(t) = &deal.valid_text {
                                span { class: "mini-pill", "{t}" }
                            }
                            if deal.is_organic { span { class: "mini-pill bio", "Bio" } }
                            if deal.is_vegan { span { class: "mini-pill bio", "Vegan" } }
                            if let Some(kcal) = deal.energy_kcal {
                                span { class: "mini-pill", "{kcal:.0} kcal/100g" }
                            }
                            if let Some(prot) = deal.protein_g {
                                span { class: "mini-pill prot", "{prot:.1}g protein/100g" }
                            }
                        }
                    }
                }

                // Online delivery & shipping costs
                div { class: "modal-section",
                    h3 { class: "modal-section-title", "Online Delivery & Shipping" }
                    div { class: "delivery-grid",
                        div { class: "delivery-cell",
                            div { class: "kpi-label", "Channel" }
                            div { class: "delivery-val",
                                if deal.is_online_only || delivery.online_only_chain {
                                    "Online delivery only"
                                } else if delivery.has_online_delivery {
                                    "In-store & Online"
                                } else {
                                    "In-store only"
                                }
                            }
                        }
                        div { class: "delivery-cell",
                            div { class: "kpi-label", "Min. Order" }
                            div { class: "delivery-val",
                                "{delivery.min_order.as_deref().unwrap_or(\"N/A (in-store only)\")}"
                            }
                        }
                        div { class: "delivery-cell",
                            div { class: "kpi-label", "Shipping Cost" }
                            div { class: "delivery-val",
                                "{delivery.shipping_cost.as_deref().unwrap_or(\"No online delivery\")}"
                            }
                        }
                        if let Some(pickup) = &delivery.pickup_cost {
                            div { class: "delivery-cell",
                                div { class: "kpi-label", "Pickup / Click & Collect" }
                                div { class: "delivery-val", "{pickup}" }
                            }
                        }
                    }
                    p { class: "muted-sub", style: "margin-top: 8px;", "{delivery.note}" }
                }

                // Exact branches & live stock
                div { class: "modal-section",
                    div { class: "modal-section-head",
                        h3 { class: "modal-section-title", style: "margin-bottom: 0;",
                            "Where to Buy In Person"
                        }
                        Link {
                            to: Route::StoresPage {},
                            class: "deal-link",
                            style: "font-size: 12px;",
                            onclick: move |_| on_close.call(()),
                            "Edit My Stores →"
                        }
                    }

                    if loading() {
                        div { class: "muted-sub", style: "padding: 12px 0;",
                            if delivery.supports_live_stock {
                                "Checking live branch stock for {deal.market_name}..."
                            } else {
                                "Loading your saved & nearby branches..."
                            }
                        }
                    } else if let Some(err) = load_err() {
                        div { class: "notice notice-error", "{err}" }
                    } else if let Some(avail) = availability.read().as_ref() {
                        if let Some(note) = &avail.live_stock_note {
                            p { class: "muted-sub", style: "margin-bottom: 10px;", "{note}" }
                        }

                        if avail.branches.is_empty() {
                            div { class: "saved-empty-hint",
                                "No specific physical branches saved or nearby yet. "
                                Link {
                                    to: Route::StoresPage {},
                                    class: "deal-link",
                                    onclick: move |_| on_close.call(()),
                                    "Pick your stores on the map →"
                                }
                            }
                        } else {
                            div { class: "branch-list",
                                for item in avail.branches.iter() {
                                    {
                                        let addr = item.store.address_line();
                                        let maps_url = item.store.google_maps_url();
                                        let (stock_cls, stock_label) = match item.stock_status.as_str() {
                                            "in_stock" => (
                                                "stock-pill stock-in",
                                                match item.quantity {
                                                    Some(q) => format!("In stock ({q})"),
                                                    None => "In stock".to_string(),
                                                },
                                            ),
                                            "low_stock" => (
                                                "stock-pill stock-low",
                                                match item.quantity {
                                                    Some(q) => format!("Low stock ({q})"),
                                                    None => "Low stock".to_string(),
                                                },
                                            ),
                                            "out_of_stock" => (
                                                "stock-pill stock-out",
                                                "Out of stock".to_string(),
                                            ),
                                            _ => ("stock-pill stock-unk", "In-store promo".to_string()),
                                        };
                                        rsx! {
                                            div {
                                                key: "{item.store.id}",
                                                class: if item.is_saved { "branch-row saved" } else { "branch-row" },
                                                div { class: "branch-row-info",
                                                    div { class: "store-row-top",
                                                        strong { "{item.store.name}" }
                                                        if item.is_saved {
                                                            span { class: "mini-pill bio", "★ My Store" }
                                                        }
                                                        if let Some(d) = item.store.distance_km {
                                                            span { class: "store-dist", "{format_distance_km(d)}" }
                                                        }
                                                    }
                                                    if !addr.is_empty() {
                                                        div { class: "store-addr", "{addr}" }
                                                    }
                                                    if let Some(h) = &item.store.opening_hours {
                                                        div { class: "store-addr", "Hours: {h}" }
                                                    }
                                                }
                                                div { class: "branch-row-right",
                                                    span { class: "{stock_cls}", "{stock_label}" }
                                                    a {
                                                        class: "btn",
                                                        style: "padding: 5px 9px; font-size: 12px;",
                                                        href: "{maps_url}",
                                                        target: "_blank",
                                                        rel: "noopener noreferrer",
                                                        "Google Maps ↗"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "modal-footer",
                    button {
                        class: "btn",
                        onclick: move |_| on_close.call(()),
                        "Close"
                    }
                    if let Some(url) = product_url {
                        a {
                            class: "btn btn-primary",
                            href: "{url}",
                            target: "_blank",
                            rel: "noopener noreferrer",
                            "Open on {deal.market_name} →"
                        }
                    }
                }
            }
        }
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    fn sample_deal(product_url: Option<&str>) -> DealView {
        DealView {
            offer_id: 1,
            product_id: 10,
            market_id: "ch:migros".to_string(),
            chain: "migros".to_string(),
            country: "CH".to_string(),
            market_name: "Migros (CH)".to_string(),
            external_id: "12345".to_string(),
            secondary_id: Some("100005503".to_string()),
            gtin: None,
            name: "Bio Pouletbrust".to_string(),
            subtitle: None,
            description: None,
            brand: Some("M-Classic".to_string()),
            category_root: Some("Meat".to_string()),
            category_path: Some("Meat / Poultry".to_string()),
            size_raw: Some("300g".to_string()),
            base_quantity_g_or_ml: Some(300.0),
            multipack_count: None,
            origin: Some("CH".to_string()),
            image_url: None,
            product_url: product_url.map(str::to_string),
            labels: None,
            tags: None,
            is_organic: true,
            is_vegan: false,
            is_vegetarian: false,
            is_gluten_free: false,
            is_lactose_free: false,
            is_regional: false,
            is_alcohol: false,
            is_online_only: false,
            is_in_store: true,
            average_rating: None,
            energy_kcal: None,
            protein_g: Some(23.0),
            price: 5.95,
            regular_price: Some(9.95),
            currency: "CHF".to_string(),
            discount_amount: Some(4.0),
            discount_pct: Some(40.2),
            unit_price: Some(19.83),
            unit_price_base: Some("kg".to_string()),
            unit_price_raw: None,
            promo_type: None,
            promo_badge: None,
            promo_description: None,
            campaign_title: None,
            valid_from: None,
            valid_to: Some("2026-12-25".to_string()),
            valid_text: None,
            is_active: true,
            first_seen_at: "2026-12-19T12:00:00Z".to_string(),
            last_seen_at: "2026-12-19T12:00:00Z".to_string(),
            times_seen: 1,
        }
    }

    #[component]
    fn TestDealCardHost(deal: DealView, store_hint: String) -> Element {
        rsx! {
            DealCard {
                deal,
                store_hint,
                on_select: |_| {},
            }
        }
    }

    fn render_deal_card(deal: DealView, store_hint: &str) -> String {
        let mut dom = VirtualDom::new_with_props(
            TestDealCardHost,
            TestDealCardHostProps {
                deal,
                store_hint: store_hint.to_string(),
            },
        );
        dom.rebuild_in_place();
        dioxus::ssr::render(&dom)
    }

    #[test]
    fn deal_card_renders_clickable_without_open_button_and_shows_store_hint() {
        let deal = sample_deal(Some("https://www.migros.ch/de/product/12345"));
        let html = render_deal_card(deal, "📍 Migros Zürich - City");
        assert!(html.contains("deal-card deal-card-link"));
        assert!(html.contains("role=\"button\""));
        assert!(html.contains("📍 Migros Zürich - City"));
        assert!(!html.contains("Open →"));
    }

    #[test]
    fn deal_card_renders_online_only_and_megastore_pills() {
        let mut online_deal = sample_deal(Some("https://www.coop.ch/de/p/1"));
        online_deal.is_online_only = true;
        let online_html = render_deal_card(online_deal, "Online only");
        assert!(online_html.contains("Online only"));

        let mut mega_deal = sample_deal(Some("https://www.coop.ch/de/p/2"));
        mega_deal.promo_type = Some("megastore_promo".to_string());
        let mega_html = render_deal_card(mega_deal, "In-store & online");
        assert!(mega_html.contains("Megastore"));
    }

    #[test]
    fn matching_store_hint_prefers_saved_physical_branch_over_generic_channel() {
        let deal = sample_deal(Some("https://www.migros.ch/de/product/1"));
        let generic = matching_store_hint(&deal, &[]);
        assert_eq!(generic, "In-store & online");

        let saved = vec![
            StoreView {
                id: "ch:migros::0150202".to_string(),
                market_id: "ch:migros".to_string(),
                chain: "migros".to_string(),
                country: "CH".to_string(),
                market_name: "Migros (CH)".to_string(),
                external_id: "0150202".to_string(),
                name: "Migros Zürich - City".to_string(),
                street: None,
                zip: None,
                city: None,
                lat: 47.37,
                lng: 8.53,
                distance_km: Some(0.4),
                opening_hours: None,
                is_megastore: false,
                is_pickup_possible: false,
            },
            StoreView {
                id: "ch:migros::0150362".to_string(),
                market_id: "ch:migros".to_string(),
                chain: "migros".to_string(),
                country: "CH".to_string(),
                market_name: "Migros (CH)".to_string(),
                external_id: "0150362".to_string(),
                name: "Migros Limmatplatz".to_string(),
                street: None,
                zip: None,
                city: None,
                lat: 47.38,
                lng: 8.53,
                distance_km: Some(0.8),
                opening_hours: None,
                is_megastore: false,
                is_pickup_possible: false,
            },
        ];
        assert_eq!(
            matching_store_hint(&deal, &saved),
            "📍 Migros Zürich - City +1"
        );
    }
}
