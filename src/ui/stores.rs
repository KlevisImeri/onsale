use dioxus::prelude::*;

use crate::api::{find_nearby_stores, get_markets};
use crate::model::{
    GeoLocation, NearbyStoresRequest, StoreView, delivery_info_for_market, format_distance_km,
};
use crate::ui::store_prefs::{StorePrefs, whole_chain_store};
use crate::ui::{Route, chain_badge_class};

#[component]
pub fn StoresView() -> Element {
    let mut prefs = use_context::<StorePrefs>();
    let markets_res = use_server_future(get_markets)?;
    let markets = markets_res
        .read()
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();

    let mut search_input = use_signal(|| {
        prefs
            .saved_location
            .read()
            .as_ref()
            .map(|l| l.label.clone())
            .unwrap_or_else(|| "8001 Zürich".to_string())
    });
    let mut radius_km = use_signal(|| *prefs.radius_km.read());
    let mut center = use_signal(|| {
        prefs.saved_location.read().clone().unwrap_or(GeoLocation {
            lat: 47.3769,
            lng: 8.5417,
            label: "8001 Zürich".to_string(),
            zip: Some("8001".to_string()),
            city: Some("Zürich".to_string()),
        })
    });
    let nearby_stores = use_signal(Vec::<StoreView>::new);
    let warnings = use_signal(Vec::<String>::new);
    let mut loading = use_signal(|| false);
    let mut error_msg = use_signal(|| Option::<String>::None);
    let mut chain_filter = use_signal(|| "all".to_string());
    let mut initial_loaded = use_signal(|| false);

    // Run a nearby search by text query or explicit coordinates.
    let run_search = move |query: Option<String>, lat: Option<f64>, lng: Option<f64>, rad: f64| {
        let mut loading = loading;
        let mut error_msg = error_msg;
        let mut search_input = search_input;
        let mut center = center;
        let mut nearby_stores = nearby_stores;
        let mut warnings = warnings;
        let mut prefs = prefs;
        loading.set(true);
        error_msg.set(None);
        spawn(async move {
            let req = NearbyStoresRequest {
                query,
                lat,
                lng,
                radius_km: Some(rad),
                country: Some("CH".to_string()),
            };
            match find_nearby_stores(req).await {
                Ok(resp) => {
                    search_input.set(resp.center.label.clone());
                    center.set(resp.center.clone());
                    prefs.set_location(resp.center, resp.radius_km);
                    nearby_stores.set(resp.stores);
                    warnings.set(resp.warnings);
                }
                Err(e) => {
                    error_msg.set(Some(format!("Store search failed: {e}")));
                }
            }
            loading.set(false);
        });
    };

    // Initial load once prefs are hydrated on the client.
    use_effect(move || {
        let hyd = *prefs.hydrated.read();
        if hyd && !*initial_loaded.read() {
            initial_loaded.set(true);
            let rad = *prefs.radius_km.read();
            radius_km.set(rad);
            if let Some(loc) = prefs.saved_location.read().clone() {
                search_input.set(loc.label.clone());
                center.set(loc.clone());
                run_search(None, Some(loc.lat), Some(loc.lng), rad);
            } else {
                run_search(Some("8001".to_string()), None, None, rad);
            }
        }
    });

    // Bridge Leaflet pin clicks & map clicks back into Dioxus signals.
    use_effect(move || {
        spawn(async move {
            let mut eval = document::eval(
                r#"
                window.__onsaleToggleStore = function(id) {
                    dioxus.send({ type: "toggle", id: id });
                };
                window.__onsalePickPoint = function(lat, lng) {
                    dioxus.send({ type: "point", lat: lat, lng: lng });
                };
                "#,
            );
            while let Ok(msg) = eval.recv::<serde_json::Value>().await {
                match msg.get("type").and_then(|v| v.as_str()) {
                    Some("toggle") => {
                        if let Some(id) = msg.get("id").and_then(|v| v.as_str()) {
                            let found = nearby_stores
                                .read()
                                .iter()
                                .find(|s| s.id == id)
                                .cloned();
                            if let Some(store) = found {
                                prefs.toggle_store(store);
                            } else {
                                prefs.remove_store(id);
                            }
                        }
                    }
                    Some("point") => {
                        if let (Some(lat), Some(lng)) = (
                            msg.get("lat").and_then(|v| v.as_f64()),
                            msg.get("lng").and_then(|v| v.as_f64()),
                        ) {
                            let rad = *radius_km.read();
                            run_search(None, Some(lat), Some(lng), rad);
                        }
                    }
                    _ => {}
                }
            }
        });
    });

    // Re-render Leaflet markers whenever nearby stores, saved stores, filter, or center change.
    use_effect(move || {
        let c = center.read().clone();
        let rad = *radius_km.read();
        let cf = chain_filter.read().clone();
        let saved_ids: Vec<String> = prefs.saved_stores.read().iter().map(|s| s.id.clone()).collect();
        let filtered: Vec<StoreView> = nearby_stores
            .read()
            .iter()
            .filter(|s| cf == "all" || s.chain == cf)
            .cloned()
            .collect();

        let stores_json = serde_json::to_string(&filtered).unwrap_or_else(|_| "[]".to_string());
        let saved_json = serde_json::to_string(&saved_ids).unwrap_or_else(|_| "[]".to_string());
        let js = format!(
            "if (window.onsaleMap) {{ window.onsaleMap.render('onsale-store-map', {}, {}, {}, {}, {}); }}",
            c.lat, c.lng, rad, stores_json, saved_json
        );
        let _ = document::eval(&js);
    });

    use_drop(|| {
        let _ = document::eval("if (window.onsaleMap) { window.onsaleMap.destroy(); }");
    });

    let saved_list = prefs.saved_stores.read().clone();
    let visible_nearby: Vec<StoreView> = nearby_stores
        .read()
        .iter()
        .filter(|s| chain_filter() == "all" || s.chain == chain_filter())
        .cloned()
        .collect();

    let ch_markets: Vec<_> = markets.iter().filter(|m| m.country == "CH").cloned().collect();
    let ch_online_markets: Vec<_> = ch_markets
        .iter()
        .filter(|m| delivery_info_for_market(&m.chain, &m.country).has_online_delivery)
        .cloned()
        .collect();
    let eu_markets: Vec<_> = markets.iter().filter(|m| m.country != "CH").cloned().collect();

    rsx! {
        // 1. Saved stores summary tray
        section { class: "table-card",
            div { class: "stores-header-row",
                div {
                    h2 { class: "section-title", style: "margin-bottom: 2px;",
                        "My Stores ({saved_list.len()})"
                    }
                    p { class: "muted-sub",
                        "Today's Deals filters strictly to the stores you add here — pick specific nearby branches on the map or add entire chains below."
                    }
                }
                div { class: "stores-header-actions",
                    if !saved_list.is_empty() {
                        button {
                            class: "btn",
                            onclick: move |_| prefs.clear_stores(),
                            "Clear All"
                        }
                    }
                    Link { to: Route::DealsPage {}, class: "btn btn-primary",
                        "View Matching Deals →"
                    }
                }
            }

            if saved_list.is_empty() {
                div { class: "saved-empty-hint",
                    "No stores added yet. Click pins on the map below, add all stores in a radius, or pick a quick preset like \"Add all CH chains\"."
                }
            } else {
                div { class: "saved-stores-wrap",
                    for store in saved_list.iter() {
                        {
                            let sid = store.id.clone();
                            let sid_rm = store.id.clone();
                            let is_whole = store.external_id == "*";
                            let maps_url = store.google_maps_url();
                            rsx! {
                                div { key: "{sid}", class: "saved-store-chip",
                                    span { class: format!("chain-dot {}", chain_badge_class(&store.chain)) }
                                    span { class: "saved-store-name", "{store.name}" }
                                    if !is_whole {
                                        if let Some(city) = &store.city {
                                            span { class: "saved-store-sub", "{city}" }
                                        }
                                        a {
                                            class: "saved-store-maplink",
                                            href: "{maps_url}",
                                            target: "_blank",
                                            rel: "noopener noreferrer",
                                            title: "Open in Google Maps",
                                            "Maps ↗"
                                        }
                                    }
                                    button {
                                        class: "saved-store-remove",
                                        title: "Remove store",
                                        onclick: move |_| prefs.remove_store(&sid_rm),
                                        "×"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2. Quick bulk presets & whole-chain toggles
        section { class: "table-card",
            h2 { class: "section-title", "Quick Add Whole Chains" }
            div { class: "preset-row",
                button {
                    class: "btn btn-primary",
                    onclick: {
                        let list = ch_markets.clone();
                        move |_| {
                            let entries: Vec<StoreView> = list.iter().map(whole_chain_store).collect();
                            prefs.add_stores(&entries);
                        }
                    },
                    "+ Add all CH chains ({ch_markets.len()})"
                }
                button {
                    class: "btn",
                    onclick: {
                        let list = ch_online_markets.clone();
                        move |_| {
                            let entries: Vec<StoreView> = list.iter().map(whole_chain_store).collect();
                            prefs.add_stores(&entries);
                        }
                    },
                    "+ Add all CH online-delivery ({ch_online_markets.len()})"
                }
                button {
                    class: "btn",
                    onclick: {
                        let list = eu_markets.clone();
                        move |_| {
                            let entries: Vec<StoreView> = list.iter().map(whole_chain_store).collect();
                            prefs.add_stores(&entries);
                        }
                    },
                    "+ Add all DE / AT / IT / FR ({eu_markets.len()})"
                }
                button {
                    class: "btn",
                    onclick: {
                        let list = markets.clone();
                        move |_| {
                            let entries: Vec<StoreView> = list.iter().map(whole_chain_store).collect();
                            prefs.add_stores(&entries);
                        }
                    },
                    "+ Add every market ({markets.len()})"
                }
            }

            div { class: "chips", style: "margin-top: 12px;",
                for m in markets.iter() {
                    {
                        let entry = whole_chain_store(m);
                        let is_added = prefs.is_saved(&entry.id);
                        let entry_click = entry.clone();
                        let delivery = delivery_info_for_market(&m.chain, &m.country);
                        let channel_hint = if delivery.online_only_chain {
                            "online"
                        } else if delivery.has_online_delivery {
                            "in-store + online"
                        } else {
                            "in-store"
                        };
                        rsx! {
                            button {
                                key: "{entry.id}",
                                class: if is_added { "chip active" } else { "chip" },
                                onclick: move |_| prefs.toggle_store(entry_click.clone()),
                                if is_added { "✓ " } else { "+ " }
                                "{m.display_name} ({m.active_offers}) · {channel_hint}"
                            }
                        }
                    }
                }
            }
        }

        // 3. Interactive Map + Radius Store Picker
        section { class: "table-card",
            div { class: "stores-header-row",
                div {
                    h2 { class: "section-title", style: "margin-bottom: 2px;",
                        "Pick Specific Nearby Stores on Map"
                    }
                    p { class: "muted-sub",
                        "Search your ZIP (e.g. 8001), city, address, or paste a Google Maps URL. Click any pin on the map to add/remove it, or click the map to move the search circle."
                    }
                }
            }

            form {
                class: "filter-row",
                style: "margin-top: 12px; margin-bottom: 12px;",
                onsubmit: move |e| {
                    e.prevent_default();
                    let q = search_input().trim().to_string();
                    let rad = radius_km();
                    run_search(Some(q), None, None, rad);
                },
                input {
                    class: "input search-input",
                    r#type: "text",
                    placeholder: "Swiss PLZ (8001), address, city, or paste Google Maps link...",
                    value: "{search_input}",
                    oninput: move |e| search_input.set(e.value()),
                }
                button {
                    class: "btn",
                    r#type: "button",
                    onclick: move |_| {
                        loading.set(true);
                        error_msg.set(None);
                        let rad = radius_km();
                        spawn(async move {
                            let mut eval = document::eval(
                                r#"
                                if (!navigator.geolocation) {
                                    dioxus.send({ error: "Geolocation is not supported by this browser." });
                                } else {
                                    navigator.geolocation.getCurrentPosition(
                                        (pos) => dioxus.send({ lat: pos.coords.latitude, lng: pos.coords.longitude }),
                                        (err) => dioxus.send({ error: err.message || "Location permission denied." }),
                                        { enableHighAccuracy: false, timeout: 10000 }
                                    );
                                }
                                "#,
                            );
                            if let Ok(v) = eval.recv::<serde_json::Value>().await {
                                if let (Some(lat), Some(lng)) = (
                                    v.get("lat").and_then(|x| x.as_f64()),
                                    v.get("lng").and_then(|x| x.as_f64()),
                                ) {
                                    run_search(None, Some(lat), Some(lng), rad);
                                } else {
                                    let msg = v
                                        .get("error")
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("Could not get GPS location.");
                                    error_msg.set(Some(msg.to_string()));
                                    loading.set(false);
                                }
                            } else {
                                loading.set(false);
                            }
                        });
                    },
                    "📍 Use my GPS"
                }
                button {
                    class: "btn btn-primary",
                    r#type: "submit",
                    disabled: loading(),
                    if loading() { "Searching..." } else { "Find Stores" }
                }
            }

            div { class: "filter-row", style: "margin-bottom: 14px; justify-content: space-between;",
                div { class: "chips",
                    span { class: "muted-sub", style: "margin-right: 4px;", "Radius:" }
                    for r in [1.0_f64, 2.0, 3.0, 5.0, 10.0, 15.0] {
                        button {
                            key: "{r}",
                            class: if (radius_km() - r).abs() < 0.05 { "chip active" } else { "chip" },
                            onclick: move |_| {
                                radius_km.set(r);
                                let c = center.read().clone();
                                run_search(None, Some(c.lat), Some(c.lng), r);
                            },
                            "{r:.0} km"
                        }
                    }
                }

                div { class: "chips",
                    for (code, label) in [
                        ("all", "All chains"),
                        ("migros", "Migros"),
                        ("coop", "Coop"),
                        ("denner", "Denner"),
                        ("aldi", "Aldi"),
                        ("lidl", "Lidl"),
                        ("ottos", "Otto's"),
                    ] {
                        button {
                            key: "{code}",
                            class: if chain_filter() == code { "chip active" } else { "chip" },
                            onclick: move |_| chain_filter.set(code.to_string()),
                            "{label}"
                        }
                    }
                }
            }

            if let Some(err) = error_msg() {
                div { class: "notice notice-error", "{err}" }
            }
            if !warnings.read().is_empty() {
                div { class: "muted-sub", style: "margin-bottom: 10px;",
                    "Note: {warnings.read().join(\" · \")}"
                }
            }

            div { class: "map-split",
                div { class: "map-pane",
                    div { id: "onsale-store-map", class: "leaflet-host" }
                    div { class: "map-legend",
                        span { class: "legend-item", span { class: "chain-dot chain-migros" } "Migros" }
                        span { class: "legend-item", span { class: "chain-dot chain-coop" } "Coop" }
                        span { class: "legend-item", span { class: "chain-dot chain-denner" } "Denner" }
                        span { class: "legend-item", span { class: "chain-dot chain-aldi" } "Aldi" }
                        span { class: "legend-item", span { class: "chain-dot chain-lidl" } "Lidl" }
                        span { class: "legend-item", span { class: "chain-dot chain-ottos" } "Otto's" }
                        span { class: "legend-item", style: "margin-left: auto; color: #6ee7b7;", "Green ring = added" }
                    }
                }

                div { class: "store-list-pane",
                    div { class: "store-list-header",
                        span {
                            strong { "{visible_nearby.len()}" }
                            " stores within {radius_km():.0} km of {center.read().label}"
                        }
                        if !visible_nearby.is_empty() {
                            button {
                                class: "btn",
                                style: "padding: 5px 10px; font-size: 12px;",
                                onclick: {
                                    let batch = visible_nearby.clone();
                                    move |_| prefs.add_stores(&batch)
                                },
                                "+ Add all {visible_nearby.len()} in radius"
                            }
                        }
                    }

                    if loading() && visible_nearby.is_empty() {
                        div { class: "empty-state", style: "padding: 32px 16px;",
                            "Finding nearby supermarkets..."
                        }
                    } else if visible_nearby.is_empty() {
                        div { class: "empty-state", style: "padding: 32px 16px;",
                            "No stores found in this radius. Try widening the radius or clicking another spot on the map."
                        }
                    } else {
                        div { class: "store-list-scroll",
                            for st in visible_nearby.iter() {
                                {
                                    let is_saved = prefs.is_saved(&st.id);
                                    let st_toggle = st.clone();
                                    let addr = st.address_line();
                                    let maps_url = st.google_maps_url();
                                    rsx! {
                                        div {
                                            key: "{st.id}",
                                            class: if is_saved { "store-row saved" } else { "store-row" },
                                            div { class: "store-row-main",
                                                div { class: "store-row-top",
                                                    span { class: format!("chain-dot {}", chain_badge_class(&st.chain)) }
                                                    strong { class: "store-row-name", "{st.name}" }
                                                    if let Some(d) = st.distance_km {
                                                        span { class: "store-dist", "{format_distance_km(d)}" }
                                                    }
                                                }
                                                if !addr.is_empty() {
                                                    div { class: "store-addr", "{addr}" }
                                                }
                                                div { class: "pill-list", style: "margin-top: 4px;",
                                                    if let Some(h) = &st.opening_hours {
                                                        span { class: "mini-pill", "Hours: {h}" }
                                                    }
                                                    if st.is_megastore {
                                                        span { class: "mini-pill online", "Megastore" }
                                                    }
                                                    if st.is_pickup_possible {
                                                        span { class: "mini-pill bio", "Pickup" }
                                                    }
                                                }
                                            }
                                            div { class: "store-row-actions",
                                                a {
                                                    class: "btn",
                                                    style: "padding: 5px 9px; font-size: 12px;",
                                                    href: "{maps_url}",
                                                    target: "_blank",
                                                    rel: "noopener noreferrer",
                                                    "Maps ↗"
                                                }
                                                button {
                                                    class: if is_saved { "btn btn-primary" } else { "btn" },
                                                    style: "padding: 5px 10px; font-size: 12px;",
                                                    onclick: move |_| prefs.toggle_store(st_toggle.clone()),
                                                    if is_saved { "✓ Added" } else { "+ Add" }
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
        }
    }
}
