# Meteora DLMM account & instruction layouts (Stage A)

Source of truth: `https://raw.githubusercontent.com/MeteoraAg/dlmm-sdk/main/idls/dlmm.json`
(IDL `lb_clmm` v0.12.0, program `LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo`), fetched live.
This is the canonical generated IDL in the same repo the design doc
(`D:\New folder\Claude outputs\Meteora DLMM Rust bot.md`) already cites — not
cross-checked against npm/`commons` because this is the single generated
source both of those derive from.

**Correction to the design doc's assumption:** `LbPair`, `BinArray` and
`PositionV2` are serialized with `"serialization": "bytemuck"`,
`"repr": {"kind": "c"}` — a `#[repr(C)]` struct with an 8-byte Anchor
discriminator in front, natural alignment, and explicit `_padding_*` fields
where the IDL declares them. They are **not Borsh**. Only instruction
*arguments* (`claim_fee2`, `remove_liquidity_by_range2`) are Borsh. Decoders
must mirror the field order below in a `#[repr(C)]` Rust struct and let the
compiler compute offsets — never hand-compute byte offsets.

The on-chain Anchor IDL account address (`create_with_seed(find_program_address(&[], program_id).0, "anchor:idl", program_id)`)
is the doc's own cross-check mechanism; it was not independently re-verified
this pass (moderate confidence only) — Task 2 below verifies it empirically
against a live pool before anything downstream trusts this file's layout.

## `LbPair` — discriminator `[33,11,49,98,181,101,177,13]`

Field order:

1. `parameters: StaticParameters` — `base_factor:u16, filter_period:u16, decay_period:u16, reduction_factor:u16, variable_fee_control:u32, max_volatility_accumulator:u32, min_bin_id:i32, max_bin_id:i32, protocol_share:u16, base_fee_power_factor:u8, function_type:u8, collect_fee_mode:u8, _padding:[u8;3]`
2. `v_parameters: VariableParameters` — `volatility_accumulator:u32, volatility_reference:u32, index_reference:i32, _padding:[u8;4], last_update_timestamp:i64, _padding_1:[u8;8]`
3. `bump_seed: [u8;1]`
4. `bin_step_seed: [u8;2]`
5. `pair_type: u8`
6. `active_id: i32`
7. `bin_step: u16`
8. `status: u8` (0=Enabled, 1=Disabled)
9. `require_base_factor_seed: u8`
10. `base_factor_seed: [u8;2]`
11. `activation_type: u8`
12. `creator_pool_on_off_control: u8`
13. `token_x_mint: Pubkey`
14. `token_y_mint: Pubkey`
15. `reserve_x: Pubkey`
16. `reserve_y: Pubkey`
17. `protocol_fee: ProtocolFee` — `amount_x:u64, amount_y:u64`
18. `_padding_1: [u8;32]`
19. `reward_infos: [RewardInfo;2]` — each `mint:Pubkey, vault:Pubkey, funder:Pubkey, reward_duration:u64, reward_duration_end:u64, reward_rate:u128, last_update_time:u64, cumulative_seconds_with_empty_liquidity_reward:u64`
20. `oracle: Pubkey`
21. `bin_array_bitmap: [u64;16]`
22. `last_updated_at: i64`
23. `_padding_2: [u8;32]`
24. `pre_activation_swap_address: Pubkey`
25. `base_key: Pubkey`
26. `activation_point: u64`
27. `pre_activation_duration: u64`
28. `_padding_3: [u8;8]`
29. `_padding_4: u64`
30. `creator: Pubkey`
31. `token_mint_x_program_flag: u8` (0=TokenProgram, 1=Token2022 — this is the plug-and-play token-program detection; no separate mint probe needed for this flag, though the mint account is still fetched for decimals/authorities)
32. `token_mint_y_program_flag: u8`
33. `version: u8`
34. `_reserved: [u8;21]`

## `BinArray` — discriminator `[92,142,92,220,5,148,70,181]`

`index:i64, version:u8, _padding_1:[u8;7], lb_pair:Pubkey, bins:[Bin;70]`

`Bin`: `amount_x:u64, amount_y:u64, price:u128, liquidity_supply:u128, fulfilled_order_amount_x:u64, fulfilled_order_amount_y:u64, limit_order_fee_ask_side:u64, limit_order_fee_bid_side:u64, fee_amount_x_per_token_stored:u128, fee_amount_y_per_token_stored:u128, open_order_amount:u64, total_processing_order_amount:u64, processed_order_remaining_amount:u64, order_age:u32, limit_order_ask_side:u8, _padding_1:[u8;3]`

PDA seeds (confirmed from the `initialize_bin_array` IDL entry):
`["bin_array", lb_pair_pubkey_bytes, index.to_le_bytes() (i64, 8 bytes)]`.
Each array covers 70 bins — not an assumption, a declared array length.

## `PositionV2` — discriminator `[117,176,212,199,245,180,133,182]`

`lb_pair:Pubkey, owner:Pubkey, liquidity_shares:[u128;70], reward_infos:[UserRewardInfo;70], fee_infos:[FeeInfo;70], lower_bin_id:i32, upper_bin_id:i32, last_updated_at:i64, total_claimed_fee_x_amount:u64, total_claimed_fee_y_amount:u64, total_claimed_rewards:[u64;2], operator:Pubkey, lock_release_point:u64, _padding_0:u8, fee_owner:Pubkey, version:u8, permissionless_operation_bits:u8, _reserved:[u8;85]`

`FeeInfo`: `fee_x_per_token_complete:u128, fee_y_per_token_complete:u128, fee_x_pending:u64, fee_y_pending:u64` — `fee_x_pending`/`fee_y_pending` are the claimable-fee numbers the compound-threshold policy reads.

`UserRewardInfo`: `reward_per_token_completes:[u128;2], reward_pendings:[u64;2]`

**Position is a plain keypair-created account, not a PDA** (no `pda` block
on the position account in any instruction, unlike `bin_array`). Discover via
`getProgramAccounts(DLMM_PROGRAM, filters: [{dataSize: <PositionV2 size>}, {memcmp: {offset: 8, bytes: owner_pubkey}}])`
for all of the wallet's positions, or add `{memcmp: {offset: 40, bytes: lb_pair}}`
to scope to one pool (discriminator occupies offset 0..8, `lb_pair` at 8..40, `owner` at 40..72).

## Instructions needed for Stage A

**`claim_fee2`** — discriminator `[112,191,101,171,28,144,127,187]`.
Accounts, in order: `lb_pair(w), position(w), sender(signer), reserve_x(w), reserve_y(w), user_token_x(w), user_token_y(w), token_x_mint, token_y_mint, token_program_x, token_program_y, memo_program(=MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr), event_authority(pda, seed "__event_authority"), program`.
Args (Borsh): `min_bin_id:i32, max_bin_id:i32, remaining_accounts_info:RemainingAccountsInfo`.

**`remove_liquidity_by_range2`** — discriminator `[204,2,195,145,53,145,145,205]`.
Accounts: `position(w), lb_pair(w), bin_array_bitmap_extension(w, optional), user_token_x(w), user_token_y(w), reserve_x(w), reserve_y(w), token_x_mint, token_y_mint, sender(signer), token_x_program, token_y_program, memo_program, event_authority(pda), program`.
Args: `from_bin_id:i32, to_bin_id:i32, bps_to_remove:u16, remaining_accounts_info:RemainingAccountsInfo`.

Both take `RemainingAccountsInfo{slices:Vec<RemainingAccountsSlice{accounts_type:AccountsType, length:u8}>}`
as a Borsh arg — separate from, and in addition to, the actual bin-array
accounts passed as transaction-level remaining accounts. `AccountsType`
variants: `TransferHookX, TransferHookY, TransferHookReward, TransferHookMultiReward(u8), TransferHookReferral`.
For pools with no transfer hooks on either mint, pass an empty `slices` vec;
the remaining-accounts list is then just the touched `BinArray` PDAs,
writable, in range order. (The design doc's 17-account count is for
`rebalance_liquidity`, Stage C only — irrelevant to these two instructions.)

## Open verification item carried into the plan

Fetching and diffing the on-chain Anchor IDL account against this file is
Task 2's own verification step, run against the real pool 1 CA before any
decoder output is trusted for guard/policy decisions. If the chain disagrees
with this file, this file is wrong and must be corrected before Task 3
proceeds — that gate is the point, not a formality.
