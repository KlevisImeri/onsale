use std::collections::BTreeSet;
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate, Utc};
use regex::Regex;

#[derive(Debug, Clone)]
pub struct ParsedSize {
    pub value: f64,
    pub unit: String,
    pub base_quantity_g_or_ml: Option<f64>,
    pub multipack_count: Option<i64>,
}

pub fn parse_size(text: &str) -> Option<ParsedSize> {
    static MULTIPACK_RX: OnceLock<Regex> = OnceLock::new();
    static SINGLE_RX: OnceLock<Regex> = OnceLock::new();

    let mp_rx = MULTIPACK_RX.get_or_init(|| {
        Regex::new(r"(?i)(\d+)\s*[x×]\s*(\d+(?:[.,]\d+)?)\s*(kg|g|ml|cl|dl|l)\b").unwrap()
    });
    let s_rx = SINGLE_RX.get_or_init(|| {
        Regex::new(r"(?i)(\d+(?:[.,]\d+)?)\s*(kg|g|ml|cl|dl|l|er|stk|stück|st\.?|pcs?)\b").unwrap()
    });

    if let Some(caps) = mp_rx.captures(text) {
        let count: i64 = caps.get(1)?.as_str().parse().ok()?;
        let single_val: f64 = caps.get(2)?.as_str().replace(',', ".").parse().ok()?;
        let unit_raw = caps.get(3)?.as_str().to_lowercase();
        if count > 0 && single_val > 0.0 {
            let (norm_val, norm_unit, base) = normalize_unit(single_val * count as f64, &unit_raw)?;
            return Some(ParsedSize {
                value: norm_val,
                unit: norm_unit,
                base_quantity_g_or_ml: base,
                multipack_count: if count > 1 { Some(count) } else { None },
            });
        }
    }

    if let Some(caps) = s_rx.captures(text) {
        let val: f64 = caps.get(1)?.as_str().replace(',', ".").parse().ok()?;
        let unit_raw = caps.get(2)?.as_str().to_lowercase();
        if val > 0.0 {
            let (norm_val, norm_unit, base) = normalize_unit(val, &unit_raw)?;
            return Some(ParsedSize {
                value: norm_val,
                unit: norm_unit,
                base_quantity_g_or_ml: base,
                multipack_count: None,
            });
        }
    }

    None
}

fn normalize_unit(val: f64, unit_raw: &str) -> Option<(f64, String, Option<f64>)> {
    match unit_raw {
        "g" => Some((val, "g".to_string(), Some(val))),
        "kg" => Some((val, "kg".to_string(), Some(val * 1000.0))),
        "ml" => Some((val, "ml".to_string(), Some(val))),
        "cl" => Some((val * 10.0, "ml".to_string(), Some(val * 10.0))),
        "dl" => Some((val * 100.0, "ml".to_string(), Some(val * 100.0))),
        "l" => Some((val, "l".to_string(), Some(val * 1000.0))),
        "er" | "stk" | "stück" | "st" | "st." | "pc" | "pcs" => {
            Some((val, "piece".to_string(), None))
        }
        _ => None,
    }
}

pub fn compute_unit_price(price: f64, size: &ParsedSize) -> Option<(f64, String)> {
    if price <= 0.0 || size.value <= 0.0 {
        return None;
    }
    let (val, base) = match size.unit.as_str() {
        "g" => (price / (size.value / 1000.0), "kg"),
        "kg" => (price / size.value, "kg"),
        "ml" => (price / (size.value / 1000.0), "l"),
        "l" => (price / size.value, "l"),
        "piece" => (price / size.value, "piece"),
        _ => return None,
    };
    if val.is_finite() && val > 0.0 {
        Some(((val * 100.0).round() / 100.0, base.to_string()))
    } else {
        None
    }
}

/// Parse a currency price from display text such as `"CHF 4.95"`, `"4,95 €"`, `"statt 12.50"`.
pub fn parse_price_from_text(text: &str) -> Option<f64> {
    static PRICE_RX: OnceLock<Regex> = OnceLock::new();
    let rx = PRICE_RX.get_or_init(|| Regex::new(r"(\d+(?:[.,]\d{1,2})?)").unwrap());
    let caps = rx.captures(text)?;
    let v: f64 = caps.get(1)?.as_str().replace(',', ".").parse().ok()?;
    if v.is_finite() && v > 0.0 {
        Some(v)
    } else {
        None
    }
}

/// Parse a percentage like `"-42%"`, `"25%"`, `"33.5 %"` into positive f64 (42.0).
pub fn parse_percent_from_text(text: &str) -> Option<f64> {
    static PCT_RX: OnceLock<Regex> = OnceLock::new();
    let rx = PCT_RX.get_or_init(|| Regex::new(r"-?\s*(\d+(?:[.,]\d+)?)\s*%").unwrap());
    let caps = rx.captures(text)?;
    let v: f64 = caps.get(1)?.as_str().replace(',', ".").parse().ok()?;
    if v.is_finite() && v > 0.0 && v <= 100.0 {
        Some(v)
    } else {
        None
    }
}

/// Parse unit price text like `"CHF 1.60/100 g"`, `"0.59/100g"`, `"100g=3,75"`, `"12.50/kg"`.
pub fn parse_unit_price_text(text: &str) -> Option<(f64, String)> {
    static PER100_EQ: OnceLock<Regex> = OnceLock::new();
    static SLASH_RX: OnceLock<Regex> = OnceLock::new();

    let eq_rx = PER100_EQ
        .get_or_init(|| Regex::new(r"(?i)100\s*(g|gr|ml)\s*=\s*(\d+(?:[.,]\d+)?)").unwrap());
    if let Some(c) = eq_rx.captures(text) {
        let unit = c.get(1)?.as_str().to_lowercase();
        let val: f64 = c.get(2)?.as_str().replace(',', ".").parse().ok()?;
        let base = if unit.starts_with('m') { "l" } else { "kg" };
        return Some((((val * 10.0) * 100.0).round() / 100.0, base.to_string()));
    }

    let sl_rx = SLASH_RX.get_or_init(|| {
        Regex::new(r"(?i)(\d+(?:[.,]\d+)?)\s*/\s*(100\s*g|100\s*ml|1?\s*kg|1?\s*l|stk|st\.?|piece)")
            .unwrap()
    });
    if let Some(c) = sl_rx.captures(text) {
        let val: f64 = c.get(1)?.as_str().replace(',', ".").parse().ok()?;
        let u = c.get(2)?.as_str().to_lowercase().replace(' ', "");
        let (norm, base) = match u.as_str() {
            "100g" => (val * 10.0, "kg"),
            "100ml" => (val * 10.0, "l"),
            "kg" | "1kg" => (val, "kg"),
            "l" | "1l" => (val, "l"),
            "stk" | "st" | "st." | "piece" => (val, "piece"),
            _ => return None,
        };
        if norm.is_finite() && norm > 0.0 {
            return Some(((norm * 100.0).round() / 100.0, base.to_string()));
        }
    }

    None
}

/// Strip HTML tags and decode common HTML entities.
pub fn clean_html(input: &str) -> String {
    static TAG_RX: OnceLock<Regex> = OnceLock::new();
    static WS_RX: OnceLock<Regex> = OnceLock::new();
    let tag_rx = TAG_RX.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    let ws_rx = WS_RX.get_or_init(|| Regex::new(r"\s+").unwrap());

    let no_tags = tag_rx.replace_all(input, " ");
    let decoded = no_tags
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");
    ws_rx.replace_all(decoded.trim(), " ").into_owned()
}

/// Parse Lidl-style date badges such as `"10.12. - 16.12."` or `"ab 14.12."` into ISO dates.
pub fn parse_eu_date_range(text: &str) -> (Option<String>, Option<String>) {
    static RANGE_RX: OnceLock<Regex> = OnceLock::new();
    static SINGLE_RX: OnceLock<Regex> = OnceLock::new();

    let today = Utc::now().date_naive();
    let year = today.year();

    let range_rx = RANGE_RX.get_or_init(|| {
        Regex::new(r"(\d{1,2})\.(\d{1,2})\.(?:(\d{2,4}))?\s*[-–]\s*(\d{1,2})\.(\d{1,2})\.(?:(\d{2,4}))?")
            .unwrap()
    });
    if let Some(c) = range_rx.captures(text) {
        let d1: u32 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let m1: u32 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let y1: i32 = c
            .get(3)
            .and_then(|m| parse_year(m.as_str()))
            .unwrap_or_else(|| infer_year(today, m1));
        let d2: u32 = c.get(4).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let m2: u32 = c.get(5).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let y2: i32 = c
            .get(6)
            .and_then(|m| parse_year(m.as_str()))
            .unwrap_or_else(|| if m2 < m1 { y1 + 1 } else { y1 });

        let start = NaiveDate::from_ymd_opt(y1, m1, d1).map(|d| d.format("%Y-%m-%d").to_string());
        let end = NaiveDate::from_ymd_opt(y2, m2, d2).map(|d| d.format("%Y-%m-%d").to_string());
        return (start, end);
    }

    let single_rx = SINGLE_RX.get_or_init(|| Regex::new(r"(\d{1,2})\.(\d{1,2})\.(\d{2,4})?").unwrap());
    if let Some(c) = single_rx.captures(text) {
        let d1: u32 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let m1: u32 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let y1: i32 = c
            .get(3)
            .and_then(|m| parse_year(m.as_str()))
            .unwrap_or(year);
        let date = NaiveDate::from_ymd_opt(y1, m1, d1).map(|d| d.format("%Y-%m-%d").to_string());
        if text.to_lowercase().contains("bis") {
            return (None, date);
        }
        return (date, None);
    }

    (None, None)
}

fn parse_year(s: &str) -> Option<i32> {
    let n: i32 = s.parse().ok()?;
    Some(if n < 100 { 2000 + n } else { n })
}

fn infer_year(today: NaiveDate, month: u32) -> i32 {
    let y = today.year();
    if today.month() == 12 && month == 1 {
        y + 1
    } else if today.month() == 1 && month == 12 {
        y - 1
    } else {
        y
    }
}

/// Derive canonical tags + dietary flags from text, labels, and booleans.
#[derive(Debug, Default)]
pub struct DerivedTags {
    pub tags_csv: Option<String>,
    pub is_organic: bool,
    pub is_vegan: bool,
    pub is_vegetarian: bool,
    pub is_gluten_free: bool,
    pub is_lactose_free: bool,
    pub is_regional: bool,
    pub is_alcohol: bool,
}

pub fn derive_tags(
    name: &str,
    brand: Option<&str>,
    category: Option<&str>,
    labels: &[String],
    explicit_vegan: bool,
    explicit_vegetarian: bool,
    explicit_gluten_free: bool,
    explicit_lactose_free: bool,
    explicit_regional: bool,
    explicit_alcohol: bool,
) -> DerivedTags {
    let mut haystack = String::with_capacity(128);
    haystack.push_str(name);
    haystack.push(' ');
    if let Some(b) = brand {
        haystack.push_str(b);
        haystack.push(' ');
    }
    if let Some(c) = category {
        haystack.push_str(c);
        haystack.push(' ');
    }
    for l in labels {
        haystack.push_str(l);
        haystack.push(' ');
    }
    let lower = haystack.to_lowercase();

    let mut set = BTreeSet::new();
    let is_organic = lower.contains("bio") || lower.contains("organic") || lower.contains("knospe") || lower.contains("demeter");
    let is_vegan = explicit_vegan || lower.contains("vegan");
    let is_vegetarian = explicit_vegetarian || is_vegan || lower.contains("vegetar");
    let is_gluten_free = explicit_gluten_free || lower.contains("glutenfrei") || lower.contains("gluten-free") || lower.contains("sans gluten");
    let is_lactose_free = explicit_lactose_free || lower.contains("laktosefrei") || lower.contains("lactose-free") || lower.contains("sans lactose");
    let is_regional = explicit_regional || lower.contains("aus der region") || lower.contains("miini region") || lower.contains("regional");
    let is_alcohol = explicit_alcohol
        || lower.contains("wein")
        || lower.contains("wine")
        || lower.contains("bier")
        || lower.contains("beer")
        || lower.contains("champagn")
        || lower.contains("prosecco")
        || lower.contains("whisky")
        || lower.contains("vodka")
        || lower.contains("gin ")
        || lower.contains("spirituosen")
        || lower.contains("likör")
        || lower.contains("aperitif");

    if is_organic {
        set.insert("organic");
    }
    if is_vegan {
        set.insert("vegan");
    }
    if is_vegetarian {
        set.insert("vegetarian");
    }
    if is_gluten_free {
        set.insert("gluten-free");
    }
    if is_lactose_free {
        set.insert("lactose-free");
    }
    if is_regional {
        set.insert("regional");
    }
    if is_alcohol {
        set.insert("alcohol");
    }
    if lower.contains("fairtrade") || lower.contains("max havelaar") {
        set.insert("fairtrade");
    }
    if lower.contains("m-budget") || lower.contains("prix garantie") || lower.contains("budget") {
        set.insert("budget");
    }
    if lower.contains("fine food") || lower.contains("sélection") || lower.contains("selection") || lower.contains("deluxe") {
        set.insert("premium");
    }
    if lower.contains("suisse") || lower.contains("swiss") || lower.contains("schweiz") || lower.contains("ip-suisse") {
        set.insert("swiss-made");
    }
    if lower.contains("ohne zucker") || lower.contains("zuckerfrei") || lower.contains("zero") {
        set.insert("sugar-free");
    }

    let tags_csv = if set.is_empty() {
        None
    } else {
        Some(set.into_iter().collect::<Vec<_>>().join(","))
    };

    DerivedTags {
        tags_csv,
        is_organic,
        is_vegan,
        is_vegetarian,
        is_gluten_free,
        is_lactose_free,
        is_regional,
        is_alcohol,
    }
}

pub fn parse_first_number(s: &str) -> Option<f64> {
    static NUM_RX: OnceLock<Regex> = OnceLock::new();
    let rx = NUM_RX.get_or_init(|| Regex::new(r"(\d+(?:[.,]\d+)?)").unwrap());
    let c = rx.captures(s)?;
    c.get(1)?.as_str().replace(',', ".").parse().ok()
}

pub fn join_non_empty(items: &[String]) -> Option<String> {
    let cleaned: Vec<&str> = items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sizes_and_multipacks() {
        let s = parse_size("500 g").unwrap();
        assert_eq!(s.unit, "g");
        assert_eq!(s.base_quantity_g_or_ml, Some(500.0));
        assert_eq!(s.multipack_count, None);

        let kg = parse_size("1,5 kg").unwrap();
        assert_eq!(kg.unit, "kg");
        assert_eq!(kg.base_quantity_g_or_ml, Some(1500.0));

        let dl = parse_size("2.5 dl").unwrap();
        assert_eq!(dl.unit, "ml");
        assert_eq!(dl.base_quantity_g_or_ml, Some(250.0));

        let mp = parse_size("6 x 33 cl").unwrap();
        assert_eq!(mp.unit, "ml");
        assert_eq!(mp.multipack_count, Some(6));
        assert!((mp.base_quantity_g_or_ml.unwrap() - 1980.0).abs() < 0.01);

        let mp_unicode = parse_size("4×125g").unwrap();
        assert_eq!(mp_unicode.multipack_count, Some(4));
        assert_eq!(mp_unicode.base_quantity_g_or_ml, Some(500.0));

        let pieces = parse_size("12er Pack").unwrap();
        assert_eq!(pieces.unit, "piece");
        assert_eq!(pieces.value, 12.0);
        assert_eq!(pieces.base_quantity_g_or_ml, None);
    }

    #[test]
    fn computes_unit_prices_accurately() {
        let g500 = parse_size("500 g").unwrap();
        assert_eq!(compute_unit_price(4.50, &g500), Some((9.0, "kg".to_string())));

        let ml250 = parse_size("250 ml").unwrap();
        assert_eq!(compute_unit_price(1.25, &ml250), Some((5.0, "l".to_string())));

        let stk6 = parse_size("6 Stk").unwrap();
        assert_eq!(compute_unit_price(3.00, &stk6), Some((0.5, "piece".to_string())));

        assert_eq!(compute_unit_price(0.0, &g500), None);
        assert_eq!(compute_unit_price(-2.0, &g500), None);
    }

    #[test]
    fn parses_prices_percents_and_unit_prices() {
        assert_eq!(parse_price_from_text("CHF 4.95"), Some(4.95));
        assert_eq!(parse_price_from_text("statt 12,80 €"), Some(12.80));
        assert_eq!(parse_price_from_text("no number"), None);

        assert_eq!(parse_percent_from_text("-42%"), Some(42.0));
        assert_eq!(parse_percent_from_text("25 %"), Some(25.0));
        assert_eq!(parse_percent_from_text("150%"), None);

        assert_eq!(
            parse_unit_price_text("CHF 1.60/100 g"),
            Some((16.0, "kg".to_string()))
        );
        assert_eq!(
            parse_unit_price_text("100g=3,75"),
            Some((37.5, "kg".to_string()))
        );
        assert_eq!(
            parse_unit_price_text("100ml=1.20"),
            Some((12.0, "l".to_string()))
        );
        assert_eq!(
            parse_unit_price_text("CHF 0.59/100g"),
            Some((5.9, "kg".to_string()))
        );
        assert_eq!(
            parse_unit_price_text("CHF 7.20/1 kg"),
            Some((7.2, "kg".to_string()))
        );
        assert_eq!(
            parse_unit_price_text("CHF 0.56/St"),
            Some((0.56, "piece".to_string()))
        );
    }

    #[test]
    fn parses_eu_date_ranges_and_single_dates() {
        let (from, to) = parse_eu_date_range("10.12.2026 - 16.12.2026");
        assert_eq!(from.as_deref(), Some("2026-12-10"));
        assert_eq!(to.as_deref(), Some("2026-12-16"));

        let (from_roll, to_roll) = parse_eu_date_range("29.12.2026 – 04.01.");
        assert_eq!(from_roll.as_deref(), Some("2026-12-29"));
        assert_eq!(to_roll.as_deref(), Some("2027-01-04"));

        let (from_ab, to_ab) = parse_eu_date_range("verfügbar ab 07.12.2026");
        assert_eq!(from_ab.as_deref(), Some("2026-12-07"));
        assert_eq!(to_ab, None);

        let (from_bis, to_bis) = parse_eu_date_range("gültig bis 20.12.2026");
        assert_eq!(from_bis, None);
        assert_eq!(to_bis.as_deref(), Some("2026-12-20"));
    }

    #[test]
    fn cleans_html_and_entities() {
        assert_eq!(
            clean_html("<em>Bio</em> &amp; <b>Frisch</b>&nbsp;&#039;26"),
            "Bio & Frisch '26"
        );
    }

    #[test]
    fn derives_dietary_and_canonical_tags() {
        let d = derive_tags(
            "Migros Bio Vegan Haferdrink Ohne Zucker",
            Some("M-Budget"),
            Some("Milchprodukte"),
            &["Bio Suisse Knospe".to_string(), "Aus der Region".to_string()],
            false,
            false,
            true,
            false,
            false,
            false,
        );
        assert!(d.is_organic);
        assert!(d.is_vegan);
        assert!(d.is_vegetarian);
        assert!(d.is_gluten_free);
        assert!(d.is_regional);
        assert!(!d.is_alcohol);
        let csv = d.tags_csv.unwrap();
        assert!(csv.contains("organic"));
        assert!(csv.contains("vegan"));
        assert!(csv.contains("budget"));
        assert!(csv.contains("sugar-free"));
        assert!(csv.contains("swiss-made"));

        let wine = derive_tags(
            "Primitivo di Manduria Rotwein",
            None,
            None,
            &[],
            false,
            false,
            false,
            false,
            false,
            false,
        );
        assert!(wine.is_alcohol);
    }
}

