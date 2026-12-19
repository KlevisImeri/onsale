# OnSale

Multi-country grocery promotions & discounts aggregator, historical SQLite analytics database, and **Dioxus** full-stack web UI — packaged as a single Rust executable and Docker service.

## Features

- **11 live markets across 5 countries out of the box** (extensible via `MarketAdapter` trait):
  - **Switzerland (`CH`, CHF):** Migros, Coop, Denner, Aldi Suisse, Lidl, OTTO'S, Volgshop
  - **Germany (`DE`, EUR):** Lidl
  - **Austria (`AT`, EUR):** Lidl
  - **Italy (`IT`, EUR):** Lidl
  - **France (`FR`, EUR):** Lidl
- **Typed relational SQLite archive (zero raw JSON bloat):**
  - Every API field is mapped to real typed columns (`products`, `offers`, `markets`, `fetch_runs`, `product_size_history`, `stores`).
  - **Append-only offer history:** expired deals transition to `is_active = 0` rather than being deleted, preserving price history, discount cadence, and multi-week analytics.
  - **Automatic shrinkflation tracking:** whenever a tracked product's parsed grams/ml changes between runs, `product_size_history` records the before/after sizes.
  - **Full-text search (SQLite FTS5)** across product names (including multilingual titles), brands, categories, descriptions, and labels.
- **Single binary + built-in scheduler + Dioxus 0.7 UI:**
  - `onsale serve` runs the Dioxus web UI, REST JSON API (`/api/*`), and an in-process periodic Tokio sync scheduler (no cron or `systemd` timer required).
  - Also doubles as a CLI (`onsale fetch`, `onsale deals`, `onsale markets`, `onsale stats`).

## Quick Start (Docker / GHCR)

```bash
docker compose pull && docker compose up -d
# Open http://127.0.0.1:8084 (or set HOST_PORT=...)
```

Your SQLite database persists at `./data/onsale.db` and can be queried directly with `sqlite3` or any analytics tool while the service runs (WAL mode enabled).

### Local Build, Push to `ghcr.io`, and Deploy (`cargo xtask`)

Powered by [`klevis-xtask`](https://github.com/KlevisImeri/klevis-xtask) — images are built locally and pushed directly to GitHub Container Registry via `gh auth token` (no cloud CI build):

```bash
# One-time: make sure your gh CLI token includes write:packages
gh auth refresh -h github.com -s write:packages

# Test, build locally, push ghcr.io/klevisimeri/onsale:latest, and deploy to sshkos0:8084
cargo xtask docker-deploy

# Full versioned release (bump Cargo.toml, push :vX.Y.Z + :latest, git tag, GitHub Release, deploy)
cargo xtask docker-release patch
```

## Local Development

Requires Rust (edition 2024), `wasm32-unknown-unknown`, and `dx` (`dioxus-cli` `0.7.10`):

```bash
# Run unit & integration tests
cargo test --features server

# Fetch latest offers into local SQLite DB via CLI
cargo run --features server -- fetch

# Query top Swiss discounts (>= 30% off) from CLI
cargo run --features server -- deals --country CH --min-discount 30 --limit 20

# Build full-stack release bundle (server binary + WASM assets)
dx build --release --fullstack
```

## REST API

| Endpoint | Description |
|---|---|
| `GET /api/health` | Service health, active offer count, sync state, DB size |
| `GET /api/deals` | Filterable & paginated deals (`query`, `country`, `market_id`, `category`, `tag`, `min_discount_pct`, `max_price`, `only_discounted`, `hide_alcohol`, `include_expired`, `sort`, `limit`, `offset`) |
| `GET /api/markets` | Registered markets with active/historical counts and last sync status |
| `GET /api/stats` | Archive totals, category breakdown, and detected pack-size changes |
| `GET /api/runs` | Recent fetch run audit log |
| `POST /api/sync` | Trigger a background sync (`?market=ch:migros` optional) |

## Configuration

| Environment Variable | Default | Description |
|---|---|---|
| `DATABASE_PATH` | `data/onsale.db` | Path to the SQLite database file |
| `IP` / `PORT` | `0.0.0.0` / `8080` | Bind host and port |
| `ONSALE_SYNC_INTERVAL_HOURS` | `12` | Background auto-sync interval in hours |
| `ONSALE_SYNC_ON_START` | `true` | Trigger an initial sync on startup |
| `ONSALE_MAX_ITEMS_PER_MARKET` | `1000` | Max items fetched per market per run |
| `ONSALE_MARKETS` | _(all)_ | Optional comma-separated filter (e.g. `ch:migros,ch:coop,ch:lidl` or `CH`) |
| `ONSALE_MIGROS_REGION_ID` | `2` | Migros region ID (`2` = Genossenschaft Zürich) |
| `ONSALE_ALDI_SERVICE_POINT` | `E172` | Aldi Suisse service point ID |

## License

MIT License — see [LICENSE](LICENSE).
