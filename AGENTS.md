# OnSale — Agent & Developer Notes

**Live site:** <https://onsale.klevis.xyz/>

Single-binary Rust + Dioxus 0.7 full-stack service that aggregates grocery promotions across multiple countries into an append-only SQLite archive with an in-process periodic scheduler, REST API, and web UI.

## Stack & Layout

- `src/main.rs` — CLI (`serve`, `fetch`, `deals`, `markets`, `stats`) on `server` feature; WASM entrypoint on `web` feature.
- `src/server/db.rs` — Typed SQLite schema (WAL + FTS5, zero raw JSON blobs): `markets`, `products`, `offers` (append-only via `is_active`), `fetch_runs`, `product_size_history` (automatic shrinkflation tracking), `stores`.
- `src/server/adapters/` — `MarketAdapter` implementations (`ch:migros`, `ch:coop`, `ch:denner`, `ch:aldi`, `ch:lidl`, `ch:ottos`, `ch:volgshop`, plus `de/at/it/fr:lidl`). Uses `reqwest` with automatic statically-linked `libcurl` (`http2` + OpenSSL) fallback on CDN 403s.
- `src/server/scheduler.rs` — Built-in periodic Tokio sync engine (default every 12h + startup sync).
- `src/server/mod.rs` — Axum REST API (`/api/health`, `/api/deals`, `/api/markets`, `/api/stats`, `/api/runs`, `/api/sync`) merged with Dioxus SSR/fullstack.
- `src/ui/` + `assets/` — Dioxus 0.7 UI (`/` Today's Deals, `/markets`, `/analytics`), `assets/style.css`, `assets/logo.svg`.
- `xtask/` — Powered by `klevis-xtask` (`v0.2.0`) for local test, Docker build, `ghcr.io` push via `gh auth token`, and SSH deploy to `sshkos0:~/onsale` (`127.0.0.1:8084`).

## Common Commands

```sh
cargo test --features server
cargo check --target wasm32-unknown-unknown --features web
cargo run --features server -- fetch
cargo xtask docker-deploy          # test, build locally, push ghcr.io, deploy sshkos0
cargo xtask docker-release patch   # version bump, :vX.Y.Z + :latest, git tag, GitHub Release, deploy
```

## Key Environment Variables

- `DATABASE_PATH` (default `data/onsale.db`, container `/data/onsale.db`)
- `IP` / `PORT` (default `0.0.0.0` / `8080`)
- `ONSALE_SYNC_INTERVAL_HOURS` (`12`), `ONSALE_SYNC_ON_START` (`true`), `ONSALE_MAX_ITEMS_PER_MARKET` (`1000`)
- `ONSALE_MARKETS` (optional comma-separated filter, e.g. `CH` or `ch:migros,ch:lidl`)
- `ONSALE_MIGROS_REGION_ID` (`2` = Zürich), `ONSALE_ALDI_SERVICE_POINT` (`E172`)
