//! Compound threshold and cooldown/cap bookkeeping. Stage A has no
//! recenter logic (that's Stage B) — this is just "is it worth claiming
//! fees yet" and "haven't we already acted on this pool too recently".

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use std::collections::HashMap;
use std::path::Path;

/// max(c / (y * T_h), 20 * tx_cost), per the design doc's compound-threshold
/// row. Worked example from the doc: c = 0.001 SOL, y = 0.5%/day,
/// T_h = 5 days -> 0.001 / (0.005 * 5) = 0.04 SOL.
pub fn compound_threshold_lamports(tx_cost_lamports: u64, daily_yield_bps: u32, horizon_days: f64) -> u64 {
    let daily_yield_fraction = daily_yield_bps as f64 / 10_000.0;
    let c_over_yth = (tx_cost_lamports as f64 / (daily_yield_fraction * horizon_days)) as u64;
    c_over_yth.max(20 * tx_cost_lamports)
}

pub fn should_compound(pending_fee_value_lamports: u64, threshold_lamports: u64) -> bool {
    pending_fee_value_lamports >= threshold_lamports
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CooldownTracker {
    // Keyed by Pubkey::to_string(), not Pubkey itself: JSON object keys
    // must be strings, and Pubkey's own Serialize impl isn't one.
    last_action: HashMap<String, DateTime<Utc>>,
}

impl CooldownTracker {
    pub fn record_action(&mut self, pool: Pubkey, now: DateTime<Utc>) {
        self.last_action.insert(pool.to_string(), now);
    }

    pub fn in_cooldown(&self, pool: &Pubkey, now: DateTime<Utc>, cooldown_hours: i64) -> bool {
        match self.last_action.get(&pool.to_string()) {
            Some(last) => now.signed_duration_since(*last) < chrono::Duration::hours(cooldown_hours),
            None => false,
        }
    }

    fn path(state_dir: &Path) -> std::path::PathBuf {
        state_dir.join("cooldowns.json")
    }

    pub fn load(state_dir: &Path) -> Result<Self> {
        let path = Self::path(state_dir);
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path).context("reading cooldown tracker")?;
        serde_json::from_str(&text).context("parsing cooldown tracker")
    }

    pub fn save(&self, state_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(state_dir).context("creating state dir")?;
        std::fs::write(Self::path(state_dir), serde_json::to_string_pretty(self)?)
            .context("writing cooldown tracker")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_design_doc_worked_example() {
        // c = 0.001 SOL = 1_000_000 lamports, y = 0.5%/day = 50 bps,
        // T_h = 5.0 days -> doc says 0.04 SOL = 40_000_000 lamports.
        let threshold = compound_threshold_lamports(1_000_000, 50, 5.0);
        assert_eq!(threshold, 40_000_000);
    }

    #[test]
    fn twenty_x_tx_cost_wins_when_larger() {
        // Large yield/horizon makes c/(y*T_h) tiny, so 20x tx cost dominates.
        let threshold = compound_threshold_lamports(1_000_000, 5_000, 30.0);
        assert_eq!(threshold, 20 * 1_000_000);
    }

    #[test]
    fn should_compound_respects_threshold() {
        assert!(should_compound(100, 100));
        assert!(should_compound(101, 100));
        assert!(!should_compound(99, 100));
    }

    #[test]
    fn fresh_tracker_is_never_in_cooldown() {
        let tracker = CooldownTracker::default();
        assert!(!tracker.in_cooldown(&Pubkey::new_unique(), Utc::now(), 24));
    }

    #[test]
    fn recorded_action_is_in_cooldown_until_window_elapses() {
        let mut tracker = CooldownTracker::default();
        let pool = Pubkey::new_unique();
        let now = Utc::now();
        tracker.record_action(pool, now);
        assert!(tracker.in_cooldown(&pool, now, 24));
        assert!(tracker.in_cooldown(&pool, now + chrono::Duration::hours(23), 24));
        assert!(!tracker.in_cooldown(&pool, now + chrono::Duration::hours(25), 24));
    }

    #[test]
    fn save_and_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let pool = Pubkey::new_unique();
        let mut tracker = CooldownTracker::default();
        tracker.record_action(pool, Utc::now());
        tracker.save(dir.path()).unwrap();

        let loaded = CooldownTracker::load(dir.path()).unwrap();
        assert!(loaded.in_cooldown(&pool, Utc::now(), 24));
    }
}
