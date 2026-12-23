//! Implied volatility of listed options (Deribit public API, no key), for the Market widget.

use std::time::Duration;

use desk_model::{Error, Result};
use serde::Deserialize;

use crate::dto::OptionIv;

const URL: &str = "https://www.deribit.com/api/v2/public/get_book_summary_by_currency";
/// Coins with enough listed strikes to draw a surface.
const COINS: [&str; 2] = ["BTC", "ETH"];

#[derive(Deserialize)]
struct Reply {
    result: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    /// "BTC-26MAR27-82000-C"
    instrument_name: String,
    mark_iv: Option<f64>,
    underlying_price: Option<f64>,
}

pub async fn implied_vol(coin: &str) -> Result<Vec<OptionIv>> {
    if !COINS.contains(&coin) {
        return Err(Error::Rejected {
            code: "unsupported".into(),
            message: "Options data covers BTC and ETH only".into(),
        });
    }
    let net = |e: reqwest::Error| Error::Network(e.to_string());
    let reply = reqwest::Client::builder()
        .user_agent("Desk/0.1")
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(net)?
        .get(URL)
        .query(&[("currency", coin), ("kind", "option")])
        .send()
        .await
        .map_err(net)?;
    let status = reply.status().as_u16();
    let body = reply.text().await.map_err(net)?;
    if status >= 400 {
        return Err(Error::Http {
            status,
            body: body.chars().take(200).collect(),
        });
    }
    parse(&body)
}

/// Rows without a price or volatility, or with a name we can't read, are left out.
fn parse(body: &str) -> Result<Vec<OptionIv>> {
    let reply: Reply = serde_json::from_str(body).map_err(|e| Error::Decode(e.to_string()))?;
    Ok(reply.result.iter().filter_map(option_iv).collect())
}

fn option_iv(row: &Row) -> Option<OptionIv> {
    let mut parts = row.instrument_name.split('-').skip(1);
    let expiry = parts.next()?.to_owned();
    let strike = parts.next()?.parse().ok()?;
    let is_call = parts.next()? == "C";
    let iv = row.mark_iv.filter(|v| *v > 0.0)?;
    let forward = row.underlying_price.filter(|p| *p > 0.0)?;
    Some(OptionIv {
        expiry,
        strike,
        is_call,
        iv: iv / 100.0,
        forward,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rows_and_skips_unusable_ones() {
        let rows = parse(
            r#"{"result":[
            {"instrument_name":"BTC-26MAR27-82000-C","mark_iv":61.5,"underlying_price":47480.78,"volume":9.6},
            {"instrument_name":"BTC-26MAR27-30000-P","mark_iv":0.0,"underlying_price":47480.78},
            {"instrument_name":"BTC-26MAR27-30000-P","mark_iv":70.0,"underlying_price":null},
            {"instrument_name":"BTC-PERPETUAL","mark_iv":70.0,"underlying_price":1.0}]}"#,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].expiry.as_str(), rows[0].strike),
            ("26MAR27", 82000.0)
        );
        assert!(rows[0].is_call && (rows[0].iv - 0.615).abs() < 1e-9);
        assert!(parse("<html>").is_err());
    }

    #[tokio::test]
    async fn other_coins_are_refused_before_any_request() {
        assert!(matches!(
            implied_vol("SOL").await,
            Err(Error::Rejected { .. })
        ));
    }

    #[tokio::test]
    #[ignore = "live network"]
    async fn live_surface() {
        for coin in COINS {
            assert!(implied_vol(coin).await.unwrap().len() > 100, "{coin}");
        }
    }
}
