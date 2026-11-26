use solana_sdk::pubkey::Pubkey;

use super::dlmm_program_id;

pub fn bin_array_pda(lb_pair: &Pubkey, index: i64) -> Pubkey {
    let (pda, _bump) = Pubkey::find_program_address(
        &[b"bin_array", lb_pair.as_ref(), &index.to_le_bytes()],
        &dlmm_program_id(),
    );
    pda
}

pub fn event_authority_pda() -> Pubkey {
    let (pda, _bump) =
        Pubkey::find_program_address(&[b"__event_authority"], &dlmm_program_id());
    pda
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bin_array_pda_is_deterministic_and_program_scoped() {
        let lb_pair = Pubkey::new_unique();
        let a = bin_array_pda(&lb_pair, 5);
        let b = bin_array_pda(&lb_pair, 5);
        assert_eq!(a, b);
        assert_ne!(a, bin_array_pda(&lb_pair, 6));
        assert_ne!(a, bin_array_pda(&Pubkey::new_unique(), 5));
    }

    #[test]
    fn bin_array_pda_uses_documented_seeds() {
        let lb_pair = Pubkey::new_unique();
        let (expected, _) = Pubkey::find_program_address(
            &[b"bin_array", lb_pair.as_ref(), &5i64.to_le_bytes()],
            &dlmm_program_id(),
        );
        assert_eq!(expected, bin_array_pda(&lb_pair, 5));
    }
}
