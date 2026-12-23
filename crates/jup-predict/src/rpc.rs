//! Minimal Solana JSON-RPC (user's Helius URL): balances, simulate guard, block height,
//! send + confirm. Separate budget from the Jupiter API limiter.

use std::sync::RwLock;
use std::time::Duration;

use desk_model::{Error, Result};
use serde_json::{Value, json};

use crate::api::num;
use crate::http::net_err;

pub(crate) struct Rpc {
    client: reqwest::Client,
    url: RwLock<String>,
}

impl Rpc {
    pub fn new(url: &str) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("reqwest client");
        Self {
            client,
            url: RwLock::new(url.to_string()),
        }
    }

    pub fn set_url(&self, url: &str) {
        *self.url.write().unwrap_or_else(|e| e.into_inner()) = url.to_string();
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let url = self.url.read().unwrap_or_else(|e| e.into_inner()).clone();
        let resp = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(net_err)?;
        let status = resp.status().as_u16();
        if status == 429 {
            return Err(Error::RateLimited {
                retry_after_ms: 1_000,
            });
        }
        let v: Value = resp.json().await.map_err(net_err)?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(Error::Rejected {
                code: format!("rpc_{}", e["code"]),
                message: e["message"].as_str().unwrap_or_default().into(),
            });
        }
        if !(200..300).contains(&status) {
            return Err(Error::Http {
                status,
                body: v.to_string(),
            });
        }
        Ok(v["result"].clone())
    }

    pub async fn lamports(&self, owner: &str) -> Result<u64> {
        let r = self
            .call("getBalance", json!([owner, {"commitment":"confirmed"}]))
            .await?;
        num(&r["value"])
            .map(|x| x as u64)
            .ok_or_else(|| Error::Decode("getBalance".into()))
    }

    /// (address, state) of every token account of `owner` under `program` (Token or Token-2022).
    pub async fn token_accounts(
        &self,
        owner: &str,
        program: &str,
    ) -> Result<Vec<(String, TokenState)>> {
        let r = self
            .call("getTokenAccountsByOwner", json!([owner, {"programId": program}, {"encoding":"jsonParsed","commitment":"confirmed"}]))
            .await?;
        r["value"]
            .as_array()
            // not "no accounts": the outflow guard would then check nothing
            .ok_or_else(|| Error::Decode("getTokenAccountsByOwner".into()))?
            .iter()
            .map(|a| {
                let addr = a["pubkey"]
                    .as_str()
                    .ok_or_else(|| Error::Decode("token account pubkey".into()))?;
                let st = TokenState::parse(&a["account"])
                    .ok_or_else(|| Error::Decode(format!("token account {addr}")))?;
                Ok((addr.to_string(), st))
            })
            .collect()
    }

    pub async fn block_height(&self) -> Result<u64> {
        let r = self
            .call("getBlockHeight", json!([{"commitment":"confirmed"}]))
            .await?;
        num(&r)
            .map(|x| x as u64)
            .ok_or_else(|| Error::Decode("getBlockHeight".into()))
    }

    /// Simulates without sig verify (user slot still empty) and returns the jsonParsed
    /// post-state of `addresses`, in order (`null` = account closed).
    pub async fn simulate(&self, tx_b64: &str, addresses: &[String]) -> Result<Vec<Value>> {
        let r = self
            .call(
                "simulateTransaction",
                json!([tx_b64, {"encoding":"base64","sigVerify":false,"replaceRecentBlockhash":false,
                    "commitment":"confirmed","accounts":{"encoding":"jsonParsed","addresses":addresses}}]),
            )
            .await?;
        let err = &r["value"]["err"];
        if !err.is_null() {
            let logs: Vec<&str> = r["value"]["logs"]
                .as_array()
                .map(|l| l.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let tail = logs
                .iter()
                .rev()
                .take(3)
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ");
            return Err(Error::Rejected {
                code: "simulation_failed".into(),
                message: format!("{err} {tail}"),
            });
        }
        let accts = r["value"]["accounts"]
            .as_array()
            .ok_or_else(|| Error::Decode("simulate: no accounts".into()))?;
        if accts.len() != addresses.len() {
            return Err(Error::Decode("simulate: account count mismatch".into()));
        }
        Ok(accts.clone())
    }

    pub async fn send(&self, tx_b64: &str) -> Result<String> {
        let r = self
            .call(
                "sendTransaction",
                json!([tx_b64, {"encoding":"base64","skipPreflight":true,"maxRetries":0}]),
            )
            .await?;
        r.as_str()
            .map(str::to_owned)
            .ok_or_else(|| Error::Decode("sendTransaction".into()))
    }

    /// `Some(Ok)` landed, `Some(Err)` landed with an error, `None` not seen yet.
    /// Seen at "processed" only is `Error::Unknown`: may still confirm, never treat as absent.
    pub async fn signature_status(
        &self,
        sig: &str,
    ) -> Result<Option<std::result::Result<(), String>>> {
        let r = self
            .call(
                "getSignatureStatuses",
                json!([[sig], {"searchTransactionHistory": true}]),
            )
            .await?;
        let s = &r["value"][0];
        if s.is_null() {
            return Ok(None);
        }
        let conf = s["confirmationStatus"].as_str().unwrap_or_default();
        if conf != "confirmed" && conf != "finalized" {
            return Err(Error::Unknown(format!("{sig}: seen at {conf:?} only")));
        }
        Ok(Some(if s["err"].is_null() {
            Ok(())
        } else {
            Err(s["err"].to_string())
        }))
    }
}

/// The fields of an SPL token account the guard cares about (jsonParsed `info`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TokenState {
    pub mint: String,
    pub owner: String,
    pub amount: u64,
    pub delegate: Option<String>,
    pub delegated_amount: u64,
    pub close_authority: Option<String>,
}

impl TokenState {
    /// `None` for a closed (`null`) or non-token account.
    pub fn parse(account: &Value) -> Option<Self> {
        let info = &account["data"]["parsed"]["info"];
        let amount = |v: &Value| v["amount"].as_str().and_then(|s| s.parse().ok());
        Some(Self {
            mint: info["mint"].as_str()?.into(),
            owner: info["owner"].as_str()?.into(),
            amount: amount(&info["tokenAmount"])?,
            delegate: info["delegate"].as_str().map(str::to_owned),
            delegated_amount: amount(&info["delegatedAmount"]).unwrap_or(0),
            close_authority: info["closeAuthority"].as_str().map(str::to_owned),
        })
    }
}

/// Lamports of a jsonParsed account (0 when closed).
pub(crate) fn lamports_of(account: &Value) -> u64 {
    account["lamports"].as_u64().unwrap_or(0)
}
