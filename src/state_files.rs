//! Operator controls: STOP file, single-instance lock, write-ahead intent
//! file. Checked before every action, every cycle.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use solana_sdk::pubkey::Pubkey;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

pub struct Lock {
    path: PathBuf,
    _file: File,
}

impl Lock {
    pub fn acquire(state_dir: &Path) -> Result<Self> {
        fs::create_dir_all(state_dir).context("creating state dir")?;
        let path = state_dir.join(".lock");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("another instance already holds {}", path.display()))?;
        Ok(Self { path, _file: file })
    }

    /// For registering a Ctrl-C handler: Windows does not reliably run
    /// `Drop` on a Ctrl-C console event, so relying on `Drop` alone would
    /// leave a stale lock file after an interrupted run, blocking the next
    /// clean start. The caller removes this path from a signal handler
    /// instead of trusting `Drop` to fire.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn stop_requested(state_dir: &Path) -> bool {
    state_dir.join("STOP").exists()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IntentRecord {
    pub timestamp: DateTime<Utc>,
    pub pool: Pubkey,
    pub action: String,
    pub instruction_summary: String,
}

pub fn write_intent(state_dir: &Path, intent: &IntentRecord) -> Result<PathBuf> {
    let dir = state_dir.join("intents");
    fs::create_dir_all(&dir).context("creating intents dir")?;
    let filename = format!("{}-{}.json", intent.timestamp.format("%Y%m%dT%H%M%S%.3fZ"), intent.pool);
    let path = dir.join(filename);
    fs::write(&path, serde_json::to_string_pretty(intent)?).context("writing intent file")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_requested_false_when_absent() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!stop_requested(dir.path()));
    }

    #[test]
    fn stop_requested_true_when_present() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("STOP"), b"").unwrap();
        assert!(stop_requested(dir.path()));
    }

    #[test]
    fn lock_acquire_twice_fails() {
        let dir = tempfile::tempdir().unwrap();
        let _first = Lock::acquire(dir.path()).unwrap();
        assert!(Lock::acquire(dir.path()).is_err());
    }

    #[test]
    fn lock_is_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        {
            let _first = Lock::acquire(dir.path()).unwrap();
        }
        assert!(Lock::acquire(dir.path()).is_ok());
    }

    #[test]
    fn write_intent_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let intent = IntentRecord {
            timestamp: Utc::now(),
            pool: Pubkey::new_unique(),
            action: "would_compound".into(),
            instruction_summary: "claim_fee2".into(),
        };
        let path = write_intent(dir.path(), &intent).unwrap();
        let text = fs::read_to_string(path).unwrap();
        let loaded: IntentRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(loaded.pool, intent.pool);
        assert_eq!(loaded.action, intent.action);
    }
}
