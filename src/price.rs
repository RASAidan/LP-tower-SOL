//! Fair price engine. Pure filtering logic (`fair_price`) is fully unit
//! tested with no network; the HTTP venues are a thin, separately
//! exercised layer on top (see Kraken/Pyth smoke step).

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};

#[derive(Debug, Clone)]
pub struct PriceQuote {
    pub price: f64,
    pub observed_at: DateTime<Utc>,
    pub venue: String,
    /// Pyth confidence interval width, in bps of price. None for venues
    /// (like Kraken) that don't publish a confidence interval.
    pub confidence_bps: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub enum FairPriceResult {
    Price(f64),
    NoFairPrice { reason: String },
}

const MAX_CONFIDENCE_BPS: u32 = 50; // 0.5%
const MAX_SPREAD_FRACTION: f64 = 0.005; // 0.5%
const MIN_VOTES: usize = 3;

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

fn mad(values: &[f64], center: f64) -> f64 {
    let deviations: Vec<f64> = values.iter().map(|v| (v - center).abs()).collect();
    median(&deviations)
}

/// Fair price per the design doc: drop stale quotes, drop any quote whose
/// Pyth-style confidence interval exceeds 0.5%, drop outliers beyond
/// max(0.5%, 3*MAD) of the median, require at least 3 surviving votes,
/// and require the surviving spread to stay within 0.5% of the median.
pub fn fair_price(quotes: &[PriceQuote], now: DateTime<Utc>, max_age: Duration) -> FairPriceResult {
    let fresh: Vec<&PriceQuote> = quotes
        .iter()
        .filter(|q| now.signed_duration_since(q.observed_at) <= max_age)
        .collect();

    let confidence_ok: Vec<&PriceQuote> = fresh
        .into_iter()
        .filter(|q| q.confidence_bps.map(|c| c <= MAX_CONFIDENCE_BPS).unwrap_or(true))
        .collect();

    if confidence_ok.len() < MIN_VOTES {
        return FairPriceResult::NoFairPrice {
            reason: format!("only {} votes after staleness/confidence filtering (need {MIN_VOTES})", confidence_ok.len()),
        };
    }

    let prices: Vec<f64> = confidence_ok.iter().map(|q| q.price).collect();
    let center = median(&prices);
    let deviation = mad(&prices, center);
    let threshold = (center * MAX_SPREAD_FRACTION).max(3.0 * deviation);

    let survivors: Vec<f64> = prices.into_iter().filter(|p| (p - center).abs() <= threshold).collect();

    if survivors.len() < MIN_VOTES {
        return FairPriceResult::NoFairPrice {
            reason: format!("only {} votes survived outlier filtering (need {MIN_VOTES})", survivors.len()),
        };
    }

    let final_median = median(&survivors);
    let max = survivors.iter().cloned().fold(f64::MIN, f64::max);
    let min = survivors.iter().cloned().fold(f64::MAX, f64::min);
    let spread_fraction = (max - min) / final_median;
    if spread_fraction > MAX_SPREAD_FRACTION {
        return FairPriceResult::NoFairPrice {
            reason: format!("spread {:.3}% exceeds {:.1}%", spread_fraction * 100.0, MAX_SPREAD_FRACTION * 100.0),
        };
    }

    FairPriceResult::Price(final_median)
}

pub trait PriceVenue {
    fn fetch(&self, pair: &str) -> Result<PriceQuote>;
}

pub struct KrakenVenue {
    client: reqwest::blocking::Client,
}

impl Default for KrakenVenue {
    fn default() -> Self {
        Self { client: reqwest::blocking::Client::new() }
    }
}

impl PriceVenue for KrakenVenue {
    fn fetch(&self, pair: &str) -> Result<PriceQuote> {
        let url = format!("https://api.kraken.com/0/public/Ticker?pair={pair}");
        let body: serde_json::Value = self.client.get(&url).send()?.json().context("kraken response was not JSON")?;
        let result = body.get("result").and_then(|r| r.as_object()).context("kraken response missing result")?;
        let (_, ticker) = result.iter().next().context("kraken result had no pairs")?;
        let last_trade = ticker.get("c").and_then(|c| c.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str())
            .context("kraken response missing last-trade price")?;
        let price: f64 = last_trade.parse().context("kraken last-trade price was not a number")?;
        Ok(PriceQuote { price, observed_at: Utc::now(), venue: "kraken".into(), confidence_bps: None })
    }
}

pub struct BinanceVenue {
    client: reqwest::blocking::Client,
}

impl Default for BinanceVenue {
    fn default() -> Self {
        Self { client: reqwest::blocking::Client::new() }
    }
}

impl PriceVenue for BinanceVenue {
    fn fetch(&self, symbol: &str) -> Result<PriceQuote> {
        let url = format!("https://api.binance.com/api/v3/ticker/price?symbol={symbol}");
        let body: serde_json::Value = self.client.get(&url).send()?.json().context("binance response was not JSON")?;
        let price_str = body.get("price").and_then(|v| v.as_str()).context("binance response missing price")?;
        let price: f64 = price_str.parse().context("binance price was not a number")?;
        Ok(PriceQuote { price, observed_at: Utc::now(), venue: "binance".into(), confidence_bps: None })
    }
}

pub struct PythVenue {
    client: reqwest::blocking::Client,
}

impl Default for PythVenue {
    fn default() -> Self {
        Self { client: reqwest::blocking::Client::new() }
    }
}

impl PriceVenue for PythVenue {
    /// `price_id` is the Pyth Hermes feed id (hex, no 0x prefix) for the pair.
    fn fetch(&self, price_id: &str) -> Result<PriceQuote> {
        let url = format!("https://hermes.pyth.network/v2/updates/price/latest?ids[]={price_id}");
        let body: serde_json::Value = self.client.get(&url).send()?.json().context("pyth response was not JSON")?;
        let parsed = body.get("parsed").and_then(|p| p.as_array()).and_then(|a| a.first())
            .context("pyth response had no parsed price")?;
        let price_obj = parsed.get("price").context("pyth parsed entry missing price")?;
        let raw_price: i64 = price_obj.get("price").and_then(|v| v.as_str()).context("pyth price missing")?.parse()?;
        let raw_conf: u64 = price_obj.get("conf").and_then(|v| v.as_str()).context("pyth conf missing")?.parse()?;
        let expo: i32 = price_obj.get("expo").and_then(|v| v.as_i64()).context("pyth expo missing")? as i32;
        let scale = 10f64.powi(expo);
        let price = raw_price as f64 * scale;
        let confidence_bps = if price != 0.0 {
            Some(((raw_conf as f64 * scale) / price * 10_000.0).round() as u32)
        } else {
            None
        };
        Ok(PriceQuote { price, observed_at: Utc::now(), venue: "pyth".into(), confidence_bps })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(price: f64, age_secs: i64, confidence_bps: Option<u32>, now: DateTime<Utc>) -> PriceQuote {
        PriceQuote { price, observed_at: now - Duration::seconds(age_secs), venue: "test".into(), confidence_bps }
    }

    #[test]
    fn drops_stale_quotes_beyond_max_age() {
        let now = Utc::now();
        let quotes = vec![
            quote(100.0, 5, None, now),
            quote(100.1, 5, None, now),
            quote(999.0, 60, None, now), // stale, excluded
        ];
        let result = fair_price(&quotes, now, Duration::seconds(30));
        assert!(matches!(result, FairPriceResult::NoFairPrice { .. }));
    }

    #[test]
    fn rejects_outliers_beyond_threshold() {
        let now = Utc::now();
        let quotes = vec![
            quote(100.0, 1, None, now),
            quote(100.1, 1, None, now),
            quote(99.9, 1, None, now),
            quote(110.0, 1, None, now), // outlier
        ];
        let result = fair_price(&quotes, now, Duration::seconds(30));
        assert_eq!(result, FairPriceResult::Price(100.0));
    }

    #[test]
    fn rejects_when_spread_exceeds_half_percent() {
        let now = Utc::now();
        let quotes = vec![
            quote(100.0, 1, None, now),
            quote(100.4, 1, None, now),
            quote(99.6, 1, None, now),
        ];
        let result = fair_price(&quotes, now, Duration::seconds(30));
        assert!(matches!(result, FairPriceResult::NoFairPrice { .. }));
    }

    #[test]
    fn pyth_high_confidence_is_rejected_leaving_too_few_votes() {
        let now = Utc::now();
        let quotes = vec![
            quote(100.0, 1, None, now),
            quote(100.1, 1, None, now),
            quote(100.05, 1, Some(80), now), // Pyth, 0.8% confidence -> rejected
        ];
        let result = fair_price(&quotes, now, Duration::seconds(30));
        assert!(matches!(result, FairPriceResult::NoFairPrice { .. }));
    }

    #[test]
    fn fewer_than_three_votes_yields_no_fair_price() {
        let now = Utc::now();
        let quotes = vec![quote(100.0, 1, None, now), quote(100.0, 1, None, now)];
        let result = fair_price(&quotes, now, Duration::seconds(30));
        assert!(matches!(result, FairPriceResult::NoFairPrice { .. }));
    }

    #[test]
    fn three_agreeing_fresh_quotes_yield_price() {
        let now = Utc::now();
        let quotes = vec![
            quote(100.0, 1, None, now),
            quote(100.0, 1, Some(10), now),
            quote(100.0, 1, None, now),
        ];
        let result = fair_price(&quotes, now, Duration::seconds(30));
        assert_eq!(result, FairPriceResult::Price(100.0));
    }
}
