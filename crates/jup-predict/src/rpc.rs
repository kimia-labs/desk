//! Minimal Solana JSON-RPC (user's Helius URL): balances, simulate guard, block height,
//! send + confirm. Separate budget from the Jupiter API limiter.

use std::time::Duration;

use desk_model::{Error, Result};
use serde_json::{Value, json};

use crate::api::num;
use crate::http::net_err;

pub(crate) struct Rpc {
    client: reqwest::Client,
    url: String,
}

impl Rpc {
    pub fn new(url: &str) -> Self {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().expect("reqwest client");
        Self { client, url: url.to_string() }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let resp = self.client.post(&self.url).json(&body).send().await.map_err(net_err)?;
        let status = resp.status().as_u16();
        if status == 429 {
            return Err(Error::RateLimited { retry_after_ms: 1_000 });
        }
        let v: Value = resp.json().await.map_err(net_err)?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(Error::Rejected { code: format!("rpc_{}", e["code"]), message: e["message"].as_str().unwrap_or_default().into() });
        }
        if !(200..300).contains(&status) {
            return Err(Error::Http { status, body: v.to_string() });
        }
        Ok(v["result"].clone())
    }

    pub async fn lamports(&self, owner: &str) -> Result<u64> {
        let r = self.call("getBalance", json!([owner, {"commitment":"confirmed"}])).await?;
        num(&r["value"]).map(|x| x as u64).ok_or_else(|| Error::Decode("getBalance".into()))
    }

    /// (token account address, raw amount) for every account of `owner` holding `mint`.
    pub async fn token_accounts(&self, owner: &str, mint: &str) -> Result<Vec<(String, u64)>> {
        let r = self
            .call("getTokenAccountsByOwner", json!([owner, {"mint": mint}, {"encoding":"jsonParsed","commitment":"confirmed"}]))
            .await?;
        Ok(r["value"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|a| Some((a["pubkey"].as_str()?.to_string(), token_amount(&a["account"]))))
            .collect())
    }

    pub async fn block_height(&self) -> Result<u64> {
        let r = self.call("getBlockHeight", json!([{"commitment":"confirmed"}])).await?;
        num(&r).map(|x| x as u64).ok_or_else(|| Error::Decode("getBlockHeight".into()))
    }

    /// Simulates without sig verify (user slot still empty) and returns the post-state of
    /// `addresses`: (lamports, token amount) per address; a closed account reads as (0, 0).
    pub async fn simulate(&self, tx_b64: &str, addresses: &[String]) -> Result<Vec<(u64, u64)>> {
        let r = self
            .call(
                "simulateTransaction",
                json!([tx_b64, {"encoding":"base64","sigVerify":false,"replaceRecentBlockhash":false,
                    "commitment":"confirmed","accounts":{"encoding":"jsonParsed","addresses":addresses}}]),
            )
            .await?;
        let err = &r["value"]["err"];
        if !err.is_null() {
            let logs: Vec<&str> = r["value"]["logs"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let tail = logs.iter().rev().take(3).rev().cloned().collect::<Vec<_>>().join(" | ");
            return Err(Error::Rejected { code: "simulation_failed".into(), message: format!("{err} {tail}") });
        }
        let accts = r["value"]["accounts"].as_array().ok_or_else(|| Error::Decode("simulate: no accounts".into()))?;
        Ok(accts.iter().map(|a| (num(&a["lamports"]).unwrap_or(0.0) as u64, token_amount(a))).collect())
    }

    pub async fn send(&self, tx_b64: &str) -> Result<String> {
        let r = self
            .call("sendTransaction", json!([tx_b64, {"encoding":"base64","skipPreflight":true,"maxRetries":0}]))
            .await?;
        r.as_str().map(str::to_owned).ok_or_else(|| Error::Decode("sendTransaction".into()))
    }

    /// `Some(Ok)` landed, `Some(Err)` landed with an error, `None` not seen yet.
    pub async fn signature_status(&self, sig: &str) -> Result<Option<std::result::Result<(), String>>> {
        let r = self.call("getSignatureStatuses", json!([[sig], {"searchTransactionHistory": true}])).await?;
        let s = &r["value"][0];
        if s.is_null() {
            return Ok(None);
        }
        let conf = s["confirmationStatus"].as_str().unwrap_or_default();
        if conf != "confirmed" && conf != "finalized" {
            return Ok(None);
        }
        Ok(Some(if s["err"].is_null() { Ok(()) } else { Err(s["err"].to_string()) }))
    }
}

fn token_amount(account: &Value) -> u64 {
    num(&account["data"]["parsed"]["info"]["tokenAmount"]["amount"]).unwrap_or(0.0) as u64
}
