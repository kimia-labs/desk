//! One-time setup and funds movement (not in the `Venue` trait). All main-key only.

use curve25519_dalek::edwards::CompressedEdwardsY;
use desk_model::{Decimal, Error, Pubkey, Result, SignPurpose, Signer};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::Pacifica;
use crate::canonical::Built;
use crate::rest::{Kind, Prio, transport_error};

pub const USDC_MINT: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const ATA_PROGRAM: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const SYSTEM_PROGRAM: &str = "11111111111111111111111111111111";
/// Minimum credited deposit; smaller ones are not auto-credited.
const MIN_DEPOSIT_USDC: u64 = 10;

/// Program + accounts for the on-chain USDC deposit.
///
/// `PCFA5…` is the program Pacifica's own app deposits through: on 2026-12-08 its latest txs
/// (minutes old, all successful) carry exactly `deposit_ix`'s 10 accounts in order, data =
/// sha256("global:deposit")[..8] + u64 LE micro-USDC. `GET /spot_assets/bridge/info` names
/// `pCfAcx…` instead, whose last successful tx was ~46 days earlier: not used.
#[derive(Debug, Clone, PartialEq)]
pub struct DepositConfig {
    pub program: Pubkey,
    pub central_state: Pubkey,
    /// USDC token account owned by `central_state`.
    pub vault: Pubkey,
}

impl DepositConfig {
    /// The `PCFA5…` accounts in Pacifica's live deposit txs (checked again 2026-12-08).
    pub fn live() -> Self {
        let pk = |s| Pubkey::from_base58(s).expect("const pubkey");
        Self {
            program: pk("PCFA5iYgmqK6MqPhWNKg7Yv7auX7VZ4Cx7T1eJyrAMH"),
            central_state: pk("9Gdmhq4Gv1LnNMp7aiS1HSVd7pNnXNMsbuXALCQRmGjY"),
            vault: pk("72R843XwZxqWhsJceARQQTTbYtWy6Zw9et2YV4FpRHTa"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountMeta {
    pub pubkey: Pubkey,
    pub is_signer: bool,
    pub is_writable: bool,
}

/// An unsigned Solana instruction; the wallet crate wraps it in a tx and signs.
#[derive(Debug, Clone, PartialEq)]
pub struct Instruction {
    pub program_id: Pubkey,
    pub accounts: Vec<AccountMeta>,
    pub data: Vec<u8>,
}

fn pk(s: &str) -> Pubkey {
    Pubkey::from_base58(s).expect("const pubkey")
}

pub(crate) fn find_program_address(seeds: &[&[u8]], program: &Pubkey) -> (Pubkey, u8) {
    for bump in (0..=255u8).rev() {
        let mut h = Sha256::new();
        for s in seeds {
            h.update(s);
        }
        h.update([bump]);
        h.update(program.0);
        h.update(b"ProgramDerivedAddress");
        let out: [u8; 32] = h.finalize().into();
        if CompressedEdwardsY(out).decompress().is_none() {
            return (Pubkey(out), bump);
        }
    }
    unreachable!("no viable bump")
}

pub(crate) fn ata(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    find_program_address(&[&owner.0, &pk(TOKEN_PROGRAM).0, &mint.0], &pk(ATA_PROGRAM)).0
}

fn anchor_discriminator(name: &str) -> [u8; 8] {
    let h = Sha256::digest(format!("global:{name}"));
    h[..8].try_into().unwrap()
}

/// USDC (6 dp) → base units; refuses sub-micro amounts and anything under the minimum.
pub(crate) fn usdc_units(amount: Decimal, min: u64) -> Result<u64> {
    let units = amount * Decimal::from(1_000_000u64);
    if units.fract() != Decimal::ZERO || amount < Decimal::from(min) {
        return Err(Error::Rejected {
            code: "local_amount".into(),
            message: format!("{amount} USDC: need ≥ {min} with ≤ 6 decimals"),
        });
    }
    u64::try_from(units).map_err(|_| Error::Rejected {
        code: "local_amount".into(),
        message: format!("{amount} USDC too large"),
    })
}

pub(crate) fn deposit_ix(
    cfg: &DepositConfig,
    depositor: &Pubkey,
    amount: Decimal,
) -> Result<Instruction> {
    let units = usdc_units(amount, MIN_DEPOSIT_USDC)?;
    let mint = pk(USDC_MINT);
    let mut data = anchor_discriminator("deposit").to_vec();
    data.extend_from_slice(&units.to_le_bytes());
    let m = |pubkey, is_signer, is_writable| AccountMeta {
        pubkey,
        is_signer,
        is_writable,
    };
    let event_authority = find_program_address(&[b"__event_authority"], &cfg.program).0;
    Ok(Instruction {
        program_id: cfg.program,
        accounts: vec![
            m(*depositor, true, true),
            m(ata(depositor, &mint), false, true),
            m(cfg.central_state, false, true),
            m(cfg.vault, false, true),
            m(pk(TOKEN_PROGRAM), false, false),
            m(pk(ATA_PROGRAM), false, false),
            m(mint, false, false),
            m(pk(SYSTEM_PROGRAM), false, false),
            m(event_authority, false, false),
            m(cfg.program, false, false),
        ],
        data,
    })
}

impl Pacifica {
    /// Main and only main: refuse an agent key for setup and funds ops.
    fn require_main(&self, signer: &dyn Signer) -> Result<Pubkey> {
        let main = self
            .main_account
            .read()
            .unwrap()
            .unwrap_or_else(|| signer.pubkey());
        if signer.pubkey() != main {
            return Err(Error::Signer(
                "this action needs the main wallet, not the agent key".into(),
            ));
        }
        Ok(main)
    }

    async fn main_post(
        &self,
        signer: &dyn Signer,
        path: &'static str,
        op: &'static str,
        data: Map<String, Value>,
        purpose: SignPurpose,
    ) -> Result<Value> {
        let main = self.require_main(signer)?;
        self.signed_post(Built { path, op, data }, main, signer, purpose, Prio::Write)
            .await
    }

    /// Main wallet authorizes `agent` to trade for it (`bind_agent_wallet`).
    pub async fn bind_agent_wallet(&self, main: &dyn Signer, agent: &Pubkey) -> Result<()> {
        let d = json!({"agent_wallet": agent.to_string()});
        self.main_post(
            main,
            "/agent/bind",
            "bind_agent_wallet",
            obj(d),
            SignPurpose::Approve,
        )
        .await
        .map(drop)
    }

    /// Redeem a beta access code (`claim_access_code`); clears `beta_access_required`.
    pub async fn claim_access_code(&self, main: &dyn Signer, code: &str) -> Result<()> {
        let code = code.trim();
        if code.is_empty() {
            return Err(Error::Rejected {
                code: "local_access_code".into(),
                message: "empty access code".into(),
            });
        }
        self.main_post(
            main,
            "/whitelist/claim",
            "claim_access_code",
            obj(json!({ "code": code })),
            SignPurpose::Approve,
        )
        .await
        .map(drop)
    }

    /// Approve a builder code with a fee ceiling. `max_fee_rate` is a fraction: 0.001 = 0.1%.
    pub async fn approve_builder_code(
        &self,
        main: &dyn Signer,
        code: &str,
        max_fee_rate: Decimal,
    ) -> Result<()> {
        if !(3..=16).contains(&code.len()) || !code.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::Rejected {
                code: "local_builder_code".into(),
                message: format!("bad builder code {code:?}"),
            });
        }
        if max_fee_rate <= Decimal::ZERO || max_fee_rate > Decimal::new(1, 2) {
            return Err(Error::Rejected {
                code: "local_fee_rate".into(),
                message: format!("max_fee_rate {max_fee_rate} outside (0, 0.01]"),
            });
        }
        let d = json!({"builder_code": code, "max_fee_rate": max_fee_rate.normalize().to_string()});
        self.main_post(
            main,
            "/account/builder_codes/approve",
            "approve_builder_code",
            obj(d),
            SignPurpose::Approve,
        )
        .await
        .map(drop)
    }

    /// Off-chain withdraw request; the relayer pays out USDC to the main wallet (fee $1, min $1).
    ///
    /// NEVER auto-retry. Withdraw has no idempotency key, so a retry after `Error::Unknown` can pay
    /// out twice. Reconcile first: `recent_withdrawals(main, sent_at_ms - 60_000)` (and the WS
    /// `account_transfers` stream); re-send only if the user sees it missing.
    pub async fn withdraw(&self, main: &dyn Signer, amount_usdc: Decimal) -> Result<()> {
        usdc_units(amount_usdc, 1)?;
        let d = json!({"amount": amount_usdc.normalize().to_string()});
        self.main_post(
            main,
            "/account/withdraw",
            "withdraw",
            obj(d),
            SignPurpose::Withdraw,
        )
        .await
        .map(drop)
    }

    /// Withdrawals at or after `since_ms` (unix ms), newest first, from `/account/balance/history`
    /// (first 100 rows). For reconciling a withdraw that came back `Unknown`.
    pub async fn recent_withdrawals(
        &self,
        owner: &Pubkey,
        since_ms: i64,
    ) -> Result<Vec<Withdrawal>> {
        let q = [("account", owner.to_string()), ("limit", "100".to_string())];
        Ok(withdrawals(
            &self.rest.get("/account/balance/history", &q).await?,
            since_ms,
        ))
    }

    /// Unsigned USDC deposit instruction (min 10 USDC). Main wallet only: Pacifica credits the
    /// depositor's own account.
    pub fn deposit_instruction(
        &self,
        depositor: &Pubkey,
        amount_usdc: Decimal,
    ) -> Result<Instruction> {
        let cfg = self
            .cfg
            .deposit
            .as_ref()
            .ok_or_else(|| Error::Other("Pacifica deposit disabled (Config.deposit)".into()))?;
        deposit_ix(cfg, depositor, amount_usdc)
    }

    /// Read-only RPC check that `Config.deposit` is coherent: program executable,
    /// vault is a USDC token account owned by `central_state`.
    pub async fn verify_deposit_config(&self) -> Result<()> {
        let cfg = self
            .cfg
            .deposit
            .as_ref()
            .ok_or_else(|| Error::Other("Config.deposit not set".into()))?;
        let rpc = self
            .cfg
            .rpc_url
            .as_deref()
            .ok_or_else(|| Error::Other("Config.rpc_url not set".into()))?;
        let http = reqwest::Client::new();
        let get = |key: Pubkey| {
            let http = http.clone();
            async move {
                let body = json!({"jsonrpc":"2.0","id":1,"method":"getAccountInfo","params":[key.to_string(),{"encoding":"jsonParsed"}]});
                let v: Value = http
                    .post(rpc)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| transport_error(e, Kind::Read))?
                    .json()
                    .await
                    .map_err(|e| Error::Decode(e.without_url().to_string()))?;
                Ok::<Value, Error>(v["result"]["value"].clone())
            }
        };
        let program = get(cfg.program).await?;
        if program["executable"] != true {
            return Err(Error::Other(format!(
                "deposit program {} not executable",
                cfg.program
            )));
        }
        let vault = get(cfg.vault).await?;
        let info = &vault["data"]["parsed"]["info"];
        if info["mint"] != USDC_MINT || info["owner"] != cfg.central_state.to_string().as_str() {
            return Err(Error::Other(format!(
                "vault {} is not a USDC account of {}",
                cfg.vault, cfg.central_state
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Withdrawal {
    /// USDC, positive.
    pub amount: Decimal,
    /// Venue label, e.g. "withdraw".
    pub event_type: String,
    /// Unix ms.
    pub created_at: i64,
}

pub(crate) fn withdrawals(rows: &Value, since_ms: i64) -> Vec<Withdrawal> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let event_type = r.get("event_type")?.as_str()?;
            let created_at = r.get("created_at")?.as_i64()?;
            (event_type.starts_with("withdraw") && created_at >= since_ms).then(|| Withdrawal {
                amount: crate::parse::dec(r, "amount").unwrap_or_default().abs(),
                event_type: event_type.to_string(),
                created_at,
            })
        })
        .collect()
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::tests::FakeSigner;
    use crate::{Config, Pacifica};
    use std::str::FromStr;

    #[test]
    fn discriminator_matches_live_tx() {
        assert_eq!(
            anchor_discriminator("deposit"),
            [0xf2, 0x23, 0xc6, 0x89, 0x52, 0xe1, 0xf2, 0xb6]
        );
    }

    #[test]
    fn pdas_match_observed() {
        let c = DepositConfig::live();
        let ea = find_program_address(&[b"__event_authority"], &c.program).0;
        assert_eq!(
            ea.to_string(),
            "2cPFdP7ADcdQE2rG9BqASYAVosZv3PX5yCyTdYCfGq8V"
        );
        // Vault is the central state's USDC ATA: checks our ATA derivation.
        assert_eq!(ata(&c.central_state, &pk(USDC_MINT)), c.vault);
    }

    #[test]
    fn deposit_ix_layout() {
        let c = DepositConfig::live();
        let me = FakeSigner::main();
        use desk_model::Signer as _;
        let ix = deposit_ix(&c, &me.pubkey(), Decimal::from_str("12.5").unwrap()).unwrap();
        assert_eq!(ix.data.len(), 16);
        assert_eq!(&ix.data[8..], &12_500_000u64.to_le_bytes());
        assert_eq!(ix.accounts.len(), 10);
        assert!(ix.accounts[0].is_signer && ix.accounts[0].is_writable);
        assert_eq!(ix.accounts[1].pubkey, ata(&me.pubkey(), &pk(USDC_MINT)));
        assert_eq!(ix.accounts[9].pubkey, c.program);
        assert!(deposit_ix(&c, &me.pubkey(), Decimal::from(9)).is_err());
        assert!(deposit_ix(&c, &me.pubkey(), Decimal::from_str("10.0000001").unwrap()).is_err());
        // On by default, off when the config says so.
        assert_eq!(
            Pacifica::new(Config::default())
                .deposit_instruction(&me.pubkey(), Decimal::from(20))
                .unwrap()
                .program_id,
            c.program
        );
        assert!(
            Pacifica::new(Config {
                deposit: None,
                ..Config::default()
            })
            .deposit_instruction(&me.pubkey(), Decimal::from(20))
            .is_err()
        );
    }

    #[tokio::test]
    async fn agent_cannot_withdraw_or_bind() {
        let p = Pacifica::new(Config {
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let main = FakeSigner::main();
        let agent = FakeSigner::agent();
        use desk_model::Signer as _;
        p.set_main_account(Some(main.pubkey()));
        assert!(matches!(
            p.withdraw(&agent, Decimal::from(5)).await,
            Err(Error::Signer(_))
        ));
        assert!(matches!(
            p.bind_agent_wallet(&agent, &agent.pubkey()).await,
            Err(Error::Signer(_))
        ));
        assert!(matches!(
            p.approve_builder_code(&main, "x", Decimal::new(1, 3)).await,
            Err(Error::Rejected { .. })
        ));
        assert!(matches!(
            p.withdraw(&main, Decimal::from_str("0.5").unwrap()).await,
            Err(Error::Rejected { .. })
        ));
    }

    #[tokio::test]
    async fn claims_access_code_signed_by_main() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let srv = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            while !String::from_utf8_lossy(&req).contains("\"code\":") {
                let n = s.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
            }
            let ok = r#"{"success":true,"data":null}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{ok}",
                ok.len()
            );
            s.write_all(resp.as_bytes()).await.unwrap();
            String::from_utf8(req).unwrap()
        });
        let p = Pacifica::new(Config {
            rest_url: url,
            ..Config::default()
        });
        let main = FakeSigner::main();
        p.claim_access_code(&main, " BETA1 ").await.unwrap();
        let req = srv.await.unwrap();
        assert!(req.starts_with("POST /whitelist/claim"), "{req}");
        assert!(req.contains(r#""code":"BETA1""#), "{req}");
        assert!(req.contains(r#""agent_wallet":null"#), "{req}");
        assert!(matches!(
            p.claim_access_code(&main, "  ").await,
            Err(Error::Rejected { .. })
        ));
    }

    #[test]
    fn finds_withdrawals_since() {
        let rows = json!([
            {"amount":"57350.5","balance":"9","pending_balance":"0","event_type":"deposit","created_at":300},
            {"amount":"-2000","balance":"1","pending_balance":"0","event_type":"withdraw","created_at":200},
            {"amount":"-5","event_type":"withdraw","created_at":100}
        ]);
        let w = withdrawals(&rows, 150);
        assert_eq!(
            w,
            vec![Withdrawal {
                amount: Decimal::from(2000),
                event_type: "withdraw".into(),
                created_at: 200
            }]
        );
        assert_eq!(withdrawals(&rows, 0).len(), 2);
    }

    /// reqwest error text includes the URL; a keyed RPC/REST URL must never surface.
    #[tokio::test]
    async fn keyed_url_never_in_errors() {
        // Accept-then-drop server → non-connect send error; port 9 → connect error.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let _ = l.accept().await;
            }
        });
        for host in [addr.to_string(), "127.0.0.1:9".to_string()] {
            let url = format!("http://{host}/?api-key=SECRET123");
            let p = Pacifica::new(Config {
                rest_url: url.clone(),
                deposit: Some(DepositConfig::live()),
                rpc_url: Some(url),
                ..Config::default()
            });
            let errs = [
                p.verify_deposit_config().await.unwrap_err(),
                p.rest.post("/x", &json!({})).await.unwrap_err(),
                p.rest.get("/x", &[]).await.unwrap_err(),
            ];
            for e in errs {
                let s = format!("{e} {e:?}");
                assert!(!s.contains("SECRET123"), "{s}");
            }
        }
    }

    #[tokio::test]
    #[ignore = "live mainnet RPC; needs HELIUS_RPC_URL"]
    async fn observed_deposit_accounts_check_out() {
        let Ok(rpc) = std::env::var("HELIUS_RPC_URL") else {
            return;
        };
        let p = Pacifica::new(Config {
            deposit: Some(DepositConfig::live()),
            rpc_url: Some(rpc),
            ..Config::default()
        });
        p.verify_deposit_config().await.unwrap();
    }
}
