//! Minimal SPL Mint account decoding (classic Token program layout, which
//! is also the fixed 82-byte prefix of every Token-2022 mint). Only what
//! Stage A's guard and discovery need: authorities, decimals, supply, and
//! whether any Token-2022 extension is present (any one found is enough to
//! refuse building instructions for that mint, per the design doc's "refuse
//! unrevoked transfer hooks and unsupported extensions").

use anyhow::{bail, Result};
use solana_sdk::pubkey::Pubkey;

pub const TOKEN_PROGRAM_ID: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
pub const TOKEN_2022_PROGRAM_ID: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

pub const MINT_BASE_LEN: usize = 82;

#[derive(Debug, Clone)]
pub struct MintInfo {
    pub program: Pubkey,
    pub decimals: u8,
    pub supply: u64,
    pub mint_authority: Option<Pubkey>,
    pub freeze_authority: Option<Pubkey>,
    pub has_unrecognized_extension: bool,
}

fn read_coption_pubkey(data: &[u8]) -> Option<Pubkey> {
    let tag = u32::from_le_bytes(data[0..4].try_into().unwrap());
    if tag == 0 {
        None
    } else {
        Some(Pubkey::new_from_array(data[4..36].try_into().unwrap()))
    }
}

pub fn decode_mint(data: &[u8], owner_program: &Pubkey) -> Result<MintInfo> {
    if data.len() < MINT_BASE_LEN {
        bail!("mint account data too short ({} bytes)", data.len());
    }
    let mint_authority = read_coption_pubkey(&data[0..36]);
    let supply = u64::from_le_bytes(data[36..44].try_into().unwrap());
    let decimals = data[44];
    let freeze_authority = read_coption_pubkey(&data[46..82]);

    // Stage A allow-lists no Token-2022 extensions, so any bytes beyond
    // the base 82-byte layout (padding into the Account::LEN-sized TLV
    // region, or an actual extension) are treated the same: fail closed.
    let has_unrecognized_extension = data.len() > MINT_BASE_LEN;

    Ok(MintInfo {
        program: *owner_program,
        decimals,
        supply,
        mint_authority,
        freeze_authority,
        has_unrecognized_extension,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn classic_mint_bytes(mint_authority: Option<Pubkey>, freeze_authority: Option<Pubkey>, supply: u64, decimals: u8) -> Vec<u8> {
        let mut data = vec![0u8; MINT_BASE_LEN];
        match mint_authority {
            Some(pk) => {
                data[0..4].copy_from_slice(&1u32.to_le_bytes());
                data[4..36].copy_from_slice(pk.as_ref());
            }
            None => data[0..4].copy_from_slice(&0u32.to_le_bytes()),
        }
        data[36..44].copy_from_slice(&supply.to_le_bytes());
        data[44] = decimals;
        data[45] = 1; // is_initialized
        match freeze_authority {
            Some(pk) => {
                data[46..50].copy_from_slice(&1u32.to_le_bytes());
                data[50..82].copy_from_slice(pk.as_ref());
            }
            None => data[46..50].copy_from_slice(&0u32.to_le_bytes()),
        }
        data
    }

    #[test]
    fn decodes_classic_mint_with_both_authorities() {
        let authority = Pubkey::new_unique();
        let freeze = Pubkey::new_unique();
        let data = classic_mint_bytes(Some(authority), Some(freeze), 1_000_000, 6);
        let program = Pubkey::from_str(TOKEN_PROGRAM_ID).unwrap();
        let info = decode_mint(&data, &program).unwrap();
        assert_eq!(info.mint_authority, Some(authority));
        assert_eq!(info.freeze_authority, Some(freeze));
        assert_eq!(info.supply, 1_000_000);
        assert_eq!(info.decimals, 6);
        assert!(!info.has_unrecognized_extension);
    }

    #[test]
    fn decodes_classic_mint_with_revoked_authorities() {
        let data = classic_mint_bytes(None, None, 500, 9);
        let program = Pubkey::from_str(TOKEN_PROGRAM_ID).unwrap();
        let info = decode_mint(&data, &program).unwrap();
        assert_eq!(info.mint_authority, None);
        assert_eq!(info.freeze_authority, None);
    }

    #[test]
    fn flags_token_2022_mint_with_extension_bytes() {
        let mut data = classic_mint_bytes(None, None, 1, 0);
        data.resize(MINT_BASE_LEN + 83, 0);
        data[MINT_BASE_LEN + 3] = 1; // AccountType::Mint marker + some TLV bytes
        let program = Pubkey::from_str(TOKEN_2022_PROGRAM_ID).unwrap();
        let info = decode_mint(&data, &program).unwrap();
        assert!(info.has_unrecognized_extension);
    }

    #[test]
    fn plain_token_2022_mint_with_no_extensions_is_not_flagged() {
        let data = classic_mint_bytes(None, None, 1, 0);
        let program = Pubkey::from_str(TOKEN_2022_PROGRAM_ID).unwrap();
        let info = decode_mint(&data, &program).unwrap();
        assert!(!info.has_unrecognized_extension);
    }

    #[test]
    fn rejects_too_short_data() {
        let program = Pubkey::from_str(TOKEN_PROGRAM_ID).unwrap();
        assert!(decode_mint(&[0u8; 10], &program).is_err());
    }
}
