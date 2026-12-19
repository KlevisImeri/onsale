use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::model::{
    CategoryStat, DashboardStats, DealFilter, DealView, DealsPage, FetchRunView, MarketSummary,
    SizeChangeView, StoreView, haversine_km,
};
use crate::server::adapters::{MarketDescriptor, ScrapedOffer};

#[derive(Clone)]
pub struct Database {
    path: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA synchronous = NORMAL;

CREATE TABLE IF NOT EXISTS markets (
    id TEXT PRIMARY KEY,
    chain TEXT NOT NULL,
    country TEXT NOT NULL,
    currency TEXT NOT NULL,
    display_name TEXT NOT NULL,
    region_code TEXT,
    website_url TEXT,
    enabled INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS fetch_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    market_id TEXT NOT NULL REFERENCES markets(id),
    started_at TEXT NOT NULL,
    finished_at TEXT,
    status TEXT NOT NULL,
    items_fetched INTEGER NOT NULL DEFAULT 0,
    offers_new INTEGER NOT NULL DEFAULT 0,
    offers_updated INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER,
    error_message TEXT
);

CREATE INDEX IF NOT EXISTS idx_fetch_runs_market_started
    ON fetch_runs(market_id, started_at DESC);

CREATE TABLE IF NOT EXISTS products (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    market_id TEXT NOT NULL REFERENCES markets(id),
    external_id TEXT NOT NULL,
    secondary_id TEXT,
    gtin TEXT,
    name TEXT NOT NULL,
    name_fr TEXT,
    name_it TEXT,
    subtitle TEXT,
    description TEXT,
    brand TEXT,
    category_root TEXT,
    category_path TEXT,
    category_code TEXT,
    size_raw TEXT,
    size_value REAL,
    size_unit TEXT,
    base_quantity_g_or_ml REAL,
    multipack_count INTEGER,
    origin TEXT,
    image_url TEXT,
    product_url TEXT,
    labels TEXT,
    tags TEXT,
    is_organic INTEGER NOT NULL DEFAULT 0,
    is_vegan INTEGER NOT NULL DEFAULT 0,
    is_vegetarian INTEGER NOT NULL DEFAULT 0,
    is_gluten_free INTEGER NOT NULL DEFAULT 0,
    is_lactose_free INTEGER NOT NULL DEFAULT 0,
    is_regional INTEGER NOT NULL DEFAULT 0,
    is_alcohol INTEGER NOT NULL DEFAULT 0,
    age_restriction INTEGER,
    is_variable_weight INTEGER NOT NULL DEFAULT 0,
    is_online_only INTEGER NOT NULL DEFAULT 0,
    is_in_store INTEGER NOT NULL DEFAULT 1,
    is_purchasable INTEGER NOT NULL DEFAULT 1,
    stock_status TEXT,
    average_rating REAL,
    rating_count INTEGER,
    energy_class TEXT,
    bottle_deposit REAL,
    allergens TEXT,
    energy_kcal REAL,
    energy_kj REAL,
    fat_g REAL,
    saturated_fat_g REAL,
    carbs_g REAL,
    sugar_g REAL,
    fiber_g REAL,
    protein_g REAL,
    salt_g REAL,
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    UNIQUE(market_id, external_id)
);

CREATE INDEX IF NOT EXISTS idx_products_market ON products(market_id);
CREATE INDEX IF NOT EXISTS idx_products_gtin ON products(gtin) WHERE gtin IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_products_category_root ON products(category_root);

CREATE TABLE IF NOT EXISTS offers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    product_id INTEGER NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    market_id TEXT NOT NULL REFERENCES markets(id),
    offer_fingerprint TEXT NOT NULL UNIQUE,
    campaign_id TEXT,
    campaign_title TEXT,
    price REAL NOT NULL,
    regular_price REAL,
    currency TEXT NOT NULL,
    discount_amount REAL,
    discount_pct REAL,
    unit_price REAL,
    unit_price_base TEXT,
    unit_price_raw TEXT,
    promo_type TEXT,
    promo_badge TEXT,
    promo_description TEXT,
    min_quantity INTEGER,
    max_quantity INTEGER,
    valid_from TEXT,
    valid_to TEXT,
    valid_text TEXT,
    is_active INTEGER NOT NULL DEFAULT 1,
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    last_run_id INTEGER REFERENCES fetch_runs(id),
    times_seen INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_offers_active_discount
    ON offers(is_active, discount_pct DESC, price ASC);
CREATE INDEX IF NOT EXISTS idx_offers_market_active
    ON offers(market_id, is_active);
CREATE INDEX IF NOT EXISTS idx_offers_product
    ON offers(product_id, first_seen_at DESC);

CREATE TABLE IF NOT EXISTS product_size_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    product_id INTEGER NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    old_size_raw TEXT,
    new_size_raw TEXT,
    old_base_qty REAL,
    new_base_qty REAL,
    detected_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS stores (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    market_id TEXT NOT NULL REFERENCES markets(id),
    external_id TEXT NOT NULL,
    name TEXT NOT NULL,
    street TEXT,
    zip TEXT,
    city TEXT,
    lat REAL,
    lng REAL,
    mon_hours TEXT,
    tue_hours TEXT,
    wed_hours TEXT,
    thu_hours TEXT,
    fri_hours TEXT,
    sat_hours TEXT,
    sun_hours TEXT,
    opening_hours TEXT,
    is_megastore INTEGER NOT NULL DEFAULT 0,
    is_pickup_possible INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT,
    UNIQUE(market_id, external_id)
);

CREATE INDEX IF NOT EXISTS idx_stores_market_coords
    ON stores(market_id, lat, lng);

CREATE VIRTUAL TABLE IF NOT EXISTS products_fts USING fts5(
    name,
    name_fr,
    name_it,
    brand,
    category_path,
    description,
    labels,
    tags,
    content='products',
    content_rowid='id'
);

CREATE TRIGGER IF NOT EXISTS products_ai AFTER INSERT ON products BEGIN
    INSERT INTO products_fts(rowid, name, name_fr, name_it, brand, category_path, description, labels, tags)
    VALUES (new.id, new.name, new.name_fr, new.name_it, new.brand, new.category_path, new.description, new.labels, new.tags);
END;

CREATE TRIGGER IF NOT EXISTS products_ad AFTER DELETE ON products BEGIN
    INSERT INTO products_fts(products_fts, rowid, name, name_fr, name_it, brand, category_path, description, labels, tags)
    VALUES ('delete', old.id, old.name, old.name_fr, old.name_it, old.brand, old.category_path, old.description, old.labels, old.tags);
END;

CREATE TRIGGER IF NOT EXISTS products_au AFTER UPDATE ON products BEGIN
    INSERT INTO products_fts(products_fts, rowid, name, name_fr, name_it, brand, category_path, description, labels, tags)
    VALUES ('delete', old.id, old.name, old.name_fr, old.name_it, old.brand, old.category_path, old.description, old.labels, old.tags);
    INSERT INTO products_fts(rowid, name, name_fr, name_it, brand, category_path, description, labels, tags)
    VALUES (new.id, new.name, new.name_fr, new.name_it, new.brand, new.category_path, new.description, new.labels, new.tags);
END;
"#;

#[derive(Debug, Default)]
pub struct PersistSummary {
    pub items_fetched: usize,
    pub offers_new: usize,
    pub offers_updated: usize,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating db parent dir {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("opening sqlite db {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.execute_batch(SCHEMA_SQL)
            .context("initializing sqlite schema")?;
        migrate_stores_columns(&conn)?;
        Ok(Self {
            path: path.to_path_buf(),
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA_SQL)?;
        migrate_stores_columns(&conn)?;
        Ok(Self {
            path: PathBuf::from(":memory:"),
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn db_size_bytes(&self) -> u64 {
        std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0)
    }

    pub fn upsert_markets(&self, markets: &[MarketDescriptor]) -> Result<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "INSERT INTO markets (id, chain, country, currency, display_name, region_code, website_url, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                chain = excluded.chain,
                country = excluded.country,
                currency = excluded.currency,
                display_name = excluded.display_name,
                region_code = excluded.region_code,
                website_url = excluded.website_url,
                enabled = excluded.enabled",
        )?;
        for m in markets {
            stmt.execute(params![
                m.id,
                m.chain,
                m.country,
                m.currency,
                m.display_name,
                m.region_code,
                m.website_url,
                if m.enabled { 1 } else { 0 },
            ])?;
        }
        Ok(())
    }

    pub fn start_fetch_run(&self, market_id: &str) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO fetch_runs (market_id, started_at, status) VALUES (?1, ?2, 'running')",
            params![market_id, now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn finish_fetch_run(
        &self,
        run_id: i64,
        status: &str,
        summary: &PersistSummary,
        duration_ms: i64,
        error_message: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE fetch_runs
             SET finished_at = ?1,
                 status = ?2,
                 items_fetched = ?3,
                 offers_new = ?4,
                 offers_updated = ?5,
                 duration_ms = ?6,
                 error_message = ?7
             WHERE id = ?8",
            params![
                now,
                status,
                summary.items_fetched as i64,
                summary.offers_new as i64,
                summary.offers_updated as i64,
                duration_ms,
                error_message,
                run_id,
            ],
        )?;
        Ok(())
    }

    pub fn persist_market_offers(
        &self,
        market_id: &str,
        run_id: i64,
        offers: &[ScrapedOffer],
    ) -> Result<PersistSummary> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        // Mark previously active offers for this market as inactive; active ones seen in
        // this run will be flipped back to 1 so expired offers stay in history forever.
        tx.execute(
            "UPDATE offers SET is_active = 0 WHERE market_id = ?1 AND is_active = 1",
            params![market_id],
        )?;

        let mut summary = PersistSummary {
            items_fetched: offers.len(),
            offers_new: 0,
            offers_updated: 0,
        };

        for item in offers {
            if item.external_id.trim().is_empty() || item.name.trim().is_empty() {
                continue;
            }

            // Check previous product size for shrinkflation tracking.
            let prev: Option<(i64, Option<String>, Option<f64>)> = tx
                .query_row(
                    "SELECT id, size_raw, base_quantity_g_or_ml FROM products WHERE market_id = ?1 AND external_id = ?2",
                    params![market_id, item.external_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;

            let product_id: i64 = if let Some((existing_id, old_size_raw, old_base_qty)) = prev {
                if let (Some(old_q), Some(new_q)) = (old_base_qty, item.base_quantity_g_or_ml)
                    && (old_q - new_q).abs() > 0.5
                {
                    tx.execute(
                        "INSERT INTO product_size_history (product_id, old_size_raw, new_size_raw, old_base_qty, new_base_qty, detected_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            existing_id,
                            old_size_raw,
                            item.size_raw,
                            old_q,
                            new_q,
                            now,
                        ],
                    )?;
                }

                tx.execute(
                    "UPDATE products SET
                        secondary_id = COALESCE(?1, secondary_id),
                        gtin = COALESCE(?2, gtin),
                        name = ?3,
                        name_fr = COALESCE(?4, name_fr),
                        name_it = COALESCE(?5, name_it),
                        subtitle = COALESCE(?6, subtitle),
                        description = COALESCE(?7, description),
                        brand = COALESCE(?8, brand),
                        category_root = COALESCE(?9, category_root),
                        category_path = COALESCE(?10, category_path),
                        category_code = COALESCE(?11, category_code),
                        size_raw = COALESCE(?12, size_raw),
                        size_value = COALESCE(?13, size_value),
                        size_unit = COALESCE(?14, size_unit),
                        base_quantity_g_or_ml = COALESCE(?15, base_quantity_g_or_ml),
                        multipack_count = COALESCE(?16, multipack_count),
                        origin = COALESCE(?17, origin),
                        image_url = COALESCE(?18, image_url),
                        product_url = COALESCE(?19, product_url),
                        labels = COALESCE(?20, labels),
                        tags = COALESCE(?21, tags),
                        is_organic = ?22,
                        is_vegan = ?23,
                        is_vegetarian = ?24,
                        is_gluten_free = ?25,
                        is_lactose_free = ?26,
                        is_regional = ?27,
                        is_alcohol = ?28,
                        age_restriction = COALESCE(?29, age_restriction),
                        is_variable_weight = ?30,
                        is_online_only = ?31,
                        is_in_store = ?32,
                        is_purchasable = ?33,
                        stock_status = COALESCE(?34, stock_status),
                        average_rating = COALESCE(?35, average_rating),
                        rating_count = COALESCE(?36, rating_count),
                        energy_class = COALESCE(?37, energy_class),
                        bottle_deposit = COALESCE(?38, bottle_deposit),
                        allergens = COALESCE(?39, allergens),
                        energy_kcal = COALESCE(?40, energy_kcal),
                        energy_kj = COALESCE(?41, energy_kj),
                        fat_g = COALESCE(?42, fat_g),
                        saturated_fat_g = COALESCE(?43, saturated_fat_g),
                        carbs_g = COALESCE(?44, carbs_g),
                        sugar_g = COALESCE(?45, sugar_g),
                        fiber_g = COALESCE(?46, fiber_g),
                        protein_g = COALESCE(?47, protein_g),
                        salt_g = COALESCE(?48, salt_g),
                        last_seen_at = ?49
                     WHERE id = ?50",
                    params![
                        item.secondary_id,
                        item.gtin,
                        item.name,
                        item.name_fr,
                        item.name_it,
                        item.subtitle,
                        item.description,
                        item.brand,
                        item.category_root,
                        item.category_path,
                        item.category_code,
                        item.size_raw,
                        item.size_value,
                        item.size_unit,
                        item.base_quantity_g_or_ml,
                        item.multipack_count,
                        item.origin,
                        item.image_url,
                        item.product_url,
                        item.labels,
                        item.tags,
                        bool_i64(item.is_organic),
                        bool_i64(item.is_vegan),
                        bool_i64(item.is_vegetarian),
                        bool_i64(item.is_gluten_free),
                        bool_i64(item.is_lactose_free),
                        bool_i64(item.is_regional),
                        bool_i64(item.is_alcohol),
                        item.age_restriction,
                        bool_i64(item.is_variable_weight),
                        bool_i64(item.is_online_only),
                        bool_i64(item.is_in_store),
                        bool_i64(item.is_purchasable),
                        item.stock_status,
                        item.average_rating,
                        item.rating_count,
                        item.energy_class,
                        item.bottle_deposit,
                        item.allergens,
                        item.energy_kcal,
                        item.energy_kj,
                        item.fat_g,
                        item.saturated_fat_g,
                        item.carbs_g,
                        item.sugar_g,
                        item.fiber_g,
                        item.protein_g,
                        item.salt_g,
                        now,
                        existing_id,
                    ],
                )?;
                existing_id
            } else {
                tx.execute(
                    "INSERT INTO products (
                        market_id, external_id, secondary_id, gtin, name, name_fr, name_it,
                        subtitle, description, brand, category_root, category_path, category_code,
                        size_raw, size_value, size_unit, base_quantity_g_or_ml, multipack_count,
                        origin, image_url, product_url, labels, tags,
                        is_organic, is_vegan, is_vegetarian, is_gluten_free, is_lactose_free,
                        is_regional, is_alcohol, age_restriction, is_variable_weight,
                        is_online_only, is_in_store, is_purchasable, stock_status,
                        average_rating, rating_count, energy_class, bottle_deposit, allergens,
                        energy_kcal, energy_kj, fat_g, saturated_fat_g, carbs_g, sugar_g,
                        fiber_g, protein_g, salt_g, first_seen_at, last_seen_at
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                        ?8, ?9, ?10, ?11, ?12, ?13,
                        ?14, ?15, ?16, ?17, ?18,
                        ?19, ?20, ?21, ?22, ?23,
                        ?24, ?25, ?26, ?27, ?28,
                        ?29, ?30, ?31, ?32,
                        ?33, ?34, ?35, ?36,
                        ?37, ?38, ?39, ?40, ?41,
                        ?42, ?43, ?44, ?45, ?46, ?47,
                        ?48, ?49, ?50, ?51, ?52
                    )",
                    params![
                        market_id,
                        item.external_id,
                        item.secondary_id,
                        item.gtin,
                        item.name,
                        item.name_fr,
                        item.name_it,
                        item.subtitle,
                        item.description,
                        item.brand,
                        item.category_root,
                        item.category_path,
                        item.category_code,
                        item.size_raw,
                        item.size_value,
                        item.size_unit,
                        item.base_quantity_g_or_ml,
                        item.multipack_count,
                        item.origin,
                        item.image_url,
                        item.product_url,
                        item.labels,
                        item.tags,
                        bool_i64(item.is_organic),
                        bool_i64(item.is_vegan),
                        bool_i64(item.is_vegetarian),
                        bool_i64(item.is_gluten_free),
                        bool_i64(item.is_lactose_free),
                        bool_i64(item.is_regional),
                        bool_i64(item.is_alcohol),
                        item.age_restriction,
                        bool_i64(item.is_variable_weight),
                        bool_i64(item.is_online_only),
                        bool_i64(item.is_in_store),
                        bool_i64(item.is_purchasable),
                        item.stock_status,
                        item.average_rating,
                        item.rating_count,
                        item.energy_class,
                        item.bottle_deposit,
                        item.allergens,
                        item.energy_kcal,
                        item.energy_kj,
                        item.fat_g,
                        item.saturated_fat_g,
                        item.carbs_g,
                        item.sugar_g,
                        item.fiber_g,
                        item.protein_g,
                        item.salt_g,
                        now,
                        now,
                    ],
                )?;
                tx.last_insert_rowid()
            };

            let price_cents = (item.price * 100.0).round() as i64;
            let reg_cents = item
                .regular_price
                .map(|r| (r * 100.0).round() as i64)
                .unwrap_or(-1);
            let fingerprint = format!(
                "{}|{}|{}|{}|{}|{}",
                product_id,
                price_cents,
                reg_cents,
                item.valid_from.as_deref().unwrap_or(""),
                item.valid_to.as_deref().unwrap_or(""),
                item.promo_badge.as_deref().unwrap_or(""),
            );

            let discount_amount = item
                .regular_price
                .filter(|r| *r > item.price)
                .map(|r| ((r - item.price) * 100.0).round() / 100.0);

            let discount_pct = item.discount_pct.or_else(|| {
                item.regular_price
                    .filter(|r| *r > item.price && *r > 0.0)
                    .map(|r| (((r - item.price) / r) * 1000.0).round() / 10.0)
            });

            let existing_offer: Option<i64> = tx
                .query_row(
                    "SELECT id FROM offers WHERE offer_fingerprint = ?1",
                    params![fingerprint],
                    |r| r.get(0),
                )
                .optional()?;

            if let Some(offer_id) = existing_offer {
                tx.execute(
                    "UPDATE offers SET
                        campaign_id = COALESCE(?1, campaign_id),
                        campaign_title = COALESCE(?2, campaign_title),
                        discount_amount = COALESCE(?3, discount_amount),
                        discount_pct = COALESCE(?4, discount_pct),
                        unit_price = COALESCE(?5, unit_price),
                        unit_price_base = COALESCE(?6, unit_price_base),
                        unit_price_raw = COALESCE(?7, unit_price_raw),
                        promo_type = COALESCE(?8, promo_type),
                        promo_description = COALESCE(?9, promo_description),
                        min_quantity = COALESCE(?10, min_quantity),
                        max_quantity = COALESCE(?11, max_quantity),
                        valid_text = COALESCE(?12, valid_text),
                        is_active = 1,
                        last_seen_at = ?13,
                        last_run_id = ?14,
                        times_seen = times_seen + 1
                     WHERE id = ?15",
                    params![
                        item.campaign_id,
                        item.campaign_title,
                        discount_amount,
                        discount_pct,
                        item.unit_price,
                        item.unit_price_base,
                        item.unit_price_raw,
                        item.promo_type,
                        item.promo_description,
                        item.min_quantity,
                        item.max_quantity,
                        item.valid_text,
                        now,
                        run_id,
                        offer_id,
                    ],
                )?;
                summary.offers_updated += 1;
            } else {
                tx.execute(
                    "INSERT INTO offers (
                        product_id, market_id, offer_fingerprint, campaign_id, campaign_title,
                        price, regular_price, currency, discount_amount, discount_pct,
                        unit_price, unit_price_base, unit_price_raw,
                        promo_type, promo_badge, promo_description,
                        min_quantity, max_quantity, valid_from, valid_to, valid_text,
                        is_active, first_seen_at, last_seen_at, last_run_id, times_seen
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5,
                        ?6, ?7, ?8, ?9, ?10,
                        ?11, ?12, ?13,
                        ?14, ?15, ?16,
                        ?17, ?18, ?19, ?20, ?21,
                        1, ?22, ?23, ?24, 1
                    )",
                    params![
                        product_id,
                        market_id,
                        fingerprint,
                        item.campaign_id,
                        item.campaign_title,
                        item.price,
                        item.regular_price,
                        item.currency,
                        discount_amount,
                        discount_pct,
                        item.unit_price,
                        item.unit_price_base,
                        item.unit_price_raw,
                        item.promo_type,
                        item.promo_badge,
                        item.promo_description,
                        item.min_quantity,
                        item.max_quantity,
                        item.valid_from,
                        item.valid_to,
                        item.valid_text,
                        now,
                        now,
                        run_id,
                    ],
                )?;
                summary.offers_new += 1;
            }
        }

        tx.commit()?;
        Ok(summary)
    }

    pub fn active_offer_count(&self) -> Result<i64> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let count: i64 =
            conn.query_row("SELECT COUNT(*) FROM offers WHERE is_active = 1", [], |r| {
                r.get(0)
            })?;
        Ok(count)
    }

    pub fn list_markets(&self) -> Result<Vec<MarketSummary>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT
                m.id, m.chain, m.country, m.currency, m.display_name,
                m.region_code, m.website_url, m.enabled,
                (SELECT COUNT(*) FROM offers o WHERE o.market_id = m.id AND o.is_active = 1) AS active_offers,
                (SELECT COUNT(*) FROM offers o WHERE o.market_id = m.id) AS total_offers,
                (SELECT COUNT(*) FROM products p WHERE p.market_id = m.id) AS total_products,
                (SELECT ROUND(AVG(o.discount_pct), 1) FROM offers o WHERE o.market_id = m.id AND o.is_active = 1 AND o.discount_pct > 0) AS avg_disc,
                (SELECT r.status FROM fetch_runs r WHERE r.market_id = m.id ORDER BY r.id DESC LIMIT 1) AS last_status,
                (SELECT COALESCE(r.finished_at, r.started_at) FROM fetch_runs r WHERE r.market_id = m.id ORDER BY r.id DESC LIMIT 1) AS last_fetched_at,
                (SELECT r.error_message FROM fetch_runs r WHERE r.market_id = m.id ORDER BY r.id DESC LIMIT 1) AS last_error
             FROM markets m
             ORDER BY m.country ASC, m.display_name ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MarketSummary {
                id: r.get(0)?,
                chain: r.get(1)?,
                country: r.get(2)?,
                currency: r.get(3)?,
                display_name: r.get(4)?,
                region_code: r.get(5)?,
                website_url: r.get(6)?,
                enabled: r.get::<_, i64>(7)? != 0,
                active_offers: r.get(8)?,
                total_offers: r.get(9)?,
                total_products: r.get(10)?,
                avg_discount_pct: r.get(11)?,
                last_status: r.get(12)?,
                last_fetched_at: r.get(13)?,
                last_error: r.get(14)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_fetch_runs(&self, limit: i64) -> Result<Vec<FetchRunView>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT r.id, r.market_id, m.chain, m.country, r.started_at, r.finished_at,
                    r.status, r.items_fetched, r.offers_new, r.offers_updated,
                    r.duration_ms, r.error_message
             FROM fetch_runs r
             JOIN markets m ON m.id = r.market_id
             ORDER BY r.id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 200)], |r| {
            Ok(FetchRunView {
                id: r.get(0)?,
                market_id: r.get(1)?,
                chain: r.get(2)?,
                country: r.get(3)?,
                started_at: r.get(4)?,
                finished_at: r.get(5)?,
                status: r.get(6)?,
                items_fetched: r.get(7)?,
                offers_new: r.get(8)?,
                offers_updated: r.get(9)?,
                duration_ms: r.get(10)?,
                error_message: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn dashboard_stats(
        &self,
        sync_in_progress: bool,
        next_sync_interval_hours: u64,
    ) -> Result<DashboardStats> {
        let conn = self.conn.lock().expect("db mutex poisoned");

        let active_offers: i64 =
            conn.query_row("SELECT COUNT(*) FROM offers WHERE is_active = 1", [], |r| {
                r.get(0)
            })?;
        let active_discounted_offers: i64 = conn.query_row(
            "SELECT COUNT(*) FROM offers WHERE is_active = 1 AND discount_pct > 0",
            [],
            |r| r.get(0),
        )?;
        let total_historical_offers: i64 =
            conn.query_row("SELECT COUNT(*) FROM offers", [], |r| r.get(0))?;
        let total_products: i64 =
            conn.query_row("SELECT COUNT(*) FROM products", [], |r| r.get(0))?;
        let total_fetch_runs: i64 =
            conn.query_row("SELECT COUNT(*) FROM fetch_runs", [], |r| r.get(0))?;
        let active_markets: i64 = conn.query_row(
            "SELECT COUNT(DISTINCT market_id) FROM offers WHERE is_active = 1",
            [],
            |r| r.get(0),
        )?;
        let last_sync_at: Option<String> = conn
            .query_row(
                "SELECT MAX(finished_at) FROM fetch_runs WHERE status IN ('ok', 'partial')",
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let mut cstmt =
            conn.prepare("SELECT DISTINCT country FROM markets WHERE enabled = 1 ORDER BY country")?;
        let countries: Vec<String> = cstmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut cat_stmt = conn.prepare(
            "SELECT COALESCE(NULLIF(p.category_root, ''), 'Other') AS cat,
                    COUNT(*) AS cnt,
                    ROUND(AVG(CASE WHEN o.discount_pct > 0 THEN o.discount_pct END), 1),
                    MIN(o.price)
             FROM offers o
             JOIN products p ON p.id = o.product_id
             WHERE o.is_active = 1
             GROUP BY cat
             ORDER BY cnt DESC
             LIMIT 16",
        )?;
        let top_categories = cat_stmt
            .query_map([], |r| {
                Ok(CategoryStat {
                    category: r.get(0)?,
                    active_offers: r.get(1)?,
                    avg_discount_pct: r.get(2)?,
                    min_price: r.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut sz_stmt = conn.prepare(
            "SELECT h.id, p.market_id, p.name, p.brand, h.old_size_raw, h.new_size_raw,
                    h.old_base_qty, h.new_base_qty, h.detected_at
             FROM product_size_history h
             JOIN products p ON p.id = h.product_id
             ORDER BY h.id DESC
             LIMIT 25",
        )?;
        let size_changes = sz_stmt
            .query_map([], |r| {
                Ok(SizeChangeView {
                    id: r.get(0)?,
                    market_id: r.get(1)?,
                    product_name: r.get(2)?,
                    brand: r.get(3)?,
                    old_size_raw: r.get(4)?,
                    new_size_raw: r.get(5)?,
                    old_base_qty: r.get(6)?,
                    new_base_qty: r.get(7)?,
                    detected_at: r.get(8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(DashboardStats {
            active_offers,
            active_discounted_offers,
            total_historical_offers,
            total_products,
            total_fetch_runs,
            active_markets,
            countries,
            db_size_bytes: self.db_size_bytes(),
            sync_in_progress,
            last_sync_at,
            next_sync_interval_hours,
            top_categories,
            size_changes,
        })
    }

    pub fn query_deals(&self, filter: &DealFilter) -> Result<DealsPage> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let limit = filter.limit.unwrap_or(60).clamp(1, 250);
        let offset = filter.offset.unwrap_or(0).max(0);

        let mut conditions: Vec<String> = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();

        if !filter.include_expired.unwrap_or(false) {
            conditions.push("o.is_active = 1".to_string());
        }

        if let Some(country) = filter
            .country
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        {
            conditions.push("m.country = ?".to_string());
            values.push(rusqlite::types::Value::Text(country.to_uppercase()));
        }

        if let Some(market_id) = filter
            .market_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        {
            conditions.push("o.market_id = ?".to_string());
            values.push(rusqlite::types::Value::Text(market_id.to_lowercase()));
        } else if let Some(raw_ids) = filter
            .market_ids
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let ids: Vec<String> = raw_ids
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
            if !ids.is_empty() {
                let placeholders = vec!["?"; ids.len()].join(", ");
                conditions.push(format!("o.market_id IN ({placeholders})"));
                for id in ids {
                    values.push(rusqlite::types::Value::Text(id));
                }
            }
        }

        if let Some(channel) = filter
            .channel
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        {
            match channel.to_ascii_lowercase().as_str() {
                "in_store" => {
                    conditions.push("p.is_in_store = 1 AND p.is_online_only = 0".to_string());
                }
                "online" => {
                    conditions.push(
                        "(p.is_online_only = 1 OR m.id IN ('ch:migros', 'ch:coop', 'ch:aldi', 'ch:ottos', 'ch:volgshop'))"
                            .to_string(),
                    );
                }
                "online_only" => {
                    conditions.push("p.is_online_only = 1".to_string());
                }
                _ => {}
            }
        }

        if let Some(category) = filter
            .category
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        {
            conditions.push("(p.category_root = ? OR p.category_path LIKE ?)".to_string());
            values.push(rusqlite::types::Value::Text(category.to_string()));
            values.push(rusqlite::types::Value::Text(format!("%{category}%")));
        }

        if let Some(tag) = filter
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        {
            match tag.to_lowercase().as_str() {
                "organic" | "bio" => conditions.push("p.is_organic = 1".to_string()),
                "vegan" => conditions.push("p.is_vegan = 1".to_string()),
                "vegetarian" => conditions.push("p.is_vegetarian = 1".to_string()),
                "gluten-free" => conditions.push("p.is_gluten_free = 1".to_string()),
                "lactose-free" => conditions.push("p.is_lactose_free = 1".to_string()),
                "regional" => conditions.push("p.is_regional = 1".to_string()),
                other => {
                    conditions.push("p.tags LIKE ?".to_string());
                    values.push(rusqlite::types::Value::Text(format!("%{other}%")));
                }
            }
        }

        if filter.only_discounted.unwrap_or(false) {
            conditions.push("o.discount_pct IS NOT NULL AND o.discount_pct > 0".to_string());
        }

        if let Some(min_disc) = filter.min_discount_pct.filter(|d| *d > 0.0) {
            conditions.push("o.discount_pct >= ?".to_string());
            values.push(rusqlite::types::Value::Real(min_disc));
        }

        if let Some(max_price) = filter.max_price.filter(|p| *p > 0.0) {
            conditions.push("o.price <= ?".to_string());
            values.push(rusqlite::types::Value::Real(max_price));
        }

        if filter.hide_alcohol.unwrap_or(false) {
            conditions.push("p.is_alcohol = 0".to_string());
        }

        if let Some(raw_q) = filter.query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let fts_tokens: Vec<String> = raw_q
                .split_whitespace()
                .map(|tok| {
                    let clean: String = tok
                        .chars()
                        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
                        .collect();
                    clean
                })
                .filter(|t| !t.is_empty())
                .map(|t| format!("\"{t}\"*"))
                .collect();

            if !fts_tokens.is_empty() {
                conditions.push(
                    "p.id IN (SELECT rowid FROM products_fts WHERE products_fts MATCH ?)"
                        .to_string(),
                );
                values.push(rusqlite::types::Value::Text(fts_tokens.join(" AND ")));
            }
        }

        let where_sql = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };

        let order_sql = match filter.sort.as_deref().unwrap_or("discount_desc") {
            "price_asc" => "ORDER BY o.price ASC, COALESCE(o.discount_pct, 0) DESC",
            "price_desc" => "ORDER BY o.price DESC",
            "unit_price_asc" => {
                "ORDER BY CASE WHEN o.unit_price IS NULL THEN 1 ELSE 0 END, o.unit_price ASC, o.price ASC"
            }
            "savings_desc" => {
                "ORDER BY COALESCE(o.discount_amount, 0) DESC, COALESCE(o.discount_pct, 0) DESC"
            }
            "newest" => "ORDER BY o.first_seen_at DESC, COALESCE(o.discount_pct, 0) DESC",
            "ending_soon" => {
                "ORDER BY CASE WHEN o.valid_to IS NULL THEN 1 ELSE 0 END, o.valid_to ASC, COALESCE(o.discount_pct, 0) DESC"
            }
            _ => "ORDER BY COALESCE(o.discount_pct, 0) DESC, COALESCE(o.discount_amount, 0) DESC, o.price ASC",
        };

        let count_sql = format!(
            "SELECT COUNT(*)
             FROM offers o
             JOIN products p ON p.id = o.product_id
             JOIN markets m ON m.id = o.market_id
             {where_sql}"
        );
        let total: i64 = conn.query_row(&count_sql, params_from_iter(values.iter()), |r| r.get(0))?;

        let select_sql = format!(
            "SELECT
                o.id, o.product_id, o.market_id, m.chain, m.country, m.display_name,
                p.external_id, p.secondary_id, p.gtin, p.name, p.subtitle, p.description, p.brand,
                p.category_root, p.category_path, p.size_raw, p.base_quantity_g_or_ml,
                p.multipack_count, p.origin, p.image_url, p.product_url, p.labels, p.tags,
                p.is_organic, p.is_vegan, p.is_vegetarian, p.is_gluten_free, p.is_lactose_free,
                p.is_regional, p.is_alcohol, p.is_online_only, p.is_in_store, p.average_rating,
                p.energy_kcal, p.protein_g,
                o.price, o.regular_price, o.currency, o.discount_amount, o.discount_pct,
                o.unit_price, o.unit_price_base, o.unit_price_raw,
                o.promo_type, o.promo_badge, o.promo_description, o.campaign_title,
                o.valid_from, o.valid_to, o.valid_text,
                o.is_active, o.first_seen_at, o.last_seen_at, o.times_seen
             FROM offers o
             JOIN products p ON p.id = o.product_id
             JOIN markets m ON m.id = o.market_id
             {where_sql}
             {order_sql}
             LIMIT ? OFFSET ?"
        );

        let mut query_vals = values;
        query_vals.push(rusqlite::types::Value::Integer(limit));
        query_vals.push(rusqlite::types::Value::Integer(offset));

        let mut stmt = conn.prepare(&select_sql)?;
        let rows = stmt.query_map(params_from_iter(query_vals.iter()), map_deal_row)?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }

        Ok(DealsPage {
            items,
            total,
            limit,
            offset,
        })
    }

    pub fn get_deal_by_offer_id(&self, offer_id: i64) -> Result<Option<DealView>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let deal = conn
            .query_row(
                "SELECT
                    o.id, o.product_id, o.market_id, m.chain, m.country, m.display_name,
                    p.external_id, p.secondary_id, p.gtin, p.name, p.subtitle, p.description, p.brand,
                    p.category_root, p.category_path, p.size_raw, p.base_quantity_g_or_ml,
                    p.multipack_count, p.origin, p.image_url, p.product_url, p.labels, p.tags,
                    p.is_organic, p.is_vegan, p.is_vegetarian, p.is_gluten_free, p.is_lactose_free,
                    p.is_regional, p.is_alcohol, p.is_online_only, p.is_in_store, p.average_rating,
                    p.energy_kcal, p.protein_g,
                    o.price, o.regular_price, o.currency, o.discount_amount, o.discount_pct,
                    o.unit_price, o.unit_price_base, o.unit_price_raw,
                    o.promo_type, o.promo_badge, o.promo_description, o.campaign_title,
                    o.valid_from, o.valid_to, o.valid_text,
                    o.is_active, o.first_seen_at, o.last_seen_at, o.times_seen
                 FROM offers o
                 JOIN products p ON p.id = o.product_id
                 JOIN markets m ON m.id = o.market_id
                 WHERE o.id = ?1",
                params![offer_id],
                map_deal_row,
            )
            .optional()?;
        Ok(deal)
    }

    pub fn upsert_stores(&self, stores: &[StoreView]) -> Result<usize> {
        if stores.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        let mut upserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO stores (
                    market_id, external_id, name, street, zip, city, lat, lng,
                    opening_hours, is_megastore, is_pickup_possible, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(market_id, external_id) DO UPDATE SET
                    name = excluded.name,
                    street = COALESCE(excluded.street, stores.street),
                    zip = COALESCE(excluded.zip, stores.zip),
                    city = COALESCE(excluded.city, stores.city),
                    lat = excluded.lat,
                    lng = excluded.lng,
                    opening_hours = COALESCE(excluded.opening_hours, stores.opening_hours),
                    is_megastore = excluded.is_megastore,
                    is_pickup_possible = excluded.is_pickup_possible,
                    updated_at = excluded.updated_at",
            )?;
            for s in stores {
                if s.external_id.trim().is_empty() || s.name.trim().is_empty() {
                    continue;
                }
                stmt.execute(params![
                    s.market_id,
                    s.external_id,
                    s.name,
                    s.street,
                    s.zip,
                    s.city,
                    s.lat,
                    s.lng,
                    s.opening_hours,
                    bool_i64(s.is_megastore),
                    bool_i64(s.is_pickup_possible),
                    now,
                ])?;
                upserted += 1;
            }
        }
        tx.commit()?;
        Ok(upserted)
    }

    pub fn store_count_for_market(&self, market_id: &str) -> Result<i64> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM stores WHERE market_id = ?1",
            params![market_id],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    pub fn query_stores_near(
        &self,
        lat: f64,
        lng: f64,
        radius_km: f64,
        market_id: Option<&str>,
    ) -> Result<Vec<StoreView>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        // Rough bounding box first to avoid scanning distant stores, then exact haversine.
        let lat_delta = (radius_km / 111.0).max(0.01) * 1.2;
        let lng_delta = (radius_km / (111.0 * lat.to_radians().cos().abs().max(0.2))).max(0.01) * 1.2;

        let (sql, vals): (&str, Vec<rusqlite::types::Value>) = if let Some(mid) = market_id {
            (
                "SELECT s.market_id, m.chain, m.country, m.display_name, s.external_id, s.name,
                        s.street, s.zip, s.city, s.lat, s.lng, s.opening_hours,
                        s.is_megastore, s.is_pickup_possible
                 FROM stores s
                 JOIN markets m ON m.id = s.market_id
                 WHERE s.market_id = ?1
                   AND s.lat BETWEEN ?2 AND ?3
                   AND s.lng BETWEEN ?4 AND ?5",
                vec![
                    rusqlite::types::Value::Text(mid.to_lowercase()),
                    rusqlite::types::Value::Real(lat - lat_delta),
                    rusqlite::types::Value::Real(lat + lat_delta),
                    rusqlite::types::Value::Real(lng - lng_delta),
                    rusqlite::types::Value::Real(lng + lng_delta),
                ],
            )
        } else {
            (
                "SELECT s.market_id, m.chain, m.country, m.display_name, s.external_id, s.name,
                        s.street, s.zip, s.city, s.lat, s.lng, s.opening_hours,
                        s.is_megastore, s.is_pickup_possible
                 FROM stores s
                 JOIN markets m ON m.id = s.market_id
                 WHERE s.lat BETWEEN ?1 AND ?2
                   AND s.lng BETWEEN ?3 AND ?4",
                vec![
                    rusqlite::types::Value::Real(lat - lat_delta),
                    rusqlite::types::Value::Real(lat + lat_delta),
                    rusqlite::types::Value::Real(lng - lng_delta),
                    rusqlite::types::Value::Real(lng + lng_delta),
                ],
            )
        };

        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params_from_iter(vals.iter()), |r| {
            let mid: String = r.get(0)?;
            let ext_id: String = r.get(4)?;
            let slat: f64 = r.get::<_, Option<f64>>(9)?.unwrap_or(0.0);
            let slng: f64 = r.get::<_, Option<f64>>(10)?.unwrap_or(0.0);
            Ok(StoreView {
                id: StoreView::composite_id(&mid, &ext_id),
                market_id: mid,
                chain: r.get(1)?,
                country: r.get(2)?,
                market_name: r.get(3)?,
                external_id: ext_id,
                name: r.get(5)?,
                street: r.get(6)?,
                zip: r.get(7)?,
                city: r.get(8)?,
                lat: slat,
                lng: slng,
                distance_km: None,
                opening_hours: r.get(11)?,
                is_megastore: r.get::<_, i64>(12)? != 0,
                is_pickup_possible: r.get::<_, i64>(13)? != 0,
            })
        })?;

        let mut out = Vec::new();
        for row in rows {
            let mut s = row?;
            let dist = haversine_km(lat, lng, s.lat, s.lng);
            if dist <= radius_km {
                s.distance_km = Some((dist * 100.0).round() / 100.0);
                out.push(s);
            }
        }
        out.sort_by(|a, b| {
            a.distance_km
                .unwrap_or(f64::MAX)
                .total_cmp(&b.distance_km.unwrap_or(f64::MAX))
        });
        Ok(out)
    }

    pub fn get_stores_by_ids(&self, composite_ids: &[String]) -> Result<Vec<StoreView>> {
        if composite_ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT s.market_id, m.chain, m.country, m.display_name, s.external_id, s.name,
                    s.street, s.zip, s.city, s.lat, s.lng, s.opening_hours,
                    s.is_megastore, s.is_pickup_possible
             FROM stores s
             JOIN markets m ON m.id = s.market_id
             WHERE s.market_id = ?1 AND s.external_id = ?2",
        )?;
        let mut out = Vec::new();
        for cid in composite_ids {
            if let Some((mid, ext)) = cid.split_once("::")
                && let Some(store) = stmt
                    .query_row(params![mid, ext], |r| {
                        let m_id: String = r.get(0)?;
                        let e_id: String = r.get(4)?;
                        Ok(StoreView {
                            id: StoreView::composite_id(&m_id, &e_id),
                            market_id: m_id,
                            chain: r.get(1)?,
                            country: r.get(2)?,
                            market_name: r.get(3)?,
                            external_id: e_id,
                            name: r.get(5)?,
                            street: r.get(6)?,
                            zip: r.get(7)?,
                            city: r.get(8)?,
                            lat: r.get::<_, Option<f64>>(9)?.unwrap_or(0.0),
                            lng: r.get::<_, Option<f64>>(10)?.unwrap_or(0.0),
                            distance_km: None,
                            opening_hours: r.get(11)?,
                            is_megastore: r.get::<_, i64>(12)? != 0,
                            is_pickup_possible: r.get::<_, i64>(13)? != 0,
                        })
                    })
                    .optional()?
            {
                out.push(store);
            }
        }
        Ok(out)
    }
}

fn map_deal_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DealView> {
    Ok(DealView {
        offer_id: r.get(0)?,
        product_id: r.get(1)?,
        market_id: r.get(2)?,
        chain: r.get(3)?,
        country: r.get(4)?,
        market_name: r.get(5)?,
        external_id: r.get(6)?,
        secondary_id: r.get(7)?,
        gtin: r.get(8)?,
        name: r.get(9)?,
        subtitle: r.get(10)?,
        description: r.get(11)?,
        brand: r.get(12)?,
        category_root: r.get(13)?,
        category_path: r.get(14)?,
        size_raw: r.get(15)?,
        base_quantity_g_or_ml: r.get(16)?,
        multipack_count: r.get(17)?,
        origin: r.get(18)?,
        image_url: r.get(19)?,
        product_url: r.get(20)?,
        labels: r.get(21)?,
        tags: r.get(22)?,
        is_organic: r.get::<_, i64>(23)? != 0,
        is_vegan: r.get::<_, i64>(24)? != 0,
        is_vegetarian: r.get::<_, i64>(25)? != 0,
        is_gluten_free: r.get::<_, i64>(26)? != 0,
        is_lactose_free: r.get::<_, i64>(27)? != 0,
        is_regional: r.get::<_, i64>(28)? != 0,
        is_alcohol: r.get::<_, i64>(29)? != 0,
        is_online_only: r.get::<_, i64>(30)? != 0,
        is_in_store: r.get::<_, i64>(31)? != 0,
        average_rating: r.get(32)?,
        energy_kcal: r.get(33)?,
        protein_g: r.get(34)?,
        price: r.get(35)?,
        regular_price: r.get(36)?,
        currency: r.get(37)?,
        discount_amount: r.get(38)?,
        discount_pct: r.get(39)?,
        unit_price: r.get(40)?,
        unit_price_base: r.get(41)?,
        unit_price_raw: r.get(42)?,
        promo_type: r.get(43)?,
        promo_badge: r.get(44)?,
        promo_description: r.get(45)?,
        campaign_title: r.get(46)?,
        valid_from: r.get(47)?,
        valid_to: r.get(48)?,
        valid_text: r.get(49)?,
        is_active: r.get::<_, i64>(50)? != 0,
        first_seen_at: r.get(51)?,
        last_seen_at: r.get(52)?,
        times_seen: r.get(53)?,
    })
}

fn migrate_stores_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(stores)")?;
    let existing: std::collections::HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    let migrations = [
        ("opening_hours", "ALTER TABLE stores ADD COLUMN opening_hours TEXT"),
        ("is_megastore", "ALTER TABLE stores ADD COLUMN is_megastore INTEGER NOT NULL DEFAULT 0"),
        ("is_pickup_possible", "ALTER TABLE stores ADD COLUMN is_pickup_possible INTEGER NOT NULL DEFAULT 0"),
        ("updated_at", "ALTER TABLE stores ADD COLUMN updated_at TEXT"),
    ];
    for (col, sql) in migrations {
        if !existing.contains(col) {
            conn.execute(sql, [])?;
        }
    }
    Ok(())
}

fn bool_i64(b: bool) -> i64 {
    if b { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn market(id: &str, chain: &str, country: &str, currency: &str, name: &str) -> MarketDescriptor {
        MarketDescriptor {
            id: id.to_string(),
            chain: chain.to_string(),
            country: country.to_string(),
            currency: currency.to_string(),
            display_name: name.to_string(),
            region_code: Some(country.to_string()),
            website_url: None,
            enabled: true,
        }
    }

    fn seed_multi_market_db() -> Database {
        let db = Database::open_in_memory().unwrap();
        db.upsert_markets(&[
            market("ch:migros", "migros", "CH", "CHF", "Migros (CH)"),
            market("ch:coop", "coop", "CH", "CHF", "Coop (CH)"),
            market("de:lidl", "lidl", "DE", "EUR", "Lidl (DE)"),
        ])
        .unwrap();

        let r1 = db.start_fetch_run("ch:migros").unwrap();
        let s1 = db
            .persist_market_offers(
                "ch:migros",
                r1,
                &[
                    ScrapedOffer {
                        external_id: "m1".into(),
                        name: "Bio Pouletbrust".into(),
                        brand: Some("Migros Bio".into()),
                        category_root: Some("Fleisch".into()),
                        category_path: Some("Fleisch > Geflügel".into()),
                        size_raw: Some("500 g".into()),
                        size_value: Some(500.0),
                        size_unit: Some("g".into()),
                        base_quantity_g_or_ml: Some(500.0),
                        is_organic: true,
                        is_in_store: true,
                        is_purchasable: true,
                        price: 12.00,
                        regular_price: Some(20.00),
                        currency: "CHF".into(),
                        unit_price: Some(24.0),
                        unit_price_base: Some("kg".into()),
                        valid_to: Some("2026-12-18".into()),
                        ..Default::default()
                    },
                    ScrapedOffer {
                        external_id: "m2".into(),
                        name: "Rotwein Rioja Reserva".into(),
                        brand: Some("Bodega".into()),
                        category_root: Some("Wein".into()),
                        is_alcohol: true,
                        is_in_store: true,
                        is_purchasable: true,
                        price: 9.00,
                        regular_price: Some(18.00),
                        currency: "CHF".into(),
                        valid_to: Some("2026-12-16".into()),
                        ..Default::default()
                    },
                ],
            )
            .unwrap();
        db.finish_fetch_run(r1, "ok", &s1, 120, None).unwrap();

        let r2 = db.start_fetch_run("ch:coop").unwrap();
        let s2 = db
            .persist_market_offers(
                "ch:coop",
                r2,
                &[ScrapedOffer {
                    external_id: "c1".into(),
                    name: "Vegan Tofu Natur".into(),
                    name_fr: Some("Tofu Nature Végétalien".into()),
                    brand: Some("Karma".into()),
                    category_root: Some("Tofu & Vegi".into()),
                    is_vegan: true,
                    is_vegetarian: true,
                    is_gluten_free: true,
                    is_in_store: true,
                    is_purchasable: true,
                    price: 2.50,
                    regular_price: Some(3.10),
                    currency: "CHF".into(),
                    unit_price: Some(10.0),
                    unit_price_base: Some("kg".into()),
                    valid_to: Some("2026-12-20".into()),
                    ..Default::default()
                }],
            )
            .unwrap();
        db.finish_fetch_run(r2, "ok", &s2, 95, None).unwrap();

        let r3 = db.start_fetch_run("de:lidl").unwrap();
        let s3 = db
            .persist_market_offers(
                "de:lidl",
                r3,
                &[ScrapedOffer {
                    external_id: "d1".into(),
                    name: "Rispentomaten".into(),
                    category_root: Some("Gemüse".into()),
                    is_in_store: true,
                    is_purchasable: true,
                    price: 1.49,
                    regular_price: None,
                    currency: "EUR".into(),
                    unit_price: Some(2.98),
                    unit_price_base: Some("kg".into()),
                    ..Default::default()
                }],
            )
            .unwrap();
        db.finish_fetch_run(r3, "ok", &s3, 80, None).unwrap();

        db
    }

    #[test]
    fn persists_history_fts_dedup_and_shrinkflation() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_markets(&[market("ch:migros", "migros", "CH", "CHF", "Migros (CH)")])
            .unwrap();

        let run1 = db.start_fetch_run("ch:migros").unwrap();
        let offer1 = ScrapedOffer {
            external_id: "1001".to_string(),
            name: "Bio Pouletbrust".to_string(),
            brand: Some("Migros Bio".to_string()),
            category_root: Some("Fleisch".to_string()),
            size_raw: Some("500 g".to_string()),
            size_value: Some(500.0),
            size_unit: Some("g".to_string()),
            base_quantity_g_or_ml: Some(500.0),
            is_organic: true,
            is_in_store: true,
            is_purchasable: true,
            price: 12.50,
            regular_price: Some(18.00),
            currency: "CHF".to_string(),
            valid_to: Some("2026-12-16".to_string()),
            ..Default::default()
        };
        let s1 = db
            .persist_market_offers("ch:migros", run1, &[offer1.clone()])
            .unwrap();
        assert_eq!(s1.offers_new, 1);
        assert_eq!(s1.offers_updated, 0);

        // Re-running identical offer updates times_seen instead of duplicating
        let run1b = db.start_fetch_run("ch:migros").unwrap();
        let s1b = db
            .persist_market_offers("ch:migros", run1b, &[offer1.clone()])
            .unwrap();
        assert_eq!(s1b.offers_new, 0);
        assert_eq!(s1b.offers_updated, 1);

        let after_dedup = db.query_deals(&DealFilter::default()).unwrap();
        assert_eq!(after_dedup.total, 1);
        assert_eq!(after_dedup.items[0].times_seen, 2);

        // Third run: same product shrinks to 450g and price changes -> old offer archived, shrinkflation logged!
        let run2 = db.start_fetch_run("ch:migros").unwrap();
        let mut offer2 = offer1;
        offer2.size_raw = Some("450 g".to_string());
        offer2.size_value = Some(450.0);
        offer2.base_quantity_g_or_ml = Some(450.0);
        offer2.price = 13.00;
        let s2 = db
            .persist_market_offers("ch:migros", run2, &[offer2])
            .unwrap();
        assert_eq!(s2.offers_new, 1);

        let active = db
            .query_deals(&DealFilter {
                query: Some("poulet".to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(active.total, 1);
        assert!((active.items[0].price - 13.0).abs() < 0.01);

        let with_expired = db
            .query_deals(&DealFilter {
                include_expired: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(with_expired.total, 2);

        let stats = db.dashboard_stats(false, 12).unwrap();
        assert_eq!(stats.active_offers, 1);
        assert_eq!(stats.total_historical_offers, 2);
        assert_eq!(stats.size_changes.len(), 1);
        assert_eq!(stats.size_changes[0].old_size_raw.as_deref(), Some("500 g"));
        assert_eq!(stats.size_changes[0].new_size_raw.as_deref(), Some("450 g"));
    }

    #[test]
    fn filters_by_country_market_tag_discount_alcohol_and_price() {
        let db = seed_multi_market_db();

        let ch = db
            .query_deals(&DealFilter {
                country: Some("CH".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(ch.total, 3);

        let ch_no_alc = db
            .query_deals(&DealFilter {
                country: Some("CH".into()),
                hide_alcohol: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(ch_no_alc.total, 2);

        let vegan = db
            .query_deals(&DealFilter {
                tag: Some("vegan".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(vegan.total, 1);
        assert_eq!(vegan.items[0].external_id, "c1");

        let big_disc = db
            .query_deals(&DealFilter {
                min_discount_pct: Some(45.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(big_disc.total, 1);
        assert_eq!(big_disc.items[0].external_id, "m2");

        let only_disc = db
            .query_deals(&DealFilter {
                only_discounted: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(only_disc.total, 3); // de:lidl has no regular_price so excluded

        let cheap = db
            .query_deals(&DealFilter {
                max_price: Some(3.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(cheap.total, 2);
    }

    #[test]
    fn fts5_handles_multilingual_and_punctuation_safely() {
        let db = seed_multi_market_db();

        // Matches French title stored in name_fr
        let fr = db
            .query_deals(&DealFilter {
                query: Some("Végétalien".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(fr.total, 1);
        assert_eq!(fr.items[0].external_id, "c1");

        // Punctuation / FTS operator characters must not throw SQLite syntax errors
        let safe = db
            .query_deals(&DealFilter {
                query: Some("Bio (Poulet) \"AND\" OR : * !".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(safe.total, 0);
    }

    #[test]
    fn sorts_and_paginates_properly() {
        let db = seed_multi_market_db();

        let by_price = db
            .query_deals(&DealFilter {
                sort: Some("price_asc".into()),
                ..Default::default()
            })
            .unwrap();
        let prices: Vec<f64> = by_price.items.iter().map(|d| d.price).collect();
        assert_eq!(prices, vec![1.49, 2.50, 9.00, 12.00]);

        let by_unit = db
            .query_deals(&DealFilter {
                sort: Some("unit_price_asc".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_unit.items[0].external_id, "d1"); // 2.98/kg
        assert_eq!(by_unit.items[1].external_id, "c1"); // 10.00/kg
        assert_eq!(by_unit.items[2].external_id, "m1"); // 24.00/kg

        let page2 = db
            .query_deals(&DealFilter {
                sort: Some("price_asc".into()),
                limit: Some(2),
                offset: Some(2),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page2.total, 4);
        assert_eq!(page2.items.len(), 2);
        assert_eq!(page2.items[0].price, 9.00);
    }

    #[test]
    fn lists_markets_runs_and_disk_reopen_idempotently() {
        let tmp = std::env::temp_dir().join(format!(
            "onsale-unit-{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        {
            let db = Database::open(&tmp).unwrap();
            db.upsert_markets(&[market("ch:coop", "coop", "CH", "CHF", "Coop (CH)")])
                .unwrap();
            let rid = db.start_fetch_run("ch:coop").unwrap();
            db.finish_fetch_run(
                rid,
                "error",
                &PersistSummary::default(),
                42,
                Some("timeout"),
            )
            .unwrap();
        }

        let db2 = Database::open(&tmp).unwrap();
        let markets = db2.list_markets().unwrap();
        assert_eq!(markets.len(), 1);
        assert_eq!(markets[0].last_status.as_deref(), Some("error"));
        assert_eq!(markets[0].last_error.as_deref(), Some("timeout"));

        let runs = db2.list_fetch_runs(10).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].duration_ms, Some(42));

        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(tmp.with_extension("db-wal"));
        let _ = std::fs::remove_file(tmp.with_extension("db-shm"));
    }

    #[test]
    fn filters_by_market_ids_and_purchase_channel() {
        let db = seed_multi_market_db();

        // Add an online-only Coop deal to verify channel filtering.
        let run = db.start_fetch_run("ch:coop").unwrap();
        let mut online_item = ScrapedOffer {
            external_id: "c_online".into(),
            name: "Coop Online Kaffee".into(),
            is_online_only: true,
            is_in_store: false,
            is_purchasable: true,
            price: 14.90,
            regular_price: Some(19.90),
            currency: "CHF".into(),
            ..Default::default()
        };
        online_item.secondary_id = Some("sec-online".into());
        db.persist_market_offers("ch:coop", run, &[online_item]).unwrap();

        // Multi-market My Stores filter: only ch:migros (2 items) and de:lidl (1 item) = 3 total.
        let mine = db
            .query_deals(&DealFilter {
                market_ids: Some("ch:migros, de:lidl".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(mine.total, 3);
        assert!(
            mine.items
                .iter()
                .all(|d| d.market_id == "ch:migros" || d.market_id == "de:lidl")
        );

        // Channel: online_only returns only c_online.
        let online_only = db
            .query_deals(&DealFilter {
                channel: Some("online_only".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(online_only.total, 1);
        assert_eq!(online_only.items[0].external_id, "c_online");

        // Channel: in_store excludes online_only items.
        let in_store = db
            .query_deals(&DealFilter {
                channel: Some("in_store".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(in_store.items.iter().all(|d| !d.is_online_only && d.is_in_store));

        // Channel: online includes online-delivery chains (Migros, Coop) + online_only items,
        // and excludes in-store-only Denner & Lidl DE in-store.
        let can_buy_online = db
            .query_deals(&DealFilter {
                channel: Some("online".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(
            can_buy_online
                .items
                .iter()
                .all(|d| d.market_id == "ch:migros" || d.market_id == "ch:coop")
        );

        // get_deal_by_offer_id loads secondary_id and is_in_store.
        let fetched = db
            .get_deal_by_offer_id(online_only.items[0].offer_id)
            .unwrap()
            .unwrap();
        assert_eq!(fetched.secondary_id.as_deref(), Some("sec-online"));
        assert!(!fetched.is_in_store);
    }

    #[test]
    fn upserts_and_queries_nearby_stores_and_by_ids() {
        let db = seed_multi_market_db();
        let stores = vec![
            StoreView {
                id: StoreView::composite_id("ch:migros", "0150202"),
                market_id: "ch:migros".into(),
                chain: "migros".into(),
                country: "CH".into(),
                market_name: "Migros (CH)".into(),
                external_id: "0150202".into(),
                name: "Migros Zürich - City".into(),
                street: Some("Löwenstrasse 31-35".into()),
                zip: Some("8001".into()),
                city: Some("Zürich".into()),
                lat: 47.375286,
                lng: 8.536137,
                distance_km: None,
                opening_hours: Some("09:00–20:00".into()),
                is_megastore: false,
                is_pickup_possible: false,
            },
            StoreView {
                id: StoreView::composite_id("ch:coop", "1905"),
                market_id: "ch:coop".into(),
                chain: "coop".into(),
                country: "CH".into(),
                market_name: "Coop (CH)".into(),
                external_id: "1905".into(),
                name: "Coop Bahnhofbrücke".into(),
                street: Some("Bahnhofbrücke 1".into()),
                zip: Some("8001".into()),
                city: Some("Zürich".into()),
                lat: 47.376709,
                lng: 8.542133,
                distance_km: None,
                opening_hours: Some("06:00 - 22:00".into()),
                is_megastore: false,
                is_pickup_possible: true,
            },
            StoreView {
                id: StoreView::composite_id("ch:coop", "9999"),
                market_id: "ch:coop".into(),
                chain: "coop".into(),
                country: "CH".into(),
                market_name: "Coop (CH)".into(),
                external_id: "9999".into(),
                name: "Coop Basel".into(),
                street: Some("Freie Strasse 1".into()),
                zip: Some("4001".into()),
                city: Some("Basel".into()),
                lat: 47.5596,
                lng: 7.5886,
                distance_km: None,
                opening_hours: None,
                is_megastore: true,
                is_pickup_possible: true,
            },
        ];

        assert_eq!(db.upsert_stores(&stores).unwrap(), 3);
        assert_eq!(db.store_count_for_market("ch:coop").unwrap(), 2);

        // Query within 2 km of Zurich HB: finds Bahnhofbrücke first (~40 m), then City (~460 m), excludes Basel.
        let near = db.query_stores_near(47.3769, 8.5417, 2.0, None).unwrap();
        assert_eq!(near.len(), 2);
        assert_eq!(near[0].external_id, "1905");
        assert_eq!(near[1].external_id, "0150202");

        // Filter to ch:migros only.
        let migros_only = db
            .query_stores_near(47.3769, 8.5417, 2.0, Some("ch:migros"))
            .unwrap();
        assert_eq!(migros_only.len(), 1);
        assert_eq!(migros_only[0].name, "Migros Zürich - City");

        // Lookup by composite IDs (ignores "*" whole-chain placeholders safely).
        let by_ids = db
            .get_stores_by_ids(&[
                "ch:migros::0150202".into(),
                "ch:coop::*".into(),
                "ch:coop::9999".into(),
            ])
            .unwrap();
        assert_eq!(by_ids.len(), 2);
        assert!(by_ids.iter().any(|s| s.external_id == "9999" && s.is_megastore));
    }
}

