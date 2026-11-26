//! Authority-change and peg-band guard. Any mint/freeze/program-upgrade
//! authority change halts and fully pulls immediately, regardless of
//! price. Price deviation otherwise escalates per the design doc's bands.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthoritySnapshot {
    pub mint_x_authority: Option<Pubkey>,
    pub mint_x_freeze: Option<Pubkey>,
    pub mint_y_authority: Option<Pubkey>,
    pub mint_y_freeze: Option<Pubkey>,
    pub program_upgrade_authority: Option<Pubkey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorityBaseline {
    pub snapshot: AuthoritySnapshot,
    pub captured_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    Normal,
    WarnAndWiden,
    PullExposedSide,
    FullPullAndHalt,
}

pub fn evaluate_guard(
    baseline: &AuthorityBaseline,
    current: &AuthoritySnapshot,
    price_deviation_pct: f64,
    deviation_duration_secs: u64,
) -> GuardAction {
    if baseline.snapshot != *current {
        return GuardAction::FullPullAndHalt;
    }

    let dev = price_deviation_pct;
    let secs = deviation_duration_secs;

    if dev >= 5.0 && secs >= 120 {
        GuardAction::FullPullAndHalt
    } else if dev >= 3.5 || (dev >= 2.0 && secs >= 60) {
        GuardAction::PullExposedSide
    } else if dev >= 1.0 && secs >= 30 {
        GuardAction::WarnAndWiden
    } else {
        GuardAction::Normal
    }
}

fn baseline_path(state_dir: &Path, pool: &Pubkey) -> std::path::PathBuf {
    state_dir.join("guard").join(format!("{pool}.json"))
}

/// Loads the persisted authority baseline for `pool`, or captures `current`
/// as the new baseline if none exists yet. Never silently re-baselines on
/// a later call — that would blind the guard to a real authority change.
pub fn load_or_capture_baseline(
    state_dir: &Path,
    pool: &Pubkey,
    current: &AuthoritySnapshot,
) -> Result<AuthorityBaseline> {
    let path = baseline_path(state_dir, pool);
    if path.exists() {
        let text = std::fs::read_to_string(&path).context("reading guard baseline")?;
        let baseline: AuthorityBaseline = serde_json::from_str(&text).context("parsing guard baseline")?;
        Ok(baseline)
    } else {
        let baseline = AuthorityBaseline { snapshot: current.clone(), captured_at: chrono::Utc::now() };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).context("creating guard state dir")?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(&baseline)?).context("writing guard baseline")?;
        Ok(baseline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> AuthoritySnapshot {
        AuthoritySnapshot {
            mint_x_authority: Some(Pubkey::new_unique()),
            mint_x_freeze: None,
            mint_y_authority: None,
            mint_y_freeze: None,
            program_upgrade_authority: Some(Pubkey::new_unique()),
        }
    }

    fn baseline_of(s: &AuthoritySnapshot) -> AuthorityBaseline {
        AuthorityBaseline { snapshot: s.clone(), captured_at: chrono::Utc::now() }
    }

    #[test]
    fn authority_change_forces_full_pull_and_halt_immediately() {
        let base = snapshot();
        let mut changed = base.clone();
        changed.mint_x_authority = Some(Pubkey::new_unique());
        let action = evaluate_guard(&baseline_of(&base), &changed, 0.0, 0);
        assert_eq!(action, GuardAction::FullPullAndHalt);
    }

    #[test]
    fn under_1pct_is_normal() {
        let s = snapshot();
        assert_eq!(evaluate_guard(&baseline_of(&s), &s, 0.5, 10_000), GuardAction::Normal);
    }

    #[test]
    fn one_to_two_pct_for_30s_warns_and_widens() {
        let s = snapshot();
        assert_eq!(evaluate_guard(&baseline_of(&s), &s, 1.5, 35), GuardAction::WarnAndWiden);
    }

    #[test]
    fn two_pct_for_60s_pulls_exposed_side() {
        let s = snapshot();
        assert_eq!(evaluate_guard(&baseline_of(&s), &s, 2.1, 65), GuardAction::PullExposedSide);
    }

    #[test]
    fn three_point_five_pct_pulls_exposed_side_instantly() {
        let s = snapshot();
        assert_eq!(evaluate_guard(&baseline_of(&s), &s, 3.6, 1), GuardAction::PullExposedSide);
    }

    #[test]
    fn five_pct_for_2min_fully_pulls_and_halts() {
        let s = snapshot();
        assert_eq!(evaluate_guard(&baseline_of(&s), &s, 5.1, 125), GuardAction::FullPullAndHalt);
    }

    #[test]
    fn load_or_capture_baseline_persists_first_snapshot_and_ignores_later_changes() {
        let dir = tempfile::tempdir().unwrap();
        let pool = Pubkey::new_unique();
        let first = snapshot();
        let captured = load_or_capture_baseline(dir.path(), &pool, &first).unwrap();
        assert_eq!(captured.snapshot, first);

        let mut second = first.clone();
        second.mint_x_authority = Some(Pubkey::new_unique());
        let loaded = load_or_capture_baseline(dir.path(), &pool, &second).unwrap();
        // Still the original baseline, not silently replaced by `second`.
        assert_eq!(loaded.snapshot, first);
    }
}
