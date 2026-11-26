//! Config lives in one TOML file you fill in by hand — see
//! `template()` below for exactly what each field means. If the file is
//! missing, `load()` writes the template and stops, so first run is just
//! "fill in the blanks and run again," not a wall of CLI flags to memorize.

use anyhow::{Context, Result};
use serde::Deserialize;
use solana_sdk::pubkey::Pubkey;
use std::path::{Path, PathBuf};
use std::str::FromStr;

#[derive(Debug, Clone)]
pub struct PoolConfig {
    pub address: Pubkey,
    /// None until both USD prices below are filled in with a non-zero
    /// value; with None, compounding is skipped for this pool rather than
    /// guessing at a conversion (see pipeline::CycleOutcome::PriceNotConfigured).
    pub token_value: Option<TokenValueInputs>,
}

#[derive(Debug, Clone, Copy)]
pub struct TokenValueInputs {
    pub token_x_price_usd: f64,
    pub sol_price_usd: f64,
}

#[derive(Debug, Clone)]
pub struct PriceFeedConfig {
    pub kraken_pair: String,
    pub binance_symbol: String,
    pub pyth_price_id: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub rpc_url: String,
    pub wallet: Pubkey,
    pub state_dir: PathBuf,
    pub poll_interval_secs: u64,
    pub dashboard_port: u16,
    pub price_feed: Option<PriceFeedConfig>,
    pub pools: Vec<PoolConfig>,
}

#[derive(Debug, Deserialize)]
struct RawPoolConfig {
    address: String,
    #[serde(default)]
    token_x_price_usd: f64,
    #[serde(default)]
    sol_price_usd: f64,
}

#[derive(Debug, Deserialize)]
struct RawConfig {
    rpc_url: String,
    wallet: String,
    #[serde(default = "default_state_dir")]
    state_dir: String,
    #[serde(default = "default_poll_interval")]
    poll_interval_secs: u64,
    #[serde(default = "default_dashboard_port")]
    dashboard_port: u16,
    #[serde(default)]
    kraken_pair: String,
    #[serde(default)]
    binance_symbol: String,
    #[serde(default)]
    pyth_price_id: String,
    #[serde(default)]
    pools: Vec<RawPoolConfig>,
}

fn default_state_dir() -> String {
    "./state".into()
}
fn default_poll_interval() -> u64 {
    30
}
fn default_dashboard_port() -> u16 {
    4747
}

/// The fill-in-the-blanks template written on first run.
pub fn template() -> String {
    r#"# meteora-lp-bot config — Stage A, dry-run only. Fill in the blanks
# below, then run:  meteora-lp-bot.exe --config config.toml

rpc_url = "https://api.mainnet-beta.solana.com"

# Your wallet's PUBLIC address only. This bot only ever reads your
# wallet and simulates — it never asks for or touches a private key.
wallet = "FILL_IN_YOUR_WALLET_PUBLIC_ADDRESS"

state_dir = "./state"
poll_interval_secs = 30
dashboard_port = 4747

# Optional: fill in all three to turn on the peg-deviation guard check
# (Kraken + Binance + Pyth, needs all 3 to agree). Leave all blank to
# skip it — the authority-change guard check still runs either way.
kraken_pair = ""
binance_symbol = ""
pyth_price_id = ""

# One [[pools]] block per pool you're watching (up to 2: pool 1 you join,
# pool 2 you create). Don't know which mint is "token X" for a pool? Run:
#   cargo run --example inspect_pool -- <rpc_url> <pool address>
# then look up that mint's USD price anywhere and fill it in below —
# without it, the bot still reads/guards the pool, it just skips the
# compound decision for it (can't tell if fees clear the threshold
# without knowing what they're worth).
[[pools]]
address = "FILL_IN_POOL_ADDRESS"
token_x_price_usd = 0.0
sol_price_usd = 0.0
"#
    .to_string()
}

fn parse_pool(raw: RawPoolConfig) -> Result<PoolConfig> {
    let address = Pubkey::from_str(raw.address.trim())
        .with_context(|| format!("pool address '{}' is not a valid pubkey — did you forget to fill it in?", raw.address))?;
    let token_value = if raw.token_x_price_usd > 0.0 && raw.sol_price_usd > 0.0 {
        Some(TokenValueInputs { token_x_price_usd: raw.token_x_price_usd, sol_price_usd: raw.sol_price_usd })
    } else {
        None
    };
    Ok(PoolConfig { address, token_value })
}

fn parse(raw: RawConfig) -> Result<Config> {
    let wallet = Pubkey::from_str(raw.wallet.trim())
        .with_context(|| format!("wallet '{}' is not a valid pubkey — did you forget to fill it in?", raw.wallet))?;
    if raw.pools.is_empty() {
        anyhow::bail!("config has no [[pools]] entries — add at least one with a real pool address");
    }
    let pools = raw.pools.into_iter().map(parse_pool).collect::<Result<Vec<_>>>()?;

    let price_feed = if !raw.kraken_pair.is_empty() && !raw.binance_symbol.is_empty() && !raw.pyth_price_id.is_empty() {
        Some(PriceFeedConfig { kraken_pair: raw.kraken_pair, binance_symbol: raw.binance_symbol, pyth_price_id: raw.pyth_price_id })
    } else {
        None
    };

    Ok(Config {
        rpc_url: raw.rpc_url,
        wallet,
        state_dir: PathBuf::from(raw.state_dir),
        poll_interval_secs: raw.poll_interval_secs,
        dashboard_port: raw.dashboard_port,
        price_feed,
        pools,
    })
}

/// Reads `--config <path>` (default "./config.toml") from argv directly —
/// deliberately not a clap app with a dozen flags; the file is the whole
/// interface. Writes the template and exits cleanly if the file is missing.
pub fn load() -> Config {
    let path = parse_config_flag(std::env::args().skip(1));
    load_from(&path)
}

fn parse_config_flag(mut args: impl Iterator<Item = String>) -> PathBuf {
    while let Some(arg) = args.next() {
        if arg == "--config" {
            if let Some(value) = args.next() {
                return PathBuf::from(value);
            }
        } else if let Some(value) = arg.strip_prefix("--config=") {
            return PathBuf::from(value);
        }
    }
    PathBuf::from("./config.toml")
}

fn load_from(path: &Path) -> Config {
    if !path.exists() {
        if let Err(err) = std::fs::write(path, template()) {
            eprintln!("could not write template config to {}: {err:#}", path.display());
            std::process::exit(1);
        }
        println!("No config found — wrote a template to {}.", path.display());
        println!("Open it, fill in the blanks, then run this again.");
        std::process::exit(0);
    }

    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("could not read {}: {err:#}", path.display());
            std::process::exit(1);
        }
    };
    let raw: RawConfig = match toml::from_str(&text) {
        Ok(raw) => raw,
        Err(err) => {
            eprintln!("could not parse {}: {err}", path.display());
            std::process::exit(1);
        }
    };
    match parse(raw) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("config error in {}: {err:#}", path.display());
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_filled_in_config() {
        let raw: RawConfig = toml::from_str(
            r#"
            rpc_url = "https://example.com"
            wallet = "11111111111111111111111111111111"
            [[pools]]
            address = "11111111111111111111111111111111"
            token_x_price_usd = 180.0
            sol_price_usd = 180.0
            "#,
        )
        .unwrap();
        let cfg = parse(raw).unwrap();
        assert_eq!(cfg.pools.len(), 1);
        assert!(cfg.pools[0].token_value.is_some());
        assert!(cfg.price_feed.is_none());
    }

    #[test]
    fn missing_pool_price_inputs_yield_none_not_an_error() {
        let raw: RawConfig = toml::from_str(
            r#"
            rpc_url = "https://example.com"
            wallet = "11111111111111111111111111111111"
            [[pools]]
            address = "11111111111111111111111111111111"
            "#,
        )
        .unwrap();
        let cfg = parse(raw).unwrap();
        assert!(cfg.pools[0].token_value.is_none());
    }

    #[test]
    fn placeholder_wallet_is_rejected_with_a_clear_message() {
        let raw: RawConfig = toml::from_str(
            r#"
            rpc_url = "https://example.com"
            wallet = "FILL_IN_YOUR_WALLET_PUBLIC_ADDRESS"
            [[pools]]
            address = "11111111111111111111111111111111"
            "#,
        )
        .unwrap();
        let err = parse(raw).unwrap_err();
        assert!(err.to_string().contains("fill it in"));
    }

    #[test]
    fn empty_pools_list_is_rejected() {
        let raw: RawConfig = toml::from_str(
            r#"
            rpc_url = "https://example.com"
            wallet = "11111111111111111111111111111111"
            "#,
        )
        .unwrap();
        assert!(parse(raw).is_err());
    }

    #[test]
    fn all_three_price_feed_fields_required_together() {
        let raw: RawConfig = toml::from_str(
            r#"
            rpc_url = "https://example.com"
            wallet = "11111111111111111111111111111111"
            kraken_pair = "XXMRZUSD"
            [[pools]]
            address = "11111111111111111111111111111111"
            "#,
        )
        .unwrap();
        let cfg = parse(raw).unwrap();
        assert!(cfg.price_feed.is_none());
    }

    #[test]
    fn template_parses_as_valid_toml() {
        let raw: Result<RawConfig, _> = toml::from_str(&template());
        assert!(raw.is_ok());
    }
}
