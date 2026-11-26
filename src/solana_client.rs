//! Thin wrapper around the Solana RPC client. Kept deliberately small:
//! only the calls Stage A actually needs, each batched where possible
//! (get_multiple_accounts instead of N single fetches) to keep RPC usage
//! and cost down.

use anyhow::{bail, Context, Result};
use solana_account_decoder_client_types::{UiAccountEncoding};
use solana_commitment_config::CommitmentConfig;
use solana_rpc_client::rpc_client::RpcClient;
use solana_rpc_client_api::config::{RpcAccountInfoConfig, RpcProgramAccountsConfig, RpcSimulateTransactionConfig};
use solana_rpc_client_api::filter::{Memcmp, RpcFilterType};
use solana_sdk::account::Account;
use solana_sdk::instruction::Instruction;
use solana_sdk::message::Message;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::transaction::Transaction;
use std::str::FromStr;

#[derive(Debug, Clone, Default)]
pub struct SimulationOutcome {
    pub success: bool,
    pub error: Option<String>,
    pub logs: Vec<String>,
}

pub enum ProgramAccountFilter {
    DataSize(u64),
    Memcmp { offset: usize, bytes: Vec<u8> },
}

pub trait AccountFetcher {
    fn get_account(&self, pubkey: &Pubkey) -> Result<Option<Account>>;
    fn get_multiple_accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<Account>>>;
    fn get_program_accounts(
        &self,
        program: &Pubkey,
        filters: Vec<ProgramAccountFilter>,
    ) -> Result<Vec<(Pubkey, Account)>>;
    /// Dry-run only: simulates, never sends. Stage A has no counterpart
    /// method that broadcasts a transaction anywhere in this codebase.
    fn simulate(&self, instructions: &[Instruction], payer: &Pubkey) -> Result<SimulationOutcome>;
}

/// Retries a fallible RPC call on rate-limiting (HTTP 429) and other
/// transient errors (timeouts, connection resets) with exponential
/// backoff, so a noisy RPC endpoint degrades the poll cycle's latency
/// instead of crashing the process. Non-transient errors (bad input,
/// decode failures) are returned immediately, unretried.
fn with_retry<T>(attempts: u32, mut f: impl FnMut() -> Result<T>) -> Result<T> {
    let mut delay_ms = 500u64;
    for attempt in 1..=attempts {
        match f() {
            Ok(value) => return Ok(value),
            Err(err) if attempt < attempts && is_transient(&err) => {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(8_000);
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!("loop always returns on the final attempt")
}

fn is_transient(err: &anyhow::Error) -> bool {
    let msg = err.to_string().to_lowercase();
    msg.contains("429")
        || msg.contains("too many requests")
        || msg.contains("timed out")
        || msg.contains("timeout")
        || msg.contains("connection reset")
        || msg.contains("connection refused")
        || msg.contains("rate limit")
}

const DEFAULT_RETRY_ATTEMPTS: u32 = 5;

pub struct RpcFetcher {
    client: RpcClient,
}

impl RpcFetcher {
    pub fn new(rpc_url: &str) -> Self {
        Self {
            client: RpcClient::new_with_commitment(
                rpc_url.to_string(),
                CommitmentConfig::confirmed(),
            ),
        }
    }

    pub fn inner(&self) -> &RpcClient {
        &self.client
    }
}

impl AccountFetcher for RpcFetcher {
    fn get_account(&self, pubkey: &Pubkey) -> Result<Option<Account>> {
        with_retry(DEFAULT_RETRY_ATTEMPTS, || match self.client.get_account(pubkey) {
            Ok(account) => Ok(Some(account)),
            Err(err) => {
                if err.to_string().contains("AccountNotFound") {
                    Ok(None)
                } else {
                    Err(anyhow::Error::from(err)).context("get_account failed")
                }
            }
        })
    }

    fn get_multiple_accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<Account>>> {
        with_retry(DEFAULT_RETRY_ATTEMPTS, || {
            self.client
                .get_multiple_accounts(pubkeys)
                .map_err(anyhow::Error::from)
                .context("get_multiple_accounts failed")
        })
    }

    fn get_program_accounts(
        &self,
        program: &Pubkey,
        filters: Vec<ProgramAccountFilter>,
    ) -> Result<Vec<(Pubkey, Account)>> {
        let rpc_filters = filters
            .into_iter()
            .map(|f| match f {
                ProgramAccountFilter::DataSize(size) => RpcFilterType::DataSize(size),
                ProgramAccountFilter::Memcmp { offset, bytes } => {
                    RpcFilterType::Memcmp(Memcmp::new_raw_bytes(offset, bytes))
                }
            })
            .collect();
        let config = RpcProgramAccountsConfig {
            filters: Some(rpc_filters),
            account_config: RpcAccountInfoConfig {
                encoding: Some(UiAccountEncoding::Base64),
                commitment: Some(CommitmentConfig::confirmed()),
                ..Default::default()
            },
            ..Default::default()
        };
        with_retry(DEFAULT_RETRY_ATTEMPTS, || {
            let ui_accounts = self
                .client
                .get_program_ui_accounts_with_config(program, config.clone())
                .map_err(anyhow::Error::from)
                .context("get_program_accounts failed")?;
            ui_accounts
                .into_iter()
                .map(|(pubkey, ui_account)| {
                    let data = ui_account
                        .data
                        .decode()
                        .context("failed to decode base64 account data")?;
                    let owner = Pubkey::from_str(&ui_account.owner)
                        .context("program account owner was not a valid pubkey")?;
                    if ui_account.lamports == 0 && data.is_empty() {
                        bail!("empty account returned for {pubkey}");
                    }
                    Ok((
                        pubkey,
                        Account {
                            lamports: ui_account.lamports,
                            data,
                            owner,
                            executable: ui_account.executable,
                            rent_epoch: ui_account.rent_epoch,
                        },
                    ))
                })
                .collect()
        })
    }

    fn simulate(&self, instructions: &[Instruction], payer: &Pubkey) -> Result<SimulationOutcome> {
        let message = Message::new(instructions, Some(payer));
        let transaction = Transaction::new_unsigned(message);
        let config = RpcSimulateTransactionConfig {
            sig_verify: false,
            replace_recent_blockhash: true,
            commitment: Some(CommitmentConfig::confirmed()),
            ..Default::default()
        };
        with_retry(DEFAULT_RETRY_ATTEMPTS, || {
            let result = self
                .client
                .simulate_transaction_with_config(&transaction, config.clone())
                .map_err(anyhow::Error::from)
                .context("simulate_transaction failed")?;
            Ok(SimulationOutcome {
                success: result.value.err.is_none(),
                error: result.value.err.map(|e| e.to_string()),
                logs: result.value.logs.unwrap_or_default(),
            })
        })
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::collections::HashMap;

    /// Test-only in-memory fetcher: no network, fully deterministic.
    /// `simulate` always reports success unless a test pre-seeds a
    /// specific failure via `simulate_failure`.
    #[derive(Default)]
    pub struct FakeFetcher {
        pub accounts: HashMap<Pubkey, Account>,
        pub simulate_failure: Option<String>,
    }

    impl AccountFetcher for FakeFetcher {
        fn get_account(&self, pubkey: &Pubkey) -> Result<Option<Account>> {
            Ok(self.accounts.get(pubkey).cloned())
        }

        fn get_multiple_accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<Account>>> {
            Ok(pubkeys.iter().map(|p| self.accounts.get(p).cloned()).collect())
        }

        fn get_program_accounts(
            &self,
            program: &Pubkey,
            filters: Vec<ProgramAccountFilter>,
        ) -> Result<Vec<(Pubkey, Account)>> {
            Ok(self
                .accounts
                .iter()
                .filter(|(_, acc)| acc.owner == *program)
                .filter(|(_, acc)| {
                    filters.iter().all(|f| match f {
                        ProgramAccountFilter::DataSize(size) => acc.data.len() as u64 == *size,
                        ProgramAccountFilter::Memcmp { offset, bytes } => {
                            acc.data.len() >= offset + bytes.len()
                                && &acc.data[*offset..*offset + bytes.len()] == bytes.as_slice()
                        }
                    })
                })
                .map(|(p, acc)| (*p, acc.clone()))
                .collect())
        }

        fn simulate(&self, _instructions: &[Instruction], _payer: &Pubkey) -> Result<SimulationOutcome> {
            match &self.simulate_failure {
                Some(err) => Ok(SimulationOutcome { success: false, error: Some(err.clone()), logs: vec![] }),
                None => Ok(SimulationOutcome { success: true, error: None, logs: vec![] }),
            }
        }
    }
}
