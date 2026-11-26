mod allowlist;
mod calibration_log;
mod config;
mod dashboard;
mod dlmm;
mod discovery;
mod guard;
mod pipeline;
mod policy;
mod price;
mod solana_client;
mod spl_mint;
mod state_files;

use calibration_log::CalibrationLogger;
use pipeline::{run_cycle, PolicyParams};
use policy::CooldownTracker;
use price::{BinanceVenue, KrakenVenue, PriceVenue, PythVenue};
use solana_client::RpcFetcher;
use state_files::{stop_requested, Lock};

fn main() {
    let cfg = config::load();

    let lock = match Lock::acquire(&cfg.state_dir) {
        Ok(lock) => lock,
        Err(err) => {
            eprintln!("could not acquire lock on {}: {err:#}", cfg.state_dir.display());
            std::process::exit(1);
        }
    };

    // Ctrl-C (and SIGTERM on Unix) don't reliably run Lock's Drop impl —
    // Windows in particular skips destructors on a console control event —
    // so without this, an interrupted run leaves a stale .lock file that
    // blocks the next clean start. Remove it explicitly, then exit.
    let lock_path = lock.path().to_path_buf();
    if let Err(err) = ctrlc::set_handler(move || {
        let _ = std::fs::remove_file(&lock_path);
        std::process::exit(0);
    }) {
        eprintln!("warning: could not install Ctrl-C handler ({err}); a forced stop may leave a stale lock file");
    }

    let fetcher = RpcFetcher::new(&cfg.rpc_url);
    let logger = CalibrationLogger::new(cfg.state_dir.join("calibration.jsonl"));
    let mut cooldowns = match CooldownTracker::load(&cfg.state_dir) {
        Ok(tracker) => tracker,
        Err(err) => {
            eprintln!("failed to load cooldown state, starting fresh: {err:#}");
            CooldownTracker::default()
        }
    };

    // Policy params are deliberately conservative placeholders (see the
    // design doc's "most policy numbers are assumed" note) until the
    // calibration log has real data to replace them with.
    let params = PolicyParams {
        tx_cost_lamports: 5_000,
        daily_yield_bps: 50,
        horizon_days: 5.0,
        cooldown_hours: 24,
    };

    let kraken = KrakenVenue::default();
    let binance = BinanceVenue::default();
    let pyth = PythVenue::default();
    let price_venues: Vec<(&dyn PriceVenue, String)> = match &cfg.price_feed {
        Some(feed) => vec![
            (&kraken as &dyn PriceVenue, feed.kraken_pair.clone()),
            (&binance as &dyn PriceVenue, feed.binance_symbol.clone()),
            (&pyth as &dyn PriceVenue, feed.pyth_price_id.clone()),
        ],
        None => vec![],
    };
    if price_venues.is_empty() {
        println!("no price feed configured — guard runs authority checks only, peg-deviation check skipped");
    }

    for pool in &cfg.pools {
        if pool.token_value.is_none() {
            println!("{}: no token_x_price_usd/sol_price_usd set — compounding skipped for this pool until filled in", pool.address);
        }
    }

    if cfg.dashboard_port != 0 {
        dashboard::spawn(cfg.dashboard_port, cfg.state_dir.clone());
        println!("dashboard: http://127.0.0.1:{}", cfg.dashboard_port);
    }

    println!("meteora-lp-bot Stage A — dry-run only, no swaps, no sends");
    println!("watching {} pool(s), polling every {}s", cfg.pools.len(), cfg.poll_interval_secs);

    loop {
        if stop_requested(&cfg.state_dir) {
            println!("STOP file present — halting");
            break;
        }

        for pool in &cfg.pools {
            // A single pool's error (bad RPC response, decode failure,
            // transient network issue) never takes the whole loop down —
            // it's logged and the loop moves on to the next pool/cycle.
            let outcome = run_cycle(
                &fetcher, &price_venues, &cfg.state_dir, pool.address, cfg.wallet,
                &logger, &mut cooldowns, &params, pool.token_value,
            );
            match outcome {
                Ok(outcome) => println!("{}: {outcome:?}", pool.address),
                Err(err) => eprintln!("{}: cycle error (continuing): {err:#}", pool.address),
            }
        }

        if let Err(err) = cooldowns.save(&cfg.state_dir) {
            eprintln!("failed to persist cooldown state: {err:#}");
        }

        std::thread::sleep(std::time::Duration::from_secs(cfg.poll_interval_secs));
    }
}
