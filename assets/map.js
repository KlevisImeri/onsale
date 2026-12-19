(function () {
  const CHAIN_COLORS = {
    migros: "#ea580c",
    coop: "#dc2626",
    denner: "#b91c1c",
    aldi: "#0284c7",
    lidl: "#1d4ed8",
    ottos: "#7c3aed",
    volgshop: "#15803d",
  };

  let map = null;
  let containerEl = null;
  let layerGroup = null;
  let lastCenterKey = null;

  function escapeHtml(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function formatDist(km) {
    if (typeof km !== "number" || !isFinite(km)) return "";
    return km < 1 ? Math.round(km * 1000) + " m" : km.toFixed(1) + " km";
  }

  function ensureMap(containerId, lat, lng) {
    const el = document.getElementById(containerId);
    if (!el || !window.L) return null;

    if (map && containerEl !== el) {
      try {
        map.remove();
      } catch (_) {}
      map = null;
      layerGroup = null;
      lastCenterKey = null;
    }

    if (!map) {
      containerEl = el;
      map = L.map(el, {
        center: [lat, lng],
        zoom: 13,
        zoomControl: true,
      });

      L.tileLayer("https://{s}.basemaps.cartocdn.com/rastertiles/voyager/{z}/{x}/{y}{r}.png", {
        attribution: "&copy; OpenStreetMap contributors &copy; CARTO",
        maxZoom: 19,
      }).addTo(map);

      layerGroup = L.layerGroup().addTo(map);

      map.on("click", function (ev) {
        if (typeof window.__onsalePickPoint === "function") {
          window.__onsalePickPoint(ev.latlng.lat, ev.latlng.lng);
        }
      });
    }

    return map;
  }

  function render(containerId, centerLat, centerLng, radiusKm, stores, savedIds) {
    if (!window.L) {
      setTimeout(function () {
        render(containerId, centerLat, centerLng, radiusKm, stores, savedIds);
      }, 150);
      return;
    }

    const m = ensureMap(containerId, centerLat, centerLng);
    if (!m || !layerGroup) return;

    layerGroup.clearLayers();

    const radiusMeters = Math.max(250, (radiusKm || 3) * 1000);
    const circle = L.circle([centerLat, centerLng], {
      radius: radiusMeters,
      color: "#10b981",
      weight: 2,
      fillColor: "#10b981",
      fillOpacity: 0.08,
      interactive: false,
    }).addTo(layerGroup);

    L.circleMarker([centerLat, centerLng], {
      radius: 6,
      color: "#ffffff",
      weight: 2,
      fillColor: "#10b981",
      fillOpacity: 1,
      interactive: false,
    }).addTo(layerGroup);

    const savedSet = new Set(savedIds || []);
    const list = Array.isArray(stores) ? stores : [];

    // Draw unsaved first, then saved on top so saved pins stay prominent.
    const ordered = list.slice().sort(function (a, b) {
      const as = savedSet.has(a.id) ? 1 : 0;
      const bs = savedSet.has(b.id) ? 1 : 0;
      return as - bs;
    });

    for (const s of ordered) {
      if (typeof s.lat !== "number" || typeof s.lng !== "number") continue;
      const isSaved = savedSet.has(s.id);
      const color = CHAIN_COLORS[s.chain] || "#475569";
      const marker = L.circleMarker([s.lat, s.lng], {
        radius: isSaved ? 10 : 7.5,
        color: isSaved ? "#10b981" : "#ffffff",
        weight: isSaved ? 3 : 2,
        fillColor: color,
        fillOpacity: 0.95,
      });

      const addr = [s.street, [s.zip, s.city].filter(Boolean).join(" ")].filter(Boolean).join(", ");
      const dist = formatDist(s.distance_km);
      const statusText = isSaved
        ? '<span style="color:#10b981;font-weight:700;">★ In My Stores (click to remove)</span>'
        : '<span style="color:#38bdf8;font-weight:600;">Click pin to add to My Stores</span>';

      marker.bindTooltip(
        '<div style="font-family:sans-serif;font-size:12px;line-height:1.35;">' +
          "<strong>" + escapeHtml(s.name) + "</strong>" +
          (dist ? " · " + escapeHtml(dist) : "") +
          (addr ? "<br/>" + escapeHtml(addr) : "") +
          "<br/>" + statusText +
        "</div>",
        { direction: "top", offset: [0, -8] }
      );

      marker.on("click", function (ev) {
        L.DomEvent.stopPropagation(ev);
        if (typeof window.__onsaleToggleStore === "function") {
          window.__onsaleToggleStore(s.id);
        }
      });

      marker.addTo(layerGroup);
    }

    const centerKey = centerLat.toFixed(4) + "," + centerLng.toFixed(4) + "," + radiusKm;
    if (lastCenterKey !== centerKey) {
      lastCenterKey = centerKey;
      try {
        m.fitBounds(circle.getBounds(), { padding: [24, 24], maxZoom: 15 });
      } catch (_) {
        m.setView([centerLat, centerLng], 13);
      }
    }

    setTimeout(function () {
      if (map) map.invalidateSize();
    }, 50);
  }

  function destroy() {
    if (map) {
      try {
        map.remove();
      } catch (_) {}
      map = null;
      containerEl = null;
      layerGroup = null;
      lastCenterKey = null;
    }
  }

  window.onsaleMap = { render: render, destroy: destroy };
})();
