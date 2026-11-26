//! One dry-run cycle: read -> fair price -> guard -> policy -> build ->
//! allow-list gate -> simulate -> log. No function in this module (or
//! anywhere in this codebase) broadcasts a transaction.

use anyhow::Result;
use chrono::Utc;
use solana_sdk::pubkey::Pubkey;
use std::path::Path;

use crate::allowlist::check_instruction;
use crate::calibration_log::{ActionRecord, CalibrationLogger};
use crate::dlmm::instructions::{build_claim_fee2, ClaimFee2Accounts};
use crate::discovery::discover_pool;
use crate::guard::{evaluate_guard, load_or_capture_baseline, AuthoritySnapshot, GuardAction};
use crate::policy::{compound_threshold_lamports, should_compound, CooldownTracker};
use crate::price::{fair_price, FairPriceResult, PriceVenue};
use crate::solana_client::AccountFetcher;
use crate::state_files::{write_intent, IntentRecord};

pub struct PolicyParams {
    pub tx_cost_lamports: u64,
    pub daily_yield_bps: u32,
    pub horizon_days: f64,
    pub cooldown_hours: i64,
}

#[derive(Debug)]
pub enum CycleOutcome {
    NoPositions,
    NoFairPrice { reason: String },
    GuardHalted(GuardAction),
    UnrecognizedMintExtension,
    WouldCompound { position: Pubkey, pending_x: u128, pending_y: u128 },
    NoActionNeeded,
}

fn program_upgrade_authority(fetcher: &dyn AccountFetcher, program_id: &Pubkey) -> Result<Option<Pubkey>> {
    let (program_data_address, _) = Pubkey::find_program_address(
        &[program_id.as_ref()],
        &solana_sdk_ids::bpf_loader_upgradeable::id(),
    );
    let Some(account) = fetcher.get_account(&program_data_address)? else {
        return Ok(None);
    };
    match bincode::deserialize::<solana_loader_v3_interface::state::UpgradeableLoaderState>(&account.data) {
        Ok(solana_loader_v3_interface::state::UpgradeableLoaderState::ProgramData { upgrade_authority_address, .. }) => {
            Ok(upgrade_authority_address)
        }
        _ => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_cycle(
    fetcher: &dyn AccountFetcher,
    price_venues: &[(&dyn PriceVenue, String)],
    state_dir: &Path,
    pool: Pubkey,
    wallet: Pubkey,
    logger: &CalibrationLogger,
    cooldowns: &mut CooldownTracker,
    params: &PolicyParams,
) -> Result<CycleOutcome> {
    let snapshot = discover_pool(fetcher, pool, wallet)?;

    if snapshot.positions.is_empty() {
        return Ok(CycleOutcome::NoPositions);
    }

    // Refuse to build any instruction for a pool whose mints carry an
    // extension this bot doesn't account for (e.g. a transfer hook) —
    // the design doc requires refusing these outright, not guessing at
    // the remaining-accounts list.
    if snapshot.token_x.has_unrecognized_extension || snapshot.token_y.has_unrecognized_extension {
        return Ok(CycleOutcome::UnrecognizedMintExtension);
    }

    let current_authorities = AuthoritySnapshot {
        mint_x_authority: snapshot.token_x.mint_authority,
        mint_x_freeze: snapshot.token_x.freeze_authority,
        mint_y_authority: snapshot.token_y.mint_authority,
        mint_y_freeze: snapshot.token_y.freeze_authority,
        program_upgrade_authority: program_upgrade_authority(fetcher, &crate::dlmm::dlmm_program_id())?,
    };
    let baseline = load_or_capture_baseline(state_dir, &pool, &current_authorities)?;

    // Price deviation only matters once we have a live feed configured for
    // this pool; with none, the guard still catches authority changes (the
    // more important check) and simply sees 0% price deviation.
    let price_deviation_pct = if price_venues.is_empty() {
        0.0
    } else {
        let quotes: Vec<_> = price_venues
            .iter()
            .filter_map(|(venue, pair)| venue.fetch(pair).ok())
            .collect();
        match fair_price(&quotes, Utc::now(), chrono::Duration::seconds(30)) {
            FairPriceResult::Price(_) => 0.0, // deviation-from-what is Stage B's recenter concern; Stage A just needs "do we have a usable price at all"
            FairPriceResult::NoFairPrice { reason } => return Ok(CycleOutcome::NoFairPrice { reason }),
        }
    };

    let guard_action = evaluate_guard(&baseline, &current_authorities, price_deviation_pct, 0);
    if guard_action != GuardAction::Normal {
        return Ok(CycleOutcome::GuardHalted(guard_action));
    }

    if cooldowns.in_cooldown(&pool, Utc::now(), params.cooldown_hours) {
        return Ok(CycleOutcome::NoActionNeeded);
    }

    let threshold = compound_threshold_lamports(params.tx_cost_lamports, params.daily_yield_bps, params.horizon_days);

    for (position_pubkey, position) in &snapshot.positions {
        let (pending_x, pending_y) = position.total_pending_fees();
        // Known Stage A simplification: compares pending_x directly against
        // a lamports threshold without converting token Y or conversion
        // through the fair-price oracle. Correct when token X is SOL
        // (true for both pool 1 and pool 2 as currently planned); needs a
        // real unit conversion before relying on this with a different X.
        let pending_value_lamports = pending_x.min(u64::MAX as u128) as u64;
        if !should_compound(pending_value_lamports, threshold) {
            continue;
        }

        let user_token_x = spl_associated_token_account_interface::address::get_associated_token_address_with_program_id(
            &wallet, &snapshot.lb_pair.token_x_mint(), &snapshot.token_x.program,
        );
        let user_token_y = spl_associated_token_account_interface::address::get_associated_token_address_with_program_id(
            &wallet, &snapshot.lb_pair.token_y_mint(), &snapshot.token_y.program,
        );
        let accounts = ClaimFee2Accounts {
            lb_pair: pool,
            position: *position_pubkey,
            sender: wallet,
            reserve_x: snapshot.lb_pair.reserve_x(),
            reserve_y: snapshot.lb_pair.reserve_y(),
            user_token_x,
            user_token_y,
            token_x_mint: snapshot.lb_pair.token_x_mint(),
            token_y_mint: snapshot.lb_pair.token_y_mint(),
            token_program_x: snapshot.token_x.program,
            token_program_y: snapshot.token_y.program,
        };
        let instruction = build_claim_fee2(&accounts, position.lower_bin_id, position.upper_bin_id);
        check_instruction(&instruction, &wallet, &[user_token_x, user_token_y])
            .map_err(|violation| anyhow::anyhow!("allow-list rejected claim_fee2: {violation:?}"))?;

        // Write-ahead intent, persisted before simulating/"sending" — in
        // Stage A "sending" never happens, but the call site exists now so
        // Stage B/live wiring is a drop-in, not a new safety control to add later.
        write_intent(state_dir, &IntentRecord {
            timestamp: Utc::now(),
            pool,
            action: "would_compound".into(),
            instruction_summary: format!("claim_fee2(position={position_pubkey}, bins={}..{})", position.lower_bin_id, position.upper_bin_id),
        })?;

        let simulation = fetcher.simulate(&[instruction], &wallet)?;

        logger.log_action(&ActionRecord {
            timestamp: Utc::now(),
            pool,
            action_kind: "would_compound".into(),
            fees_claimed_x: Some(pending_x.min(u64::MAX as u128) as u64),
            fees_claimed_y: Some(pending_y.min(u64::MAX as u128) as u64),
            rent_refundable_lamports: None,
            new_bin_arrays_created: 0,
            slippage_vs_mid_bps: None,
            time_out_of_range_secs: None,
            simulated: simulation.success,
            simulation_error: simulation.error,
        })?;
        cooldowns.record_action(pool, Utc::now());

        return Ok(CycleOutcome::WouldCompound { position: *position_pubkey, pending_x, pending_y });
    }

    Ok(CycleOutcome::NoActionNeeded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dlmm::accounts::{LbPair, PositionV2};
    use crate::dlmm::{dlmm_program_id, LB_PAIR_DISCRIMINATOR, POSITION_V2_DISCRIMINATOR};
    use crate::solana_client::fake::FakeFetcher;
    use crate::spl_mint::TOKEN_PROGRAM_ID;
    use bytemuck::Zeroable;
    use solana_sdk::account::Account;
    use std::str::FromStr;

    fn classic_mint_account(decimals: u8) -> Account {
        let mut data = vec![0u8; crate::spl_mint::MINT_BASE_LEN];
        data[44] = decimals;
        Account { lamports: 1, data, owner: Pubkey::from_str(TOKEN_PROGRAM_ID).unwrap(), executable: false, rent_epoch: 0 }
    }

    fn lb_pair_account(token_x_mint: Pubkey, token_y_mint: Pubkey) -> Account {
        let mut value: LbPair = Zeroable::zeroed();
        value.token_x_mint = token_x_mint.to_bytes();
        value.token_y_mint = token_y_mint.to_bytes();
        let mut data = LB_PAIR_DISCRIMINATOR.to_vec();
        data.extend_from_slice(bytemuck::bytes_of(&value));
        Account { lamports: 1, data, owner: dlmm_program_id(), executable: false, rent_epoch: 0 }
    }

    fn position_account(pool: Pubkey, wallet: Pubkey, pending_x: u64) -> Account {
        let mut value: PositionV2 = Zeroable::zeroed();
        value.lb_pair = pool.to_bytes();
        value.owner = wallet.to_bytes();
        value.fee_infos[0].fee_x_pending = pending_x;
        let mut data = POSITION_V2_DISCRIMINATOR.to_vec();
        data.extend_from_slice(bytemuck::bytes_of(&value));
        Account { lamports: 1, data, owner: dlmm_program_id(), executable: false, rent_epoch: 0 }
    }

    fn base_params() -> PolicyParams {
        PolicyParams { tx_cost_lamports: 1_000, daily_yield_bps: 50, horizon_days: 5.0, cooldown_hours: 24 }
    }

    fn setup(pending_x: u64) -> (FakeFetcher, Pubkey, Pubkey) {
        let pool = Pubkey::new_unique();
        let wallet = Pubkey::new_unique();
        let token_x_mint = Pubkey::new_unique();
        let token_y_mint = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(pool, lb_pair_account(token_x_mint, token_y_mint));
        fetcher.accounts.insert(token_x_mint, classic_mint_account(6));
        fetcher.accounts.insert(token_y_mint, classic_mint_account(6));
        fetcher.accounts.insert(Pubkey::new_unique(), position_account(pool, wallet, pending_x));
        (fetcher, pool, wallet)
    }

    #[test]
    fn full_cycle_with_zero_positions_is_a_clean_no_op() {
        let pool = Pubkey::new_unique();
        let wallet = Pubkey::new_unique();
        let token_x_mint = Pubkey::new_unique();
        let token_y_mint = Pubkey::new_unique();
        let mut fetcher = FakeFetcher::default();
        fetcher.accounts.insert(pool, lb_pair_account(token_x_mint, token_y_mint));
        fetcher.accounts.insert(token_x_mint, classic_mint_account(6));
        fetcher.accounts.insert(token_y_mint, classic_mint_account(6));

        let dir = tempfile::tempdir().unwrap();
        let logger = CalibrationLogger::new(dir.path().join("log.jsonl"));
        let mut cooldowns = CooldownTracker::default();
        let outcome = run_cycle(&fetcher, &[], dir.path(), pool, wallet, &logger, &mut cooldowns, &base_params()).unwrap();
        assert!(matches!(outcome, CycleOutcome::NoPositions));
    }

    #[test]
    fn full_cycle_logs_would_compound_when_pending_fees_exceed_threshold() {
        // threshold for base_params(): 1000/(0.005*5) = 40_000, so 100_000 clears it.
        let (fetcher, pool, wallet) = setup(100_000);
        let dir = tempfile::tempdir().unwrap();
        let logger = CalibrationLogger::new(dir.path().join("log.jsonl"));
        let mut cooldowns = CooldownTracker::default();
        let outcome = run_cycle(&fetcher, &[], dir.path(), pool, wallet, &logger, &mut cooldowns, &base_params()).unwrap();
        assert!(matches!(outcome, CycleOutcome::WouldCompound { .. }));
        let lines = std::fs::read_to_string(dir.path().join("log.jsonl")).unwrap();
        assert_eq!(lines.lines().count(), 1);
    }

    #[test]
    fn full_cycle_takes_no_action_when_fees_below_threshold() {
        let (fetcher, pool, wallet) = setup(10); // well below the 40_000 threshold
        let dir = tempfile::tempdir().unwrap();
        let logger = CalibrationLogger::new(dir.path().join("log.jsonl"));
        let mut cooldowns = CooldownTracker::default();
        let outcome = run_cycle(&fetcher, &[], dir.path(), pool, wallet, &logger, &mut cooldowns, &base_params()).unwrap();
        assert!(matches!(outcome, CycleOutcome::NoActionNeeded));
        assert!(!dir.path().join("log.jsonl").exists());
    }

    #[test]
    fn full_cycle_refuses_to_act_on_mint_with_unrecognized_extension() {
        let (mut fetcher, pool, wallet) = setup(100_000);
        let token_x_mint = fetcher
            .accounts
            .iter()
            .find(|(_, acc)| acc.data.len() == crate::spl_mint::MINT_BASE_LEN)
            .map(|(k, _)| *k)
            .unwrap();
        let mut extended = classic_mint_account(6);
        extended.owner = Pubkey::from_str(crate::spl_mint::TOKEN_2022_PROGRAM_ID).unwrap();
        extended.data.resize(crate::spl_mint::MINT_BASE_LEN + 20, 0);
        fetcher.accounts.insert(token_x_mint, extended);

        let dir = tempfile::tempdir().unwrap();
        let logger = CalibrationLogger::new(dir.path().join("log.jsonl"));
        let mut cooldowns = CooldownTracker::default();
        let outcome = run_cycle(&fetcher, &[], dir.path(), pool, wallet, &logger, &mut cooldowns, &base_params()).unwrap();
        assert!(matches!(outcome, CycleOutcome::UnrecognizedMintExtension));
        assert!(!dir.path().join("log.jsonl").exists());
    }

    #[test]
    fn full_cycle_halts_on_guard_when_authority_changes_between_calls() {
        let (mut fetcher, pool, wallet) = setup(100_000);
        let dir = tempfile::tempdir().unwrap();
        let logger = CalibrationLogger::new(dir.path().join("log.jsonl"));
        let mut cooldowns = CooldownTracker::default();
        // First cycle captures the baseline (mint authority = None currently).
        run_cycle(&fetcher, &[], dir.path(), pool, wallet, &logger, &mut cooldowns, &base_params()).unwrap();

        // Now change the X mint's authority and re-fetch: guard must halt
        // before any instruction is built, so the log gets no new line.
        let token_x_mint = fetcher.accounts.iter().find(|(_, acc)| acc.data.len() == crate::spl_mint::MINT_BASE_LEN).map(|(k, _)| *k).unwrap();
        let mut changed = classic_mint_account(6);
        changed.data[0..4].copy_from_slice(&1u32.to_le_bytes());
        changed.data[4..36].copy_from_slice(Pubkey::new_unique().as_ref());
        fetcher.accounts.insert(token_x_mint, changed);

        let outcome = run_cycle(&fetcher, &[], dir.path(), pool, wallet, &logger, &mut cooldowns, &base_params()).unwrap();
        assert!(matches!(outcome, CycleOutcome::GuardHalted(GuardAction::FullPullAndHalt)));
        let lines = std::fs::read_to_string(dir.path().join("log.jsonl")).unwrap();
        assert_eq!(lines.lines().count(), 1); // only the first cycle's action, not a second
    }

    #[test]
    fn no_broadcast_call_site_exists_anywhere_in_the_source_tree() {
        // Needles are built from parts so this assertion's own source line
        // never contains the literal substring it is searching for.
        let needles = [["send", "_transaction"].concat(), ["send", "_and_confirm"].concat()];
        let this_file = std::path::Path::new(file!());
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in walk(&src_dir) {
            if entry.ends_with(this_file) {
                continue; // this test file is allowed to name what it forbids
            }
            let text = std::fs::read_to_string(&entry).unwrap();
            for line in text.lines() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("//") {
                    continue;
                }
                for needle in &needles {
                    assert!(!line.contains(needle.as_str()), "found a broadcast call site in {}: {line}", entry.display());
                }
            }
        }
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![];
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
                out.push(path);
            }
        }
        out
    }

}
