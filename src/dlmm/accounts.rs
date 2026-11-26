//! Account layouts for the Meteora DLMM program, per docs/dlmm-account-layouts.md.
//! These are #[repr(C)] + bytemuck::Pod, matching the program's own bytemuck
//! serialization — NOT Borsh. Pubkey fields are stored as raw [u8; 32].

use anyhow::{bail, Result};
use bytemuck::{Pod, Zeroable};
use solana_sdk::pubkey::Pubkey;

use super::{BIN_ARRAY_DISCRIMINATOR, LB_PAIR_DISCRIMINATOR, POSITION_V2_DISCRIMINATOR};

pub type PubkeyBytes = [u8; 32];

#[inline]
pub fn pk(bytes: &PubkeyBytes) -> Pubkey {
    Pubkey::new_from_array(*bytes)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct StaticParameters {
    pub base_factor: u16,
    pub filter_period: u16,
    pub decay_period: u16,
    pub reduction_factor: u16,
    pub variable_fee_control: u32,
    pub max_volatility_accumulator: u32,
    pub min_bin_id: i32,
    pub max_bin_id: i32,
    pub protocol_share: u16,
    pub base_fee_power_factor: u8,
    pub function_type: u8,
    pub collect_fee_mode: u8,
    pub _padding: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct VariableParameters {
    pub volatility_accumulator: u32,
    pub volatility_reference: u32,
    pub index_reference: i32,
    pub _padding: [u8; 4],
    pub last_update_timestamp: i64,
    pub _padding_1: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct ProtocolFee {
    pub amount_x: u64,
    pub amount_y: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct RewardInfo {
    pub mint: PubkeyBytes,
    pub vault: PubkeyBytes,
    pub funder: PubkeyBytes,
    pub reward_duration: u64,
    pub reward_duration_end: u64,
    pub reward_rate: u128,
    pub last_update_time: u64,
    pub cumulative_seconds_with_empty_liquidity_reward: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct LbPair {
    pub parameters: StaticParameters,
    pub v_parameters: VariableParameters,
    pub bump_seed: [u8; 1],
    pub bin_step_seed: [u8; 2],
    pub pair_type: u8,
    pub active_id: i32,
    pub bin_step: u16,
    pub status: u8,
    pub require_base_factor_seed: u8,
    pub base_factor_seed: [u8; 2],
    pub activation_type: u8,
    pub creator_pool_on_off_control: u8,
    pub token_x_mint: PubkeyBytes,
    pub token_y_mint: PubkeyBytes,
    pub reserve_x: PubkeyBytes,
    pub reserve_y: PubkeyBytes,
    pub protocol_fee: ProtocolFee,
    pub _padding_1: [u8; 32],
    pub reward_infos: [RewardInfo; 2],
    pub oracle: PubkeyBytes,
    pub bin_array_bitmap: [u64; 16],
    pub last_updated_at: i64,
    pub _padding_2: [u8; 32],
    pub pre_activation_swap_address: PubkeyBytes,
    pub base_key: PubkeyBytes,
    pub activation_point: u64,
    pub pre_activation_duration: u64,
    pub _padding_3: [u8; 8],
    pub _padding_4: u64,
    pub creator: PubkeyBytes,
    pub token_mint_x_program_flag: u8,
    pub token_mint_y_program_flag: u8,
    pub version: u8,
    pub _reserved: [u8; 21],
}

impl LbPair {
    pub fn token_x_mint(&self) -> Pubkey {
        pk(&self.token_x_mint)
    }
    pub fn token_y_mint(&self) -> Pubkey {
        pk(&self.token_y_mint)
    }
    pub fn reserve_x(&self) -> Pubkey {
        pk(&self.reserve_x)
    }
    pub fn reserve_y(&self) -> Pubkey {
        pk(&self.reserve_y)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Bin {
    pub amount_x: u64,
    pub amount_y: u64,
    pub price: u128,
    pub liquidity_supply: u128,
    pub fulfilled_order_amount_x: u64,
    pub fulfilled_order_amount_y: u64,
    pub limit_order_fee_ask_side: u64,
    pub limit_order_fee_bid_side: u64,
    pub fee_amount_x_per_token_stored: u128,
    pub fee_amount_y_per_token_stored: u128,
    pub open_order_amount: u64,
    pub total_processing_order_amount: u64,
    pub processed_order_remaining_amount: u64,
    pub order_age: u32,
    pub limit_order_ask_side: u8,
    pub _padding_1: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct BinArray {
    pub index: i64,
    pub version: u8,
    pub _padding_1: [u8; 7],
    pub lb_pair: PubkeyBytes,
    pub bins: [Bin; 70],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct FeeInfo {
    pub fee_x_per_token_complete: u128,
    pub fee_y_per_token_complete: u128,
    pub fee_x_pending: u64,
    pub fee_y_pending: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct UserRewardInfo {
    pub reward_per_token_completes: [u128; 2],
    pub reward_pendings: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct PositionV2 {
    pub lb_pair: PubkeyBytes,
    pub owner: PubkeyBytes,
    pub liquidity_shares: [u128; 70],
    pub reward_infos: [UserRewardInfo; 70],
    pub fee_infos: [FeeInfo; 70],
    pub lower_bin_id: i32,
    pub upper_bin_id: i32,
    pub last_updated_at: i64,
    pub total_claimed_fee_x_amount: u64,
    pub total_claimed_fee_y_amount: u64,
    pub total_claimed_rewards: [u64; 2],
    pub operator: PubkeyBytes,
    pub lock_release_point: u64,
    pub _padding_0: u8,
    pub fee_owner: PubkeyBytes,
    pub version: u8,
    pub permissionless_operation_bits: u8,
    pub _reserved: [u8; 85],
}

impl PositionV2 {
    pub fn lb_pair(&self) -> Pubkey {
        pk(&self.lb_pair)
    }
    pub fn owner(&self) -> Pubkey {
        pk(&self.owner)
    }
    /// Sum of pending fees across all 70 bin slots.
    pub fn total_pending_fees(&self) -> (u128, u128) {
        self.fee_infos.iter().fold((0u128, 0u128), |(x, y), f| {
            (x + f.fee_x_pending as u128, y + f.fee_y_pending as u128)
        })
    }
}

fn decode<T: Pod>(data: &[u8], discriminator: [u8; 8], name: &str) -> Result<T> {
    if data.len() < 8 {
        bail!("{name}: account data shorter than discriminator ({} bytes)", data.len());
    }
    if data[0..8] != discriminator {
        bail!("{name}: discriminator mismatch (got {:?}, want {:?})", &data[0..8], discriminator);
    }
    let body = &data[8..];
    let expected = std::mem::size_of::<T>();
    if body.len() != expected {
        bail!("{name}: body length {} does not match expected {}", body.len(), expected);
    }
    // RPC account bytes arrive as a plain Vec<u8> with no alignment
    // guarantee, but LbPair/BinArray/PositionV2 contain u128 fields that
    // need 16-byte alignment. pod_read_unaligned copies instead of
    // reinterpreting the slice in place, so it works regardless of the
    // input buffer's alignment. Length is already checked above.
    Ok(bytemuck::pod_read_unaligned(body))
}

pub fn decode_lb_pair(data: &[u8]) -> Result<LbPair> {
    decode(data, LB_PAIR_DISCRIMINATOR, "LbPair")
}

pub fn decode_bin_array(data: &[u8]) -> Result<BinArray> {
    decode(data, BIN_ARRAY_DISCRIMINATOR, "BinArray")
}

pub fn decode_position_v2(data: &[u8]) -> Result<PositionV2> {
    decode(data, POSITION_V2_DISCRIMINATOR, "PositionV2")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lb_pair_bytes(value: &LbPair) -> Vec<u8> {
        let mut out = LB_PAIR_DISCRIMINATOR.to_vec();
        out.extend_from_slice(bytemuck::bytes_of(value));
        out
    }

    #[test]
    fn lb_pair_has_no_implicit_padding_and_known_size() {
        // bytemuck's Pod derive already refuses to compile with implicit
        // padding; this pins the size so a future field edit is caught.
        assert_eq!(std::mem::size_of::<LbPair>(), 896);
    }

    #[test]
    fn decode_lb_pair_rejects_wrong_discriminator() {
        let mut bytes = vec![0u8; 8 + std::mem::size_of::<LbPair>()];
        bytes[0..8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(decode_lb_pair(&bytes).is_err());
    }

    #[test]
    fn decode_lb_pair_rejects_wrong_length() {
        assert!(decode_lb_pair(&LB_PAIR_DISCRIMINATOR).is_err());
    }

    #[test]
    fn decode_lb_pair_round_trips_active_id_and_mints() {
        let mut value: LbPair = Zeroable::zeroed();
        value.active_id = -1234;
        value.bin_step = 20;
        value.token_x_mint = [7u8; 32];
        value.token_y_mint = [9u8; 32];
        let bytes = lb_pair_bytes(&value);
        let decoded = decode_lb_pair(&bytes).unwrap();
        assert_eq!(decoded.active_id, -1234);
        assert_eq!(decoded.bin_step, 20);
        assert_eq!(decoded.token_x_mint(), pk(&[7u8; 32]));
        assert_eq!(decoded.token_y_mint(), pk(&[9u8; 32]));
    }

    #[test]
    fn decode_bin_array_rejects_wrong_discriminator() {
        let mut bytes = vec![1u8; 8 + std::mem::size_of::<BinArray>()];
        bytes[0..8].copy_from_slice(&[0; 8]);
        assert!(decode_bin_array(&bytes).is_err());
    }

    #[test]
    fn decode_bin_array_round_trips_index_and_lb_pair() {
        let mut value: BinArray = Zeroable::zeroed();
        value.index = 42;
        value.lb_pair = [5u8; 32];
        value.bins[3].amount_x = 999;
        let mut bytes = BIN_ARRAY_DISCRIMINATOR.to_vec();
        bytes.extend_from_slice(bytemuck::bytes_of(&value));
        let decoded = decode_bin_array(&bytes).unwrap();
        assert_eq!(decoded.index, 42);
        assert_eq!(pk(&decoded.lb_pair), pk(&[5u8; 32]));
        assert_eq!(decoded.bins[3].amount_x, 999);
    }

    #[test]
    fn decode_position_v2_rejects_wrong_discriminator() {
        let mut bytes = vec![1u8; 8 + std::mem::size_of::<PositionV2>()];
        bytes[0..8].copy_from_slice(&[0; 8]);
        assert!(decode_position_v2(&bytes).is_err());
    }

    #[test]
    fn decode_position_v2_round_trips_fee_infos_and_bin_range() {
        let mut value: PositionV2 = Zeroable::zeroed();
        value.lower_bin_id = -10;
        value.upper_bin_id = 10;
        value.fee_infos[0].fee_x_pending = 123;
        value.fee_infos[1].fee_y_pending = 456;
        let mut bytes = POSITION_V2_DISCRIMINATOR.to_vec();
        bytes.extend_from_slice(bytemuck::bytes_of(&value));
        let decoded = decode_position_v2(&bytes).unwrap();
        assert_eq!(decoded.lower_bin_id, -10);
        assert_eq!(decoded.upper_bin_id, 10);
        let (fx, fy) = decoded.total_pending_fees();
        assert_eq!(fx, 123);
        assert_eq!(fy, 456);
    }
}
