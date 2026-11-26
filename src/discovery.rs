//! Plug-and-play pool discovery: given only a pool address, read
//! everything else (mints, bin step, base fee, reserves, token programs,
//! bin arrays, the wallet's positions) from the chain. Nothing about a
//! pool's parameters is ever supplied by config.

use anyhow::{anyhow, bail, Result};
use solana_sdk::pubkey::Pubkey;

use crate::dlmm::accounts::{decode_bin_array, decode_lb_pair, decode_position_v2, BinArray, LbPair, PositionV2};
use crate::dlmm::pda::bin_array_pda;
use crate::dlmm::dlmm_program_id;
use crate::solana_client::{AccountFetcher, ProgramAccountFilter};
use crate::spl_mint::{decode_mint, MintInfo};

pub struct PoolSnapshot {
    pub address: Pubkey,
    pub lb_pair: LbPair,
    pub token_x: MintInfo,
    pub token_y: MintInfo,
    pub bin_arrays: Vec<(i64, BinArray)>,
    pub positions: Vec<(Pubkey, PositionV2)>,
}

/// Bin arrays each cover 70 bins; Stage A only reads/guards/compounds/pulls
/// around the active bin, so one array on either side of it is enough
/// (recentring's wider-range needs are Stage B, out of scope here).
const BIN_ARRAY_SPAN: i64 = 70;

fn active_bin_array_index(active_id: i32) -> i64 {
    (active_id as i64).div_euclid(BIN_ARRAY_SPAN)
}

pub fn discover_pool(
    fetcher: &dyn AccountFetcher,
    pool: Pubkey,
    wallet: Pubkey,
) -> Result<PoolSnapshot> {
    let pool_account = fetcher
        .get_account(&pool)?
        .ok_or_else(|| anyhow!("pool account {pool} does not exist"))?;
    let lb_pair = decode_lb_pair(&pool_account.data)
        .map_err(|e| anyhow!("{pool} is not a valid LbPair account: {e}"))?;
    if pool_account.owner != dlmm_program_id() {
        bail!("pool account {pool} is not owned by the DLMM program");
    }

    let token_x_mint = lb_pair.token_x_mint();
    let token_y_mint = lb_pair.token_y_mint();
    let mint_accounts = fetcher.get_multiple_accounts(&[token_x_mint, token_y_mint])?;
    if mint_accounts.len() != 2 {
        bail!("RPC returned {} accounts for a 2-pubkey request", mint_accounts.len());
    }
    let mint_x_account = mint_accounts[0]
        .clone()
        .ok_or_else(|| anyhow!("token_x mint {token_x_mint} not found"))?;
    let mint_y_account = mint_accounts[1]
        .clone()
        .ok_or_else(|| anyhow!("token_y mint {token_y_mint} not found"))?;
    let token_x = decode_mint(&mint_x_account.data, &mint_x_account.owner)?;
    let token_y = decode_mint(&mint_y_account.data, &mint_y_account.owner)?;

    let center = active_bin_array_index(lb_pair.active_id);
    let indices = [center - 1, center, center + 1];
    let bin_array_pubkeys: Vec<Pubkey> = indices.iter().map(|i| bin_array_pda(&pool, *i)).collect();
    let bin_array_accounts = fetcher.get_multiple_accounts(&bin_array_pubkeys)?;
    let bin_arrays = indices
        .iter()
        .zip(bin_array_accounts)
        .filter_map(|(index, account)| {
            let account = account?;
            decode_bin_array(&account.data).ok().map(|ba| (*index, ba))
        })
        .collect();

    // Filter server-side on both lb_pair (offset 8, right after the
    // discriminator) and owner (offset 40, right after lb_pair) so only
    // this wallet's positions on this exact pool come back over RPC —
    // no wasted bandwidth decoding other pools' or other wallets' positions.
    let position_size = 8 + std::mem::size_of::<PositionV2>();
    let position_accounts = fetcher.get_program_accounts(
        &dlmm_program_id(),
        vec![
            ProgramAccountFilter::DataSize(position_size as u64),
            ProgramAccountFilter::Memcmp { offset: 8, bytes: pool.to_bytes().to_vec() },
            ProgramAccountFilter::Memcmp { offset: 40, bytes: wallet.to_bytes().to_vec() },
        ],
    )?;
    let positions = position_accounts
        .into_iter()
        .filter_map(|(pubkey, account)| {
            let position = decode_position_v2(&account.data).ok()?;
            Some((pubkey, position))
        })
        .collect();

    Ok(PoolSnapshot { address: pool, lb_pair, token_x, token_y, bin_arrays, positions })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dlmm::{LB_PAIR_DISCRIMINATOR, POSITION_V2_DISCRIMINATOR};
    use crate::solana_client::fake::FakeFetcher;
    use crate::spl_mint::TOKEN_PROGRAM_ID;
    use bytemuck::Zeroable;
    use solana_sdk::account::Account;
    use std::str::FromStr;

    fn classic_mint_account(decimals: u8) -> Account {
        let mut data = vec![0u8; crate::spl_mint::MINT_BASE_LEN];
        data[44] = decimals;
        Account {
            lamports: 1,
            data,
            owner: Pubkey::from_str(TOKEN_PROGRAM_ID).unwrap(),
            executable: false,
            rent_epoch: 0,
        }
    }

    fn lb_pair_account(token_x_mint: Pubkey, token_y_mint: Pubkey, active_id: i32, bin_step: u16) -> Account {
        let mut value: LbPair = Zeroable::zeroed();
        value.token_x_mint = token_x_mint.to_bytes();
        value.token_y_mint = token_y_mint.to_bytes();
        value.active_id = active_id;
        value.bin_step = bin_step;
        let mut data = LB_PAIR_DISCRIMINATOR.to_vec();
        data.extend_from_slice(bytemuck::bytes_of(&value));
        Account { lamports: 1, data, owner: dlmm_program_id(), executable: false, rent_epoch: 0 }
    }

    #[test]
    fn errors_when_pool_account_missing() {
        let fetcher = FakeFetcher::default();
        let pool = Pubkey::new_unique();
        assert!(discover_pool(&fetcher, pool, Pubkey::new_unique()).is_err());
    }

    #[test]
    fn errors_on_non_lb_pair_account() {
        let pool = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(
            pool,
            Account { lamports: 1, data: vec![0u8; 16], owner: dlmm_program_id(), executable: false, rent_epoch: 0 },
        );
        assert!(discover_pool(&fetcher, pool, Pubkey::new_unique()).is_err());
    }

    #[test]
    fn reads_mints_bin_step_and_active_id_from_chain_only() {
        let pool = Pubkey::new_unique();
        let token_x_mint = Pubkey::new_unique();
        let token_y_mint = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(pool, lb_pair_account(token_x_mint, token_y_mint, 100, 25));
        fetcher.accounts.insert(token_x_mint, classic_mint_account(6));
        fetcher.accounts.insert(token_y_mint, classic_mint_account(9));

        let snapshot = discover_pool(&fetcher, pool, Pubkey::new_unique()).unwrap();
        assert_eq!(snapshot.lb_pair.token_x_mint(), token_x_mint);
        assert_eq!(snapshot.lb_pair.token_y_mint(), token_y_mint);
        assert_eq!(snapshot.lb_pair.bin_step, 25);
        assert_eq!(snapshot.token_x.decimals, 6);
        assert_eq!(snapshot.token_y.decimals, 9);
    }

    #[test]
    fn returns_empty_positions_for_wallet_with_none() {
        let pool = Pubkey::new_unique();
        let token_x_mint = Pubkey::new_unique();
        let token_y_mint = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(pool, lb_pair_account(token_x_mint, token_y_mint, 0, 10));
        fetcher.accounts.insert(token_x_mint, classic_mint_account(6));
        fetcher.accounts.insert(token_y_mint, classic_mint_account(6));

        let snapshot = discover_pool(&fetcher, pool, Pubkey::new_unique()).unwrap();
        assert!(snapshot.positions.is_empty());
    }

    #[test]
    fn flags_unrecognized_mint_extension() {
        let pool = Pubkey::new_unique();
        let token_x_mint = Pubkey::new_unique();
        let token_y_mint = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(pool, lb_pair_account(token_x_mint, token_y_mint, 0, 10));
        let mut extended = classic_mint_account(6);
        extended.owner = Pubkey::from_str(crate::spl_mint::TOKEN_2022_PROGRAM_ID).unwrap();
        extended.data.resize(crate::spl_mint::MINT_BASE_LEN + 20, 0);
        fetcher.accounts.insert(token_x_mint, extended);
        fetcher.accounts.insert(token_y_mint, classic_mint_account(6));

        let snapshot = discover_pool(&fetcher, pool, Pubkey::new_unique()).unwrap();
        assert!(snapshot.token_x.has_unrecognized_extension);
        assert!(!snapshot.token_y.has_unrecognized_extension);
    }

    #[test]
    fn finds_wallet_position_for_this_pool() {
        let pool = Pubkey::new_unique();
        let token_x_mint = Pubkey::new_unique();
        let token_y_mint = Pubkey::new_unique();
        let wallet = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(pool, lb_pair_account(token_x_mint, token_y_mint, 0, 10));
        fetcher.accounts.insert(token_x_mint, classic_mint_account(6));
        fetcher.accounts.insert(token_y_mint, classic_mint_account(6));

        let mut position: PositionV2 = Zeroable::zeroed();
        position.lb_pair = pool.to_bytes();
        position.owner = wallet.to_bytes();
        position.fee_infos[0].fee_x_pending = 777;
        let mut data = POSITION_V2_DISCRIMINATOR.to_vec();
        data.extend_from_slice(bytemuck::bytes_of(&position));
        let position_pubkey = Pubkey::new_unique();
        fetcher.accounts.insert(
            position_pubkey,
            Account { lamports: 1, data, owner: dlmm_program_id(), executable: false, rent_epoch: 0 },
        );

        let snapshot = discover_pool(&fetcher, pool, wallet).unwrap();
        assert_eq!(snapshot.positions.len(), 1);
        let (_, decoded) = &snapshot.positions[0];
        assert_eq!(decoded.total_pending_fees().0, 777);
    }
}
