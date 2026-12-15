mod api;
mod model;
mod ui;

#[cfg(feature = "server")]
mod server;

#[cfg(not(feature = "server"))]
fn main() {
    dioxus::launch(ui::App);
}

#[cfg(feature = "server")]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use clap::{Parser, Subcommand};

    use crate::model::DealFilter;
    use crate::server::config::Config;

    #[derive(Parser)]
    #[command(
        name = "onsale",
        about = "Multi-country grocery promotions & discounts aggregator, SQLite archive, and Dioxus web service"
    )]
    struct Cli {
        #[command(subcommand)]
        command: Option<Commands>,
    }

    #[derive(Subcommand)]
    enum Commands {
        /// Run the web UI, JSON API, and built-in periodic sync scheduler (default)
        Serve,
        /// Fetch the latest offers immediately and persist them to SQLite
        Fetch {
            /// Optional filter by market id (ch:migros), chain (lidl), or country (CH)
            #[arg(long)]
            market: Option<String>,
        },
        /// Query active deals from the local SQLite database
        Deals {
            #[arg(short, long)]
            query: Option<String>,
            #[arg(long)]
            country: Option<String>,
            #[arg(long)]
            market: Option<String>,
            #[arg(long)]
            min_discount: Option<f64>,
            #[arg(long, default_value_t = 25)]
            limit: i64,
            #[arg(long)]
            json: bool,
        },
        /// Show registered markets and active/historical counts
        Markets {
            #[arg(long)]
            json: bool,
        },
        /// Show archive statistics
        Stats {
            #[arg(long)]
            json: bool,
        },
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "onsale=info,tower_http=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let config = Config::from_env();
    let state = server::init_global_state(config)?;

    match cli.command.unwrap_or(Commands::Serve) {
        Commands::Serve => {
            server::run_web_server(state).await?;
        }
        Commands::Fetch { market } => {
            state.sync.run_sync_blocking(market.as_deref()).await?;
            let markets = state.db.list_markets()?;
            for m in markets {
                if let Some(ref f) = market
                    && !m.id.eq_ignore_ascii_case(f)
                    && !m.chain.eq_ignore_ascii_case(f)
                    && !m.country.eq_ignore_ascii_case(f)
                {
                    continue;
                }
                println!(
                    "{:<14} {:<18} active={:<5} history={:<5} status={}",
                    m.id,
                    m.display_name,
                    m.active_offers,
                    m.total_offers,
                    m.last_status.as_deref().unwrap_or("n/a")
                );
            }
        }
        Commands::Deals {
            query,
            country,
            market,
            min_discount,
            limit,
            json,
        } => {
            let page = state.db.query_deals(&DealFilter {
                query,
                country,
                market_id: market,
                min_discount_pct: min_discount,
                only_discounted: Some(min_discount.is_some()),
                limit: Some(limit),
                ..Default::default()
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&page)?);
            } else {
                println!("Found {} matching deals (showing {}):", page.total, page.items.len());
                for d in page.items {
                    let disc = d
                        .discount_pct
                        .map(|p| format!("-{p:.0}%"))
                        .unwrap_or_else(|| "   ".to_string());
                    let reg = d
                        .regular_price
                        .map(|r| format!(" (was {:.2})", r))
                        .unwrap_or_default();
                    println!(
                        "[{:<10}] {:>5} {} {:>6.2}{} | {}",
                        d.market_id, disc, d.currency, d.price, reg, d.name
                    );
                }
            }
        }
        Commands::Markets { json } => {
            let markets = state.db.list_markets()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&markets)?);
            } else {
                for m in markets {
                    println!(
                        "{:<12} {:<4} {:<18} active={:<5} history={:<5} status={}",
                        m.id,
                        m.country,
                        m.display_name,
                        m.active_offers,
                        m.total_offers,
                        m.last_status.as_deref().unwrap_or("idle")
                    );
                }
            }
        }
        Commands::Stats { json } => {
            let stats = state
                .db
                .dashboard_stats(state.sync.is_running(), state.config.sync_interval_hours)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else {
                println!("Active offers:     {} ({} discounted)", stats.active_offers, stats.active_discounted_offers);
                println!("Historical offers: {}", stats.total_historical_offers);
                println!("Unique products:   {}", stats.total_products);
                println!("Fetch runs:        {}", stats.total_fetch_runs);
                println!("Active markets:    {} ({})", stats.active_markets, stats.countries.join(", "));
                println!("DB size:           {} bytes", stats.db_size_bytes);
            }
        }
    }

    Ok(())
}
