//! Compiled-in allow-list gate. Every instruction Stage A builds passes
//! through here before simulation. This is a fund-safety control, not
//! config: the allowed set is a const list in this file, not a flag.
//!
//! Destination checks use the exact, fixed account order of the two
//! allowed instructions (see docs/dlmm-account-layouts.md) rather than
//! guessing account roles generically — the design doc requires every
//! user-token-account and signer/rent-payer destination to equal the
//! wallet or one of its ATAs, and with a fixed two-instruction allow-list
//! we know exactly which indices those are.

use solana_sdk::instruction::Instruction;
use solana_sdk::pubkey::Pubkey;
use std::str::FromStr;

use crate::dlmm::{dlmm_program_id, CLAIM_FEE2_DISCRIMINATOR, REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR};

const SYSTEM_TRANSFER_DISCRIMINATOR: u32 = 2;
const SPL_TOKEN_TRANSFER: u8 = 3;
const SPL_TOKEN_APPROVE: u8 = 4;
const SPL_TOKEN_SET_AUTHORITY: u8 = 6;
const SPL_TOKEN_CLOSE_ACCOUNT: u8 = 9;
const SPL_TOKEN_TRANSFER_CHECKED: u8 = 12;

// Account indices that must be the wallet or one of its ATAs, per
// docs/dlmm-account-layouts.md's account-order lists.
const CLAIM_FEE2_SENDER_INDEX: usize = 2;
const CLAIM_FEE2_USER_TOKEN_INDICES: [usize; 2] = [5, 6];
const REMOVE_LIQUIDITY_SENDER_INDEX: usize = 9;
const REMOVE_LIQUIDITY_USER_TOKEN_INDICES: [usize; 2] = [3, 4];

#[derive(Debug, PartialEq)]
pub enum AllowlistViolation {
    DisallowedProgram(Pubkey),
    DisallowedDiscriminator([u8; 8]),
    DisallowedDestination(Pubkey),
    ForbiddenInstruction(&'static str),
}

fn is_forbidden(ix: &Instruction) -> Option<AllowlistViolation> {
    let system = solana_sdk_ids::system_program::id();
    let token = Pubkey::from_str(crate::spl_mint::TOKEN_PROGRAM_ID).unwrap();
    let token_2022 = Pubkey::from_str(crate::spl_mint::TOKEN_2022_PROGRAM_ID).unwrap();

    if ix.program_id == system && ix.data.len() >= 4 {
        let tag = u32::from_le_bytes(ix.data[0..4].try_into().unwrap());
        if tag == SYSTEM_TRANSFER_DISCRIMINATOR {
            return Some(AllowlistViolation::ForbiddenInstruction("System::Transfer"));
        }
    }
    if (ix.program_id == token || ix.program_id == token_2022) && !ix.data.is_empty() {
        let name = match ix.data[0] {
            SPL_TOKEN_TRANSFER => Some("SplToken::Transfer"),
            SPL_TOKEN_APPROVE => Some("SplToken::Approve"),
            SPL_TOKEN_SET_AUTHORITY => Some("SplToken::SetAuthority"),
            SPL_TOKEN_CLOSE_ACCOUNT => Some("SplToken::CloseAccount"),
            SPL_TOKEN_TRANSFER_CHECKED => Some("SplToken::TransferChecked"),
            _ => None,
        };
        if let Some(name) = name {
            return Some(AllowlistViolation::ForbiddenInstruction(name));
        }
    }
    None
}

/// Indices (within `ix.accounts`) that must equal the wallet or one of its
/// ATAs for a given allowed DLMM discriminator. `None` for a discriminator
/// this function doesn't recognize (caller already rejected it earlier).
fn wallet_destination_indices(discriminator: [u8; 8]) -> Option<(usize, &'static [usize])> {
    if discriminator == CLAIM_FEE2_DISCRIMINATOR {
        Some((CLAIM_FEE2_SENDER_INDEX, &CLAIM_FEE2_USER_TOKEN_INDICES))
    } else if discriminator == REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR {
        Some((REMOVE_LIQUIDITY_SENDER_INDEX, &REMOVE_LIQUIDITY_USER_TOKEN_INDICES))
    } else {
        None
    }
}

pub fn check_instruction(
    ix: &Instruction,
    wallet: &Pubkey,
    wallet_atas: &[Pubkey],
) -> Result<(), AllowlistViolation> {
    if let Some(violation) = is_forbidden(ix) {
        return Err(violation);
    }

    if ix.program_id == solana_sdk_ids::compute_budget::id() {
        return Ok(());
    }

    if ix.program_id != dlmm_program_id() {
        return Err(AllowlistViolation::DisallowedProgram(ix.program_id));
    }

    if ix.data.len() < 8 {
        return Err(AllowlistViolation::DisallowedDiscriminator([0; 8]));
    }
    let discriminator: [u8; 8] = ix.data[0..8].try_into().unwrap();

    let (sender_index, user_token_indices) = wallet_destination_indices(discriminator)
        .ok_or(AllowlistViolation::DisallowedDiscriminator(discriminator))?;

    let is_allowed_destination = |pubkey: Pubkey| pubkey == *wallet || wallet_atas.contains(&pubkey);

    if let Some(sender_meta) = ix.accounts.get(sender_index) {
        if !is_allowed_destination(sender_meta.pubkey) {
            return Err(AllowlistViolation::DisallowedDestination(sender_meta.pubkey));
        }
    }
    for &index in user_token_indices {
        if let Some(meta) = ix.accounts.get(index) {
            if !is_allowed_destination(meta.pubkey) {
                return Err(AllowlistViolation::DisallowedDestination(meta.pubkey));
            }
        }
    }

    Ok(())
}

pub fn check_transaction(
    ixs: &[Instruction],
    wallet: &Pubkey,
    wallet_atas: &[Pubkey],
) -> Result<(), AllowlistViolation> {
    for ix in ixs {
        check_instruction(ix, wallet, wallet_atas)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dlmm::instructions::{
        build_claim_fee2, build_remove_liquidity_by_range2, ClaimFee2Accounts,
        RemoveLiquidityByRange2Accounts,
    };
    use solana_sdk::instruction::AccountMeta;

    fn pk() -> Pubkey {
        Pubkey::new_unique()
    }

    fn claim_fee2_for(wallet: Pubkey, user_token_x: Pubkey, user_token_y: Pubkey) -> Instruction {
        let accounts = ClaimFee2Accounts {
            lb_pair: pk(), position: pk(), sender: wallet, reserve_x: pk(), reserve_y: pk(),
            user_token_x, user_token_y, token_x_mint: pk(), token_y_mint: pk(),
            token_program_x: pk(), token_program_y: pk(),
        };
        build_claim_fee2(&accounts, -10, 10)
    }

    #[test]
    fn allows_claim_fee2_to_wallets_own_accounts() {
        let wallet = pk();
        let ata_x = pk();
        let ata_y = pk();
        let ix = claim_fee2_for(wallet, ata_x, ata_y);
        assert!(check_instruction(&ix, &wallet, &[ata_x, ata_y]).is_ok());
    }

    #[test]
    fn allows_remove_liquidity_by_range2_to_wallets_own_accounts() {
        let wallet = pk();
        let ata_x = pk();
        let ata_y = pk();
        let accounts = RemoveLiquidityByRange2Accounts {
            position: pk(), lb_pair: pk(), bin_array_bitmap_extension: None,
            user_token_x: ata_x, user_token_y: ata_y, reserve_x: pk(), reserve_y: pk(),
            token_x_mint: pk(), token_y_mint: pk(), sender: wallet,
            token_program_x: pk(), token_program_y: pk(),
        };
        let ix = build_remove_liquidity_by_range2(&accounts, -10, 10, 5_000);
        assert!(check_instruction(&ix, &wallet, &[ata_x, ata_y]).is_ok());
    }

    #[test]
    fn rejects_claim_fee2_paying_out_to_someone_elses_token_account() {
        let wallet = pk();
        let attacker_account = pk();
        let ix = claim_fee2_for(wallet, attacker_account, pk());
        let result = check_instruction(&ix, &wallet, &[]);
        assert_eq!(result, Err(AllowlistViolation::DisallowedDestination(attacker_account)));
    }

    #[test]
    fn rejects_system_transfer() {
        let wallet = pk();
        let mut data = SYSTEM_TRANSFER_DISCRIMINATOR.to_le_bytes().to_vec();
        data.extend_from_slice(&1u64.to_le_bytes());
        let ix = Instruction {
            program_id: solana_sdk_ids::system_program::id(),
            accounts: vec![AccountMeta::new(wallet, true), AccountMeta::new(pk(), false)],
            data,
        };
        assert!(matches!(check_instruction(&ix, &wallet, &[]), Err(AllowlistViolation::ForbiddenInstruction(_))));
    }

    #[test]
    fn rejects_spl_token_transfer() {
        let wallet = pk();
        let token_program = Pubkey::from_str(crate::spl_mint::TOKEN_PROGRAM_ID).unwrap();
        let ix = Instruction {
            program_id: token_program,
            accounts: vec![],
            data: vec![SPL_TOKEN_TRANSFER, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        assert!(matches!(check_instruction(&ix, &wallet, &[]), Err(AllowlistViolation::ForbiddenInstruction(_))));
    }

    #[test]
    fn rejects_unknown_program() {
        let wallet = pk();
        let ix = Instruction { program_id: pk(), accounts: vec![], data: vec![0; 8] };
        assert!(matches!(check_instruction(&ix, &wallet, &[]), Err(AllowlistViolation::DisallowedProgram(_))));
    }
}
