//! One-off: given a pool address, print what Stage A's discovery resolves
//! for it (mints, bin step, token programs). Not part of the bot's main
//! loop — a manual check, e.g. to settle which mint a pool actually holds.

use std::str::FromStr;

#[path = "../src/allowlist.rs"]
mod allowlist;
#[path = "../src/dlmm/mod.rs"]
mod dlmm;
#[path = "../src/discovery.rs"]
mod discovery;
#[path = "../src/solana_client.rs"]
mod solana_client;
#[path = "../src/spl_mint.rs"]
mod spl_mint;

fn main() {
    let mut args = std::env::args().skip(1);
    let rpc_url = args.next().expect("usage: inspect_pool <rpc_url> <pool_pubkey>");
    let pool_str = args.next().expect("usage: inspect_pool <rpc_url> <pool_pubkey>");
    let pool = solana_sdk::pubkey::Pubkey::from_str(&pool_str).expect("invalid pool pubkey");

    let fetcher = solana_client::RpcFetcher::new(&rpc_url);
    let wallet = solana_sdk::pubkey::Pubkey::from_str("11111111111111111111111111111111").unwrap();
    match discovery::discover_pool(&fetcher, pool, wallet) {
        Ok(snapshot) => {
            println!("pool: {pool}");
            println!("token_x_mint: {}", snapshot.lb_pair.token_x_mint());
            println!("  decimals={} program={} mint_authority={:?} freeze_authority={:?} has_unrecognized_extension={}",
                snapshot.token_x.decimals, snapshot.token_x.program, snapshot.token_x.mint_authority,
                snapshot.token_x.freeze_authority, snapshot.token_x.has_unrecognized_extension);
            println!("token_y_mint: {}", snapshot.lb_pair.token_y_mint());
            println!("  decimals={} program={} mint_authority={:?} freeze_authority={:?} has_unrecognized_extension={}",
                snapshot.token_y.decimals, snapshot.token_y.program, snapshot.token_y.mint_authority,
                snapshot.token_y.freeze_authority, snapshot.token_y.has_unrecognized_extension);
            println!("bin_step: {}", snapshot.lb_pair.bin_step);
            println!("active_id: {}", snapshot.lb_pair.active_id);
            println!("protocol_share_bps: {}", snapshot.lb_pair.parameters.protocol_share);
            println!("base_factor: {}", snapshot.lb_pair.parameters.base_factor);
            println!("status: {}", snapshot.lb_pair.status);
            println!("positions found for placeholder wallet: {}", snapshot.positions.len());
        }
        Err(err) => {
            eprintln!("discovery failed: {err:#}");
            std::process::exit(1);
        }
    }
}
