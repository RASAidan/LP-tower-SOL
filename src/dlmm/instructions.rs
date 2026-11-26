use borsh::BorshSerialize;
use solana_sdk::instruction::{AccountMeta, Instruction};
use solana_sdk::pubkey::Pubkey;

use super::pda::event_authority_pda;
use super::{dlmm_program_id, memo_program_id, CLAIM_FEE2_DISCRIMINATOR,
    REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR};

/// Borsh arg: an empty slices vec means no transfer-hook remaining accounts
/// are needed. Stage A refuses to build instructions for mints that carry
/// an unrecognized extension (checked by the caller before reaching here),
/// so this is always empty for Stage A.
#[derive(BorshSerialize)]
struct RemainingAccountsInfo {
    slices: Vec<RemainingAccountsSlice>,
}

#[derive(BorshSerialize)]
struct RemainingAccountsSlice {
    accounts_type: u8,
    length: u8,
}

fn no_remaining_accounts_info() -> RemainingAccountsInfo {
    RemainingAccountsInfo { slices: vec![] }
}

pub struct ClaimFee2Accounts {
    pub lb_pair: Pubkey,
    pub position: Pubkey,
    pub sender: Pubkey,
    pub reserve_x: Pubkey,
    pub reserve_y: Pubkey,
    pub user_token_x: Pubkey,
    pub user_token_y: Pubkey,
    pub token_x_mint: Pubkey,
    pub token_y_mint: Pubkey,
    pub token_program_x: Pubkey,
    pub token_program_y: Pubkey,
}

pub fn build_claim_fee2(accounts: &ClaimFee2Accounts, min_bin_id: i32, max_bin_id: i32) -> Instruction {
    let mut data = CLAIM_FEE2_DISCRIMINATOR.to_vec();
    min_bin_id.serialize(&mut data).unwrap();
    max_bin_id.serialize(&mut data).unwrap();
    no_remaining_accounts_info().serialize(&mut data).unwrap();

    let metas = vec![
        AccountMeta::new(accounts.lb_pair, false),
        AccountMeta::new(accounts.position, false),
        AccountMeta::new_readonly(accounts.sender, true),
        AccountMeta::new(accounts.reserve_x, false),
        AccountMeta::new(accounts.reserve_y, false),
        AccountMeta::new(accounts.user_token_x, false),
        AccountMeta::new(accounts.user_token_y, false),
        AccountMeta::new_readonly(accounts.token_x_mint, false),
        AccountMeta::new_readonly(accounts.token_y_mint, false),
        AccountMeta::new_readonly(accounts.token_program_x, false),
        AccountMeta::new_readonly(accounts.token_program_y, false),
        AccountMeta::new_readonly(memo_program_id(), false),
        AccountMeta::new_readonly(event_authority_pda(), false),
        AccountMeta::new_readonly(dlmm_program_id(), false),
    ];
    Instruction { program_id: dlmm_program_id(), accounts: metas, data }
}

pub struct RemoveLiquidityByRange2Accounts {
    pub position: Pubkey,
    pub lb_pair: Pubkey,
    pub bin_array_bitmap_extension: Option<Pubkey>,
    pub user_token_x: Pubkey,
    pub user_token_y: Pubkey,
    pub reserve_x: Pubkey,
    pub reserve_y: Pubkey,
    pub token_x_mint: Pubkey,
    pub token_y_mint: Pubkey,
    pub sender: Pubkey,
    pub token_program_x: Pubkey,
    pub token_program_y: Pubkey,
}

pub fn build_remove_liquidity_by_range2(
    accounts: &RemoveLiquidityByRange2Accounts,
    from_bin_id: i32,
    to_bin_id: i32,
    bps_to_remove: u16,
) -> Instruction {
    let mut data = REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR.to_vec();
    from_bin_id.serialize(&mut data).unwrap();
    to_bin_id.serialize(&mut data).unwrap();
    bps_to_remove.serialize(&mut data).unwrap();
    no_remaining_accounts_info().serialize(&mut data).unwrap();

    let bitmap_ext = accounts.bin_array_bitmap_extension.unwrap_or_else(dlmm_program_id);
    let metas = vec![
        AccountMeta::new(accounts.position, false),
        AccountMeta::new(accounts.lb_pair, false),
        AccountMeta::new(bitmap_ext, false),
        AccountMeta::new(accounts.user_token_x, false),
        AccountMeta::new(accounts.user_token_y, false),
        AccountMeta::new(accounts.reserve_x, false),
        AccountMeta::new(accounts.reserve_y, false),
        AccountMeta::new_readonly(accounts.token_x_mint, false),
        AccountMeta::new_readonly(accounts.token_y_mint, false),
        AccountMeta::new_readonly(accounts.sender, true),
        AccountMeta::new_readonly(accounts.token_program_x, false),
        AccountMeta::new_readonly(accounts.token_program_y, false),
        AccountMeta::new_readonly(memo_program_id(), false),
        AccountMeta::new_readonly(event_authority_pda(), false),
        AccountMeta::new_readonly(dlmm_program_id(), false),
    ];
    Instruction { program_id: dlmm_program_id(), accounts: metas, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pk() -> Pubkey {
        Pubkey::new_unique()
    }

    #[test]
    fn claim_fee2_has_correct_discriminator_and_account_count() {
        let accounts = ClaimFee2Accounts {
            lb_pair: pk(), position: pk(), sender: pk(), reserve_x: pk(), reserve_y: pk(),
            user_token_x: pk(), user_token_y: pk(), token_x_mint: pk(), token_y_mint: pk(),
            token_program_x: pk(), token_program_y: pk(),
        };
        let ix = build_claim_fee2(&accounts, -10, 10);
        assert_eq!(&ix.data[0..8], &CLAIM_FEE2_DISCRIMINATOR);
        assert_eq!(ix.accounts.len(), 14);
        assert_eq!(ix.program_id, dlmm_program_id());
    }

    #[test]
    fn remove_liquidity_by_range2_has_correct_discriminator_and_account_count() {
        let accounts = RemoveLiquidityByRange2Accounts {
            position: pk(), lb_pair: pk(), bin_array_bitmap_extension: None,
            user_token_x: pk(), user_token_y: pk(), reserve_x: pk(), reserve_y: pk(),
            token_x_mint: pk(), token_y_mint: pk(), sender: pk(),
            token_program_x: pk(), token_program_y: pk(),
        };
        let ix = build_remove_liquidity_by_range2(&accounts, -10, 10, 10_000);
        assert_eq!(&ix.data[0..8], &REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR);
        assert_eq!(ix.accounts.len(), 15);
    }
}
