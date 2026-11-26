//! JSONL calibration log: one line per decision the pipeline makes, so a
//! human can later check whether measured turnover ever beat break-even.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;
use solana_sdk::pubkey::Pubkey;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct ActionRecord {
    pub timestamp: DateTime<Utc>,
    pub pool: Pubkey,
    pub action_kind: String,
    pub fees_claimed_x: Option<u64>,
    pub fees_claimed_y: Option<u64>,
    pub rent_refundable_lamports: Option<u64>,
    pub new_bin_arrays_created: u32,
    pub slippage_vs_mid_bps: Option<f64>,
    pub time_out_of_range_secs: Option<u64>,
    pub simulated: bool,
    pub simulation_error: Option<String>,
}

pub struct CalibrationLogger {
    path: PathBuf,
}

impl CalibrationLogger {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn log_action(&self, record: &ActionRecord) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).context("creating calibration log dir")?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .context("opening calibration log")?;
        let line = serde_json::to_string(record).context("serializing action record")?;
        writeln!(file, "{line}").context("writing calibration log line")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    fn sample_record(pool: Pubkey) -> ActionRecord {
        ActionRecord {
            timestamp: Utc::now(),
            pool,
            action_kind: "would_compound".into(),
            fees_claimed_x: Some(100),
            fees_claimed_y: Some(200),
            rent_refundable_lamports: None,
            new_bin_arrays_created: 0,
            slippage_vs_mid_bps: None,
            time_out_of_range_secs: None,
            simulated: true,
            simulation_error: None,
        }
    }

    #[test]
    fn appends_one_jsonl_line_per_call() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("calibration.jsonl");
        let logger = CalibrationLogger::new(&path);
        let pool = Pubkey::new_unique();
        logger.log_action(&sample_record(pool)).unwrap();
        logger.log_action(&sample_record(pool)).unwrap();

        let file = std::fs::File::open(&path).unwrap();
        let lines: Vec<String> = std::io::BufReader::new(file).lines().collect::<Result<_, _>>().unwrap();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let _: serde_json::Value = serde_json::from_str(&line).unwrap();
        }
    }

    #[test]
    fn creates_parent_dir_if_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("calibration.jsonl");
        let logger = CalibrationLogger::new(&path);
        logger.log_action(&sample_record(Pubkey::new_unique())).unwrap();
        assert!(path.exists());
    }
}
