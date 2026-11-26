# Stage A Dry-Run Bot Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust loop that, given only a Meteora DLMM pool address (plug-and-play — no manual mint/bin-step/fee config), reads pool + position + price + authority state, decides whether it *would* compound fees or pull liquidity, builds and allow-list-gates and simulates the instruction, and logs the decision to a calibration log — without ever broadcasting a transaction. No swap capability exists anywhere in the codebase. No recenter logic (Stage B) and no `rebalance_liquidity` port (Stage C) are in scope.

**Architecture:** One poll loop per configured pool. Each cycle runs a strict pipeline — read state at `confirmed` commitment → fair price → guard → policy → build instructions → allow-list gate → simulate → log — with a `STOP` file check and a single-instance lock around the whole loop. Pool/mint/bin-step/fee parameters are never configured; they are decoded from the `LbPair` account the pool CA points to, per `docs/dlmm-account-layouts.md`.

**Tech Stack:** Rust 2024 edition, `solana-rpc-client` 4.2.2 (resolves to 4.4.1) + `solana-sdk` 5.0.0, `bytemuck` 1.25 (derive) for `#[repr(C)]` account decoding, `borsh` 1.8.1 for instruction args only, `reqwest` 0.13.5 (rustls, json) for Kraken/Pyth, `tokio` 1.54.1, `serde`/`serde_json`, `clap` 4.6 (derive), `chrono` 0.4 (serde), `anyhow`, `spl-associated-token-account` 8.0.0 (wallet ATA derivation), `solana-loader-v3-interface` 9.0.0 (`UpgradeableLoaderState`/program id for the guard's program-upgrade-authority read), dev-dependency `tempfile`. Confirmed: all of the above resolve together and the crate builds clean on Windows with rustc 1.100.0 (the stable toolchain required `rustup update` from 1.94.0 — solana 4.4.1-series crates need rustc ≥1.98.1).

**Spec:**
- `D:\New folder\Claude outputs\Meteora DLMM Rust bot.md` (design doc — policy numbers, guard thresholds, staging, allow-list rationale)
- `docs/dlmm-account-layouts.md` (this repo — verified account/instruction byte layouts; Task 2 adds the live on-chain cross-check the design doc calls for before anything downstream trusts it)

## Global Constraints

- Dry-run only: no function in this codebase broadcasts a transaction. (User-confirmed 2026-11-27 after a mid-task request to build live-send was raised against the standing "demo/paper only" rule and declined — stays dry-run.)
- No swap instruction anywhere, not even indirectly via a router.
- Allow-list is compiled in, not config: only the DLMM program's `claim_fee2` / `remove_liquidity_by_range2` discriminators, plus Compute Budget set-limit/set-price and idempotent ATA creation. Explicitly reject System Transfer, SPL Token Transfer/Approve/SetAuthority/CloseAccount.
- Every writable token/rent-destination account in a built instruction must equal the configured wallet or one of its associated token accounts.
- `STOP` file checked before every action; single-instance lock on the state directory; write-ahead intent file persisted before any send attempt (the send function doesn't exist yet, but the intent-write call site is wired in now so Stage B/C drop straight in).
- Bin-step, base fee, protocol share, mints, token-program flags: always read from the on-chain `LbPair`, never from config or CLI flags. The only required input per pool is its address.
- Decoder structs are `#[repr(C)]` + `bytemuck::Pod`/`Zeroable` (not Borsh) per `docs/dlmm-account-layouts.md` — letting `bytemuck`'s derive fail the build on any accidental implicit padding is treated as a feature, not an obstacle.

## Review Focus

- Pool CA resolves to an account that isn't a live `LbPair` (wrong discriminator, wrong owner program, wrong length, or simply doesn't exist) — must return a clear error and refuse to proceed, never panic or decode garbage. (Task 3)
- Either mint carries an active transfer hook or an unrecognized Token-2022 extension — must be detected at discovery and refuse to build `claim_fee2`/`remove_liquidity_by_range2` for that pool rather than silently sending an incomplete remaining-accounts list. (Task 3)
- Fewer than 3 valid price votes remain after staleness/outlier/spread filtering (including the case where Pyth alone is left) — must yield "no fair price" and skip the cycle's action, never fall back to 1–2 sources silently. (Task 4)
- Wallet holds zero positions on the pool (nothing to claim or pull) — pipeline must no-op cleanly for that pool, not error or panic. (Task 9)
- `STOP` file appears, or a second instance is started against the same state directory, mid-run — must block before any instruction is built, not just before a (nonexistent) send. (Task 1, exercised end-to-end in Task 9)

---

## Task 1: Project scaffold, config, and state files

**Files:**
- Modify: `Cargo.toml` (already scaffolded with pinned deps above)
- Create: `src/config.rs`
- Create: `src/state_files.rs`
- Test: `src/state_files.rs` (inline `#[cfg(test)]` module)

**Interfaces:**
- Produces: `Config { rpc_url: String, pools: Vec<solana_sdk::pubkey::Pubkey>, wallet: solana_sdk::pubkey::Pubkey, state_dir: std::path::PathBuf, poll_interval_secs: u64 }`, `Config::parse_args() -> Config`
- Produces: `struct Lock(std::fs::File)`, `Lock::acquire(state_dir: &Path) -> anyhow::Result<Lock>`
- Produces: `fn stop_requested(state_dir: &Path) -> bool`
- Produces: `#[derive(serde::Serialize)] struct IntentRecord { timestamp: chrono::DateTime<chrono::Utc>, pool: Pubkey, action: String, instruction_summary: String }`, `fn write_intent(state_dir: &Path, intent: &IntentRecord) -> anyhow::Result<PathBuf>`

- [ ] **Step 1: Write failing tests for `state_files.rs`**

```rust
#[test]
fn stop_requested_false_when_absent() { /* tempdir, no STOP file -> false */ }
#[test]
fn stop_requested_true_when_present() { /* tempdir, create "STOP" file -> true */ }
#[test]
fn lock_acquire_twice_fails() {
    let dir = tempfile::tempdir().unwrap();
    let _first = Lock::acquire(dir.path()).unwrap();
    assert!(Lock::acquire(dir.path()).is_err());
}
#[test]
fn write_intent_round_trips() {
    // write_intent, then read the file back and serde_json::from_str it,
    // assert fields match what was passed in
}
```

- [ ] **Step 2: Run `cargo test state_files` and confirm all four fail to compile/fail** (module doesn't exist yet)

- [ ] **Step 3: Add `tempfile` as a dev-dependency (`cargo add --dev tempfile`), then implement `state_files.rs`**

Use `std::fs::OpenOptions::new().write(true).create_new(true)` on a fixed `state_dir.join(".lock")` path for `Lock::acquire` (fails with `AlreadyExists` if another instance holds it); implement `Drop` for `Lock` to remove the file. `stop_requested` checks `state_dir.join("STOP").exists()`. `write_intent` serializes `IntentRecord` to `state_dir.join("intents").join("<timestamp>-<pool>.json")`, creating the `intents` dir if missing.

- [ ] **Step 4: Run `cargo test state_files` and confirm all pass**

- [ ] **Step 5: Implement `config.rs` with `clap::Parser`**

Fields: `--rpc-url` (required), `--pool` (repeatable, 1–2 values, the plug-and-play input — just addresses), `--wallet` (required, pubkey only, read-only — never a keypair path), `--state-dir` (default `./state`), `--poll-interval-secs` (default `30`, matching the design doc's 30s poll staleness window). Parse pubkey strings with `Pubkey::from_str`, erroring clearly on malformed input.

- [ ] **Step 6: `cargo build` and confirm it compiles with no warnings about unused new code**

- [ ] **Step 7: Commit**

```bash
git init
git add -A
git commit -m "feat: project scaffold, CLI config, and dry-run state files"
```

---

## Task 2: DLMM account decoding and PDA derivation

**Files:**
- Create: `src/dlmm/mod.rs`
- Create: `src/dlmm/accounts.rs`
- Create: `src/dlmm/pda.rs`
- Create: `examples/verify_idl.rs` (manual, one-shot: fetches the on-chain Anchor IDL account for the live DLMM program and diffs its decompressed JSON against `docs/dlmm-account-layouts.md` by eye — not part of the automated test suite, run once against mainnet before Task 3 is trusted)
- Test: `src/dlmm/accounts.rs`, `src/dlmm/pda.rs` (inline `#[cfg(test)]`)

**Interfaces:**
- Produces: `pub const DLMM_PROGRAM_ID: Pubkey` (`LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo`)
- Produces: `#[repr(C)] #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)] pub struct LbPair { .. }`, `pub struct BinArray { .. }`, `pub struct Bin { .. }`, `pub struct PositionV2 { .. }`, `pub struct FeeInfo { .. }`, `pub struct UserRewardInfo { .. }` — exact field order and types from `docs/dlmm-account-layouts.md`
- Produces: `fn decode_lb_pair(data: &[u8]) -> anyhow::Result<LbPair>`, `fn decode_bin_array(data: &[u8]) -> anyhow::Result<BinArray>`, `fn decode_position_v2(data: &[u8]) -> anyhow::Result<PositionV2>` — each checks the 8-byte discriminator from `docs/dlmm-account-layouts.md` and the exact expected length before calling `bytemuck::try_from_bytes`, returning `Err` (never panicking) on any mismatch
- Produces: `fn bin_array_pda(lb_pair: &Pubkey, index: i64) -> Pubkey`, `fn event_authority_pda() -> Pubkey`

- [ ] **Step 1: Write failing layout tests in `accounts.rs`**

```rust
#[test]
fn lb_pair_has_no_implicit_padding() {
    // bytemuck's derive macro already refuses to compile if there is any;
    // this test just asserts the known total size so a future accidental
    // field edit is caught: assert_eq!(std::mem::size_of::<LbPair>(), <N>);
    // (N computed once the struct is written, not guessed up front)
}
#[test]
fn decode_lb_pair_rejects_wrong_discriminator() {
    let mut bytes = vec![0u8; 8 + std::mem::size_of::<LbPair>()];
    bytes[0..8].copy_from_slice(&[0,0,0,0,0,0,0,0]); // wrong
    assert!(decode_lb_pair(&bytes).is_err());
}
#[test]
fn decode_lb_pair_rejects_wrong_length() {
    assert!(decode_lb_pair(&[33,11,49,98,181,101,177,13]).is_err()); // discriminator only, no body
}
#[test]
fn decode_lb_pair_round_trips_active_id_and_mints() {
    // build an LbPair value with Zeroable::zeroed(), set active_id, bin_step,
    // token_x_mint, token_y_mint to known values, bytemuck::bytes_of it,
    // prepend the real discriminator, decode, assert the same fields read back
}
```

- [ ] **Step 2: Run `cargo test dlmm::accounts` and confirm failure (module/types don't exist)**

- [ ] **Step 3: Implement the structs and `decode_*` functions** exactly per `docs/dlmm-account-layouts.md`'s field lists; `decode_bin_array` and `decode_position_v2` get the analogous discriminator/length/round-trip tests before being implemented (same pattern as Step 1, not re-listed in full here)

- [ ] **Step 4: Run `cargo test dlmm::accounts` and confirm all pass**

- [ ] **Step 5: Write failing tests in `pda.rs`**

```rust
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
    // recompute via Pubkey::find_program_address(&[b"bin_array", lb_pair.as_ref(), &5i64.to_le_bytes()], &DLMM_PROGRAM_ID)
    // directly in the test and assert it equals bin_array_pda(&lb_pair, 5) —
    // pins the seed construction, not just determinism
}
```

- [ ] **Step 6: Run, confirm failure, implement `bin_array_pda`/`event_authority_pda`, run again and confirm pass**

- [ ] **Step 7: Write `examples/verify_idl.rs`**

Takes `--rpc-url` and `--program-id` (defaulting to `DLMM_PROGRAM_ID`), derives the Anchor IDL account address (`create_with_seed(find_program_address(&[], program_id).0, "anchor:idl", program_id)`), fetches it, decompresses (zlib) the `data` field, and prints the resulting JSON to stdout for manual diffing against `docs/dlmm-account-layouts.md`. Not run automatically — this is the design doc's own "verification step, before any Rust byte is sent," done manually once per session against the real pool before Task 3's output is trusted for guard/policy decisions.

- [ ] **Step 8: Run `cargo run --example verify_idl -- --rpc-url <mainnet RPC>` once, by hand, and confirm the printed IDL agrees with `docs/dlmm-account-layouts.md`'s field lists; note the result (agree / discrepancy + fix) in this plan file's checklist before continuing**

- [ ] **Step 9: Commit**

```bash
git add -A
git commit -m "feat: DLMM account decoding (bytemuck) and PDA derivation"
```

---

## Task 3: RPC wrapper and plug-and-play pool discovery

**Files:**
- Create: `src/solana_client.rs`
- Create: `src/discovery.rs`
- Test: `src/discovery.rs` (inline, against a fake RPC trait — no live network in the automated suite)

**Interfaces:**
- Consumes: `DLMM_PROGRAM_ID`, `decode_lb_pair`, `decode_bin_array`, `decode_position_v2`, `bin_array_pda` (Task 2)
- Produces: `trait AccountFetcher { fn get_account(&self, pubkey: &Pubkey) -> anyhow::Result<Option<solana_sdk::account::Account>>; fn get_multiple_accounts(&self, pubkeys: &[Pubkey]) -> anyhow::Result<Vec<Option<solana_sdk::account::Account>>>; fn get_program_accounts(&self, program: &Pubkey, filters: Vec<ProgramAccountFilter>) -> anyhow::Result<Vec<(Pubkey, solana_sdk::account::Account)>>; }` implemented by `struct RpcFetcher(solana_rpc_client::RpcClient)` for real use and by a `FakeFetcher` (test-only, backed by a `HashMap<Pubkey, Account>`) for tests
- Produces: `struct MintInfo { program: Pubkey, decimals: u8, mint_authority: Option<Pubkey>, freeze_authority: Option<Pubkey>, supply: u64, has_unrecognized_extension: bool }`, `fn decode_mint(data: &[u8], owner_program: &Pubkey) -> anyhow::Result<MintInfo>`
- Produces: `struct PoolSnapshot { address: Pubkey, lb_pair: dlmm::accounts::LbPair, token_x: MintInfo, token_y: MintInfo, bin_arrays: Vec<(i64, dlmm::accounts::BinArray)>, positions: Vec<(Pubkey, dlmm::accounts::PositionV2)> }`
- Produces: `fn discover_pool(fetcher: &dyn AccountFetcher, pool: Pubkey, wallet: Pubkey) -> anyhow::Result<PoolSnapshot>`

- [ ] **Step 1: Write failing tests in `discovery.rs` using a `FakeFetcher`**

```rust
#[test]
fn discover_pool_errors_on_non_lb_pair_account() {
    // FakeFetcher seeded with an account at `pool` whose data doesn't start
    // with the LbPair discriminator -> discover_pool returns Err, no panic
}
#[test]
fn discover_pool_errors_when_pool_account_missing() {
    // FakeFetcher with nothing at `pool` -> get_account returns None -> Err
}
#[test]
fn discover_pool_flags_unrecognized_mint_extension() {
    // FakeFetcher seeded with a well-formed LbPair whose token_x mint account
    // owner is the Token-2022 program and carries extension bytes beyond the
    // base 82, with a type tag this code doesn't recognize ->
    // token_x.has_unrecognized_extension == true
}
#[test]
fn discover_pool_returns_empty_positions_for_wallet_with_none() {
    // FakeFetcher's get_program_accounts returns an empty vec for the
    // position filter -> PoolSnapshot.positions is empty, Ok(..), not Err
}
#[test]
fn discover_pool_reads_mints_bin_step_and_fee_from_chain_only() {
    // seed a complete synthetic LbPair + two Mint accounts + bin arrays,
    // assert the returned PoolSnapshot's token_x_mint/token_y_mint/bin_step
    // equal exactly what was encoded on-chain -- nothing hardcoded or
    // defaulted by discover_pool itself
}
```

- [ ] **Step 2: Run `cargo test discovery` and confirm failure**

- [ ] **Step 3: Implement `decode_mint`** — standard SPL Mint base layout (`mint_authority: COption<Pubkey>` 36B, `supply: u64` 8B, `decimals: u8` 1B, `is_initialized: bool` 1B, `freeze_authority: COption<Pubkey>` 36B = 82B total, stable prefix for both token programs); if `owner_program` is Token-2022 and `data.len() > 82`, scan the TLV extension bytes and set `has_unrecognized_extension = true` for any extension type other than a short allow-list (e.g. none allow-listed yet for Stage A — any Token-2022 extension present sets the flag true, per the design doc's "refuse unrevoked transfer hooks and unsupported extensions")

- [ ] **Step 4: Implement `RpcFetcher` over `solana_rpc_client::RpcClient`** at `CommitmentConfig::confirmed()`, and `discover_pool`: fetch `LbPair` via `decode_lb_pair`; fetch both mints via `decode_mint`; compute the bin-array indices covering `active_id` (one array each side is enough for Stage A's read/guard/compound/pull needs — recentring's wider-range math is Stage B) via `bin_array_pda` and fetch+decode them; fetch wallet positions via `get_program_accounts` with filters `dataSize = size_of::<PositionV2>() + 8` and `memcmp(offset 40, lb_pair)`, decoding each with `decode_position_v2`

- [ ] **Step 5: Run `cargo test discovery` and confirm all pass**

- [ ] **Step 6: Commit**

```bash
git add -A
git commit -m "feat: RPC wrapper and plug-and-play pool discovery from a pool address"
```

---

## Task 4: Fair price engine

**Files:**
- Create: `src/price.rs`
- Test: `src/price.rs` (inline; the filtering/median logic is pure and fully unit-testable without network, per real HTTP calls get one manual smoke step)

**Interfaces:**
- Produces: `struct PriceQuote { price: f64, observed_at: chrono::DateTime<chrono::Utc>, venue: String, confidence_bps: Option<u32> }`
- Produces: `enum FairPriceResult { Price(f64), NoFairPrice { reason: String } }`
- Produces: `fn fair_price(quotes: &[PriceQuote], now: chrono::DateTime<chrono::Utc>, max_age: chrono::Duration) -> FairPriceResult` (pure function, the tested core)
- Produces: `trait PriceVenue { fn fetch(&self, pair: &str) -> anyhow::Result<PriceQuote>; }`, `struct KrakenVenue`, `struct PythVenue` (real `reqwest` calls, thin, not unit-tested — exercised by Step 6's manual run)

- [ ] **Step 1: Write failing tests for `fair_price`, using the design doc's exact thresholds**

```rust
#[test]
fn drops_stale_quotes_beyond_max_age() {
    // 3 quotes, one older than max_age -> treated as if absent; if that
    // drops the count below 3, expect NoFairPrice
}
#[test]
fn rejects_outliers_beyond_max_0_5pct_or_3x_mad() {
    // 4 quotes clustered near 100, one at 110 -> outlier excluded;
    // remaining 3 -> Price(median of the 3)
}
#[test]
fn rejects_when_spread_exceeds_0_5pct() {
    // all quotes pairwise within filter but overall spread > 0.5% -> NoFairPrice
}
#[test]
fn pyth_counts_as_one_vote_and_high_confidence_is_rejected() {
    // two Kraken-like quotes agreeing + one Pyth quote with confidence_bps > 50 (0.5%)
    // -> Pyth quote excluded; only 2 votes remain -> NoFairPrice (need 3)
}
#[test]
fn fewer_than_three_votes_after_filtering_yields_no_fair_price() {
    // 2 fresh agreeing quotes, nothing else -> NoFairPrice regardless of agreement
}
#[test]
fn three_agreeing_fresh_quotes_yield_price() {
    // straightforward pass case -> Price(median)
}
```

- [ ] **Step 2: Run `cargo test price::fair_price` and confirm failure**

- [ ] **Step 3: Implement `fair_price`** per the design doc's fair-price row: drop quotes older than `max_age`; compute median and MAD of the remainder; drop any quote deviating more than `max(0.5%, 3×MAD)` from the median; drop any Pyth quote with `confidence_bps > 50`; if fewer than 3 quotes remain, `NoFairPrice`; if max-min spread among survivors exceeds 0.5% of median, `NoFairPrice`; else `Price(median of survivors)`

- [ ] **Step 4: Run `cargo test price::fair_price` and confirm all pass**

- [ ] **Step 5: Implement `KrakenVenue` (`https://api.kraken.com/0/public/Ticker?pair=...`) and `PythVenue` (Hermes `https://hermes.pyth.network/v2/price_feeds?query=...` + the price endpoint) behind the `PriceVenue` trait**, mapping confidence to `confidence_bps` for Pyth and `None` for Kraken

- [ ] **Step 6: Manually run a small throwaway `cargo run --example price_smoke` (or `cargo test -- --ignored` style) hitting both real endpoints once and eyeball the output** — network-dependent, not part of `cargo test`

- [ ] **Step 7: Commit**

```bash
git add -A
git commit -m "feat: fair price engine (median/outlier/spread/Pyth-as-one-vote)"
```

---

## Task 5: Guard (authority baseline + peg bands)

**Files:**
- Create: `src/guard.rs`
- Test: `src/guard.rs` (inline)

**Interfaces:**
- Consumes: `MintInfo` (Task 3), state persistence pattern from `state_files.rs` (Task 1, via `serde_json` to a file under `state_dir`)
- Produces: `struct AuthoritySnapshot { mint_x_authority: Option<Pubkey>, mint_x_freeze: Option<Pubkey>, mint_y_authority: Option<Pubkey>, mint_y_freeze: Option<Pubkey>, program_upgrade_authority: Option<Pubkey> }`
- Produces: `struct AuthorityBaseline { snapshot: AuthoritySnapshot, captured_at: chrono::DateTime<chrono::Utc> }`, `fn load_or_capture_baseline(state_dir: &Path, pool: &Pubkey, current: &AuthoritySnapshot) -> anyhow::Result<AuthorityBaseline>` (reads `state_dir/guard/<pool>.json` if present, else writes `current` as the new baseline and returns it)
- Produces: `enum GuardAction { Normal, WarnAndWiden, PullExposedSide, FullPullAndHalt }`
- Produces: `fn evaluate_guard(baseline: &AuthorityBaseline, current: &AuthoritySnapshot, price_deviation_pct: f64, deviation_duration_secs: u64) -> GuardAction`

- [ ] **Step 1: Write failing tests for `evaluate_guard`**

```rust
#[test]
fn authority_change_forces_full_pull_and_halt_immediately() {
    // baseline.snapshot.mint_x_authority != current.mint_x_authority,
    // price_deviation_pct = 0.0 -> still FullPullAndHalt
}
#[test]
fn under_1pct_is_normal() { /* 0.5%, any duration -> Normal */ }
#[test]
fn one_to_two_pct_for_30s_warns_and_widens() { /* 1.5%, 35s -> WarnAndWiden */ }
#[test]
fn two_pct_for_60s_pulls_exposed_side() { /* 2.1%, 65s -> PullExposedSide */ }
#[test]
fn three_point_five_pct_pulls_exposed_side_instantly() { /* 3.6%, 1s -> PullExposedSide */ }
#[test]
fn five_pct_for_2min_fully_pulls_and_halts() { /* 5.1%, 125s -> FullPullAndHalt */ }
```

- [ ] **Step 2: Run `cargo test guard::evaluate_guard` and confirm failure**

- [ ] **Step 3: Implement `evaluate_guard`** exactly per the design doc's peg-band row (1%/30s warn-widen; 2%/60s or 3.5% instant pull-exposed-side; 5%/2min full-pull-halt; authority change always forces `FullPullAndHalt` regardless of price)

- [ ] **Step 4: Run `cargo test guard::evaluate_guard` and confirm all pass**

- [ ] **Step 5: Write a failing test for `load_or_capture_baseline`** (tempdir: first call with no existing file captures and persists `current`; second call with a *different* `current` still returns the *original* persisted baseline, proving it doesn't silently re-baseline)

- [ ] **Step 6: Implement `load_or_capture_baseline`, run the test, confirm pass**

- [ ] **Step 7: Commit**

```bash
git add -A
git commit -m "feat: authority-baseline and peg-band guard"
```

---

## Task 6: Policy (compound threshold + cooldown bookkeeping)

**Files:**
- Create: `src/policy.rs`
- Test: `src/policy.rs` (inline)

**Interfaces:**
- Produces: `fn compound_threshold_lamports(tx_cost_lamports: u64, daily_yield_bps: u32, horizon_days: f64, position_value_lamports: u64) -> u64`
- Produces: `fn should_compound(pending_fee_value_lamports: u64, threshold_lamports: u64) -> bool`
- Produces: `struct CooldownTracker { last_action: std::collections::HashMap<Pubkey, chrono::DateTime<chrono::Utc>> }`, `fn record_action(&mut self, pool: Pubkey, now: chrono::DateTime<chrono::Utc>)`, `fn in_cooldown(&self, pool: &Pubkey, now: chrono::DateTime<chrono::Utc>, cooldown_hours: i64) -> bool`, plus `fn save(&self, state_dir: &Path) -> anyhow::Result<()>` / `fn load(state_dir: &Path) -> anyhow::Result<Self>` (JSON file, empty map if absent)

- [ ] **Step 1: Write a failing golden test for `compound_threshold_lamports` using the design doc's own worked example**

```rust
#[test]
fn matches_design_doc_worked_example() {
    // c = 0.001 SOL = 1_000_000 lamports, y = 0.5%/day = 50 bps,
    // T_h = 5.0 days, position_value = 10 SOL = 10_000_000_000 lamports
    // doc says result = 0.04 SOL = 40_000_000 lamports (0.4% of 10 SOL)
    let threshold = compound_threshold_lamports(1_000_000, 50, 5.0, 10_000_000_000);
    assert_eq!(threshold, 40_000_000);
}
#[test]
fn twenty_x_tx_cost_wins_when_larger() {
    // tiny position_value so c/(y*T_h) is small -> threshold == 20 * tx_cost_lamports
}
```

- [ ] **Step 2: Run `cargo test policy::compound_threshold` and confirm failure**

- [ ] **Step 3: Implement `compound_threshold_lamports`** as `max(c / (y_frac * horizon_days) * position_value_lamports / position_value_lamports... )` — concretely: `let c_over_yth = (tx_cost_lamports as f64 / (daily_yield_bps as f64 / 10_000.0 * horizon_days)) as u64;` wait — the doc's formula is on *fee rate*, not lamports directly; re-derive from the worked example (c=0.001 SOL, y=0.5%/day, T_h=5d → c/(y·T_h) = 0.001/(0.005·5) = 0.04 SOL) and implement that exact ratio in lamports, independent of `position_value_lamports` for this term; use `position_value_lamports` only to express the doc's "0.4% of 10 SOL" cross-check in the test comment, not as a second formula input. Return `max(c_over_yth, 20 * tx_cost_lamports)`.

- [ ] **Step 4: Run `cargo test policy::compound_threshold` and confirm pass**

- [ ] **Step 5: Write failing tests for `CooldownTracker`** (fresh tracker: `in_cooldown` false for any pool; after `record_action`, `in_cooldown` true immediately and false once `now` is past the 24h/`cooldown_hours` window; `save`/`load` round-trips the map via a tempdir)

- [ ] **Step 6: Implement `CooldownTracker`, run tests, confirm pass**

- [ ] **Step 7: Implement `should_compound`** (trivial: `pending_fee_value_lamports >= threshold_lamports`) with its own one-line test

- [ ] **Step 8: Commit**

```bash
git add -A
git commit -m "feat: compound threshold and cooldown/cap policy"
```

---

## Task 7: Instruction building and the allow-list gate

**Files:**
- Create: `src/dlmm/instructions.rs`
- Create: `src/allowlist.rs`
- Test: `src/dlmm/instructions.rs`, `src/allowlist.rs` (inline)

**Interfaces:**
- Consumes: `DLMM_PROGRAM_ID`, `bin_array_pda`, `event_authority_pda` (Task 2), `PoolSnapshot` (Task 3)
- Produces: `fn build_claim_fee2(pool: &PoolSnapshot, position: &Pubkey, wallet: &Pubkey, min_bin_id: i32, max_bin_id: i32) -> solana_sdk::instruction::Instruction`
- Produces: `fn build_remove_liquidity_by_range2(pool: &PoolSnapshot, position: &Pubkey, wallet: &Pubkey, from_bin_id: i32, to_bin_id: i32, bps_to_remove: u16) -> solana_sdk::instruction::Instruction`
- Produces: `const CLAIM_FEE2_DISCRIMINATOR: [u8; 8]`, `const REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR: [u8; 8]` (values from `docs/dlmm-account-layouts.md`)
- Produces: `#[derive(Debug)] enum AllowlistViolation { DisallowedProgram(Pubkey), DisallowedDiscriminator([u8;8]), DisallowedDestination(Pubkey), ForbiddenInstruction(&'static str) }`
- Produces: `fn check_instruction(ix: &solana_sdk::instruction::Instruction, wallet: &Pubkey, wallet_atas: &[Pubkey]) -> Result<(), AllowlistViolation>`, `fn check_transaction(ixs: &[solana_sdk::instruction::Instruction], wallet: &Pubkey, wallet_atas: &[Pubkey]) -> Result<(), AllowlistViolation>`

- [ ] **Step 1: Write failing tests for `build_claim_fee2` / `build_remove_liquidity_by_range2`**

```rust
#[test]
fn claim_fee2_has_correct_discriminator_and_account_count() {
    // build against a synthetic PoolSnapshot; assert ix.data[0..8] ==
    // CLAIM_FEE2_DISCRIMINATOR and ix.accounts.len() == 14 (per docs/dlmm-account-layouts.md)
}
#[test]
fn remove_liquidity_by_range2_has_correct_discriminator_and_account_count() {
    // assert ix.data[0..8] == REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR,
    // ix.accounts.len() == 15
}
```

- [ ] **Step 2: Run, confirm failure, implement both builders exactly per `docs/dlmm-account-layouts.md`'s account-order lists, Borsh-encoding args with an empty `RemainingAccountsInfo{slices: vec![]}` for pools with no transfer hooks (checked by `MintInfo::has_unrecognized_extension` before calling these — enforced in Task 9's pipeline, not inside the builder itself)**

- [ ] **Step 3: Run, confirm pass**

- [ ] **Step 4: Write failing tests for the allow-list**

```rust
#[test]
fn allows_claim_fee2_and_remove_liquidity_by_range2() { /* both builders' output passes check_instruction */ }
#[test]
fn allows_compute_budget_instructions() { /* set_compute_unit_limit / set_compute_unit_price pass */ }
#[test]
fn rejects_system_transfer() {
    let ix = solana_sdk::system_instruction::transfer(&wallet, &Pubkey::new_unique(), 1);
    assert!(matches!(check_instruction(&ix, &wallet, &[]), Err(AllowlistViolation::ForbiddenInstruction(_))));
}
#[test]
fn rejects_spl_token_transfer_and_set_authority() { /* construct via spl-token-ish raw Instruction with the real program id + discriminator byte, assert rejected */ }
#[test]
fn rejects_destination_account_not_owned_by_wallet() {
    // take a valid claim_fee2 instruction, swap its user_token_x AccountMeta
    // pubkey for an unrelated address not in wallet_atas -> rejected
}
```

- [ ] **Step 5: Run, confirm failure**

- [ ] **Step 6: Implement `check_instruction`/`check_transaction`**: program id must be `DLMM_PROGRAM_ID` or the Compute Budget program; if DLMM, discriminator (first 8 bytes of `ix.data`) must be `CLAIM_FEE2_DISCRIMINATOR` or `REMOVE_LIQUIDITY_BY_RANGE2_DISCRIMINATOR`; every `AccountMeta{is_writable: true, ..}` pubkey that is a token account or rent destination must equal `wallet` or appear in `wallet_atas`; separately and unconditionally, reject if the instruction's program id matches the System Program with a Transfer discriminator, or the SPL Token/Token-2022 program ids with Transfer/Approve/SetAuthority/CloseAccount discriminators — this check runs even though such programs are already outside the allow-list, per the design doc's "reject explicitly" belt-and-suspenders requirement

- [ ] **Step 7: Run, confirm all pass**

- [ ] **Step 8: Commit**

```bash
git add -A
git commit -m "feat: claim-fee/remove-liquidity instruction builders and allow-list gate"
```

---

## Task 8: Calibration log

**Files:**
- Create: `src/calibration_log.rs`
- Test: `src/calibration_log.rs` (inline)

**Interfaces:**
- Produces: `#[derive(serde::Serialize)] struct ActionRecord { timestamp: chrono::DateTime<chrono::Utc>, pool: Pubkey, action_kind: String, fees_claimed_x: Option<u64>, fees_claimed_y: Option<u64>, rent_refundable_lamports: Option<u64>, new_bin_arrays_created: u32, slippage_vs_mid_bps: Option<f64>, time_out_of_range_secs: Option<u64>, simulated: bool, simulation_error: Option<String> }`
- Produces: `struct CalibrationLogger { path: std::path::PathBuf }`, `fn log_action(&self, record: &ActionRecord) -> anyhow::Result<()>`

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn log_action_appends_one_jsonl_line_per_call() {
    // tempdir; log two records; read the file; assert 2 lines, each
    // serde_json::from_str::<ActionRecord>() successfully
}
#[test]
fn log_action_creates_parent_dir_if_missing() { /* path under a non-existent subdir still works */ }
```

- [ ] **Step 2: Run, confirm failure**

- [ ] **Step 3: Implement `CalibrationLogger::log_action`** using `OpenOptions::new().create(true).append(true)` and one `serde_json::to_string(record)` + `\n` per call

- [ ] **Step 4: Run, confirm pass**

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat: JSONL calibration log"
```

---

## Task 9: Pipeline orchestration and main loop

**Files:**
- Create: `src/pipeline.rs`
- Modify: `src/main.rs`
- Test: `src/pipeline.rs` (inline, using the `AccountFetcher`/`FakeFetcher` from Task 3 and a fake `PriceVenue` pair)

**Interfaces:**
- Consumes: everything produced by Tasks 1–8
- Produces: `enum CycleOutcome { NoPositions, NoFairPrice, GuardHalted(GuardAction), WouldCompound(ActionRecord), WouldPull(ActionRecord), NoActionNeeded }`
- Produces: `fn run_cycle(fetcher: &dyn AccountFetcher, venues: &[Box<dyn PriceVenue>], cfg: &Config, pool: Pubkey, logger: &CalibrationLogger, cooldowns: &mut CooldownTracker) -> anyhow::Result<CycleOutcome>`

- [ ] **Step 1: Write failing end-to-end tests for `run_cycle`**

```rust
#[test]
fn full_cycle_logs_would_compound_when_pending_fees_exceed_threshold() {
    // FakeFetcher seeded with a well-formed pool + one position whose
    // fee_infos pending fees exceed compound_threshold_lamports for the
    // configured tx-cost/yield/horizon inputs; fake price venues return 3
    // agreeing quotes; guard baseline == current (no authority change,
    // 0% deviation) -> assert matches!(outcome, CycleOutcome::WouldCompound(_))
    // and that exactly one line was appended to the calibration log
}
#[test]
fn full_cycle_halts_on_guard_before_building_any_instruction() {
    // authority change between baseline and current -> GuardHalted(FullPullAndHalt),
    // and assert the allow-list / instruction-building code path was never reached
    // (simplest proof: CycleOutcome::GuardHalted carries no ActionRecord, and a
    // spy counter incremented inside build_claim_fee2/build_remove_liquidity_by_range2
    // stays at zero)
}
#[test]
fn full_cycle_returns_no_fair_price_and_takes_no_action() {
    // only 2 price votes -> CycleOutcome::NoFairPrice, no log line written
}
#[test]
fn full_cycle_with_zero_positions_is_a_clean_no_op() {
    // PoolSnapshot.positions empty -> CycleOutcome::NoPositions, Ok(..), no panic
}
#[test]
fn full_cycle_never_calls_a_send_function() {
    // structural: grep src/ for any identifier containing "send_transaction"
    // or "send_and_confirm" outside this test file and outside a comment;
    // assert the search finds nothing. This is the strongest guarantee
    // Stage A offers and is worth asserting in code, not just by omission.
}
```

- [ ] **Step 2: Run, confirm failure**

- [ ] **Step 3: Implement `run_cycle`** wiring, in order: `discover_pool` → if no positions, `NoPositions`; fetch authority snapshot — mint authorities come from `PoolSnapshot`'s `MintInfo`; program upgrade authority comes from `get_account` on the standard BPF Loader Upgradeable `ProgramData` PDA, `Pubkey::find_program_address(&[DLMM_PROGRAM_ID.as_ref()], &solana_loader_v3_interface::ID)`, decoded with `solana_loader_v3_interface::state::UpgradeableLoaderState`'s `ProgramData` variant (standard Solana layout, not Meteora-specific — no entry needed in `docs/dlmm-account-layouts.md`) — and `load_or_capture_baseline`/`evaluate_guard` → if not `Normal`, `GuardHalted` (no further steps); fetch quotes from all `venues`, compute `fair_price` → if `NoFairPrice`, return it (no further steps); compute `compound_threshold_lamports` and check `should_compound` against the position(s)' pending fees → if due and not `cooldowns.in_cooldown`, derive `wallet_atas` via `spl_associated_token_account::get_associated_token_address_with_program_id` for `token_x_mint`/`token_y_mint` under each mint's own `MintInfo.program`, then `build_claim_fee2`, `check_instruction(.., &wallet_atas)`, `simulate_transaction` via the fetcher's underlying RPC, `write_intent`, `logger.log_action`, `cooldowns.record_action`, return `WouldCompound`; else if `GuardAction` called for a pull, analogous path through `build_remove_liquidity_by_range2`; else `NoActionNeeded`

- [ ] **Step 4: Run, confirm all pass, including the structural grep test**

- [ ] **Step 5: Implement `main.rs`**: `Config::parse_args()`, `Lock::acquire(&cfg.state_dir)`, construct `RpcFetcher`, `KrakenVenue`+`PythVenue`, `CalibrationLogger`, `CooldownTracker::load`; loop: `if stop_requested(&cfg.state_dir) { break }`, for each `pool in &cfg.pools { run_cycle(..) }`, log outcomes to stdout, `cooldowns.save(&cfg.state_dir)`, `tokio::time::sleep(Duration::from_secs(cfg.poll_interval_secs))`

- [ ] **Step 6: `cargo build --release` and confirm a clean build**

- [ ] **Step 7: Manual smoke run**: `cargo run -- --rpc-url <mainnet RPC> --pool GgoFghiA6Ca7YNmG6dRxwKQWkZhRK8ND47EREz46arot --wallet <any pubkey, e.g. the pool's own creator for a read-only first pass> --state-dir ./state` for a few cycles; confirm the calibration log and stdout output make sense, and that it settles the handover's open item #1 (which mint `GgoFghiA...` actually holds) by printing the discovered `token_x_mint`/`token_y_mint` directly from chain

- [ ] **Step 8: Commit**

```bash
git add -A
git commit -m "feat: Stage A pipeline orchestration and main loop"
```
