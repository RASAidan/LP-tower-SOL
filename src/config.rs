use clap::Parser;
use solana_sdk::pubkey::Pubkey;
use std::path::PathBuf;

/// Plug-and-play: the only required inputs are an RPC URL, a read-only
/// wallet pubkey, and one or two pool addresses. Everything else about a
/// pool (mints, bin step, base fee, token programs) is read from chain.
#[derive(Parser, Debug)]
#[command(name = "meteora-lp-bot", about = "Stage A dry-run LP bot (no swaps, no sends)")]
pub struct Config {
    #[arg(long)]
    pub rpc_url: String,

    /// Pool address(es) to watch. 1 or 2 (pool 1: SOL/USDC, pool 2: XMR/HYPE
    /// once created) — nothing about either pool is configured besides its address.
    #[arg(long = "pool", required = true, num_args = 1..=2)]
    pub pools: Vec<Pubkey>,

    /// Read-only wallet pubkey. This bot never reads or asks for a private key.
    #[arg(long)]
    pub wallet: Pubkey,

    #[arg(long, default_value = "./state")]
    pub state_dir: PathBuf,

    #[arg(long, default_value = "30")]
    pub poll_interval_secs: u64,

    /// Local dashboard HTTP port. 0 disables the dashboard.
    #[arg(long, default_value = "4747")]
    pub dashboard_port: u16,

    /// Kraken pair code (e.g. "XXMRZUSD") for the fair-price feed. The fair
    /// price engine needs 3 independent votes (design doc: "at least 3
    /// fresh independent venues"), so all three of --kraken-pair,
    /// --binance-symbol and --pyth-price-id must be set together, or the
    /// peg-deviation check is skipped entirely (guard still catches
    /// authority changes either way).
    #[arg(long)]
    pub kraken_pair: Option<String>,

    /// Binance symbol (e.g. "XMRUSDT"); not in the design doc by name, but
    /// Kraken + Pyth alone is only 2 votes, one short of the doc's minimum.
    #[arg(long)]
    pub binance_symbol: Option<String>,

    /// Pyth Hermes price feed id (hex, no 0x) for the same asset.
    #[arg(long)]
    pub pyth_price_id: Option<String>,
}

impl Config {
    pub fn parse_args() -> Self {
        Self::parse()
    }
}
