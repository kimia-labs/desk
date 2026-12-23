//! Protected sending: the swap goes only to Jito's block engine, as a bundle that pays a tip, so it
//! never sits where sandwich bots read it. Nothing here falls back to the public way.
//! Docs: docs.jito.wtf/lowlatencytxnsend (`bundleOnly`, tip accounts, 1 request a second).

use std::path::Path;
use std::sync::RwLock;

use base64::Engine;
use desk_phoenix::tx::confirm_only;
use tokio::time::Instant;

use super::*;

const URL: &str = "https://mainnet.block-engine.jito.wtf/api/v1/transactions?bundleOnly=true";
const FILE: &str = "swap-protection.json";
const MIN_TIP: u32 = 1_000;
/// Jito allows one request a second; the same signed transaction is offered again this often.
const AGAIN: Duration = Duration::from_secs(3);
/// `getTipAccounts`, the same eight on every block engine.
const TIP_ACCOUNTS: [&str; 8] = [
    "HFqU5x63VTqvQss8hp11i4wVV8bD44PvwucfZ2bU7gRe",
    "96gYZGLnJYVFmbjzopPSU6QiEV5fGqZNyN9nmNhvrZU5",
    "Cw8CFyM9FkoMi7K7Crf6HNQqf4uEMzpKw6QNghXLvLkY",
    "ADaUMid9yfUytqMBgopwjb2DTLSokTSzL1zt6iGPaS49",
    "DfXygSm4jCyNCybVYYK6DwvWqjKee8pbDmJGcLWNDXjh",
    "ADuUkR4vqLUMWXxW9gh6D6L8pMSawimctcNZ5pGwDcEt",
    "3AVi9Tg9Uo68tJfuvoKvqKNWKkC5wPdSSdeBnizKZ6jT",
    "DttWaMuVvTiduZRnguLF7jNxTgiMBZ1hyAumKUiL2KRL",
];

/// None: off. The one place every swap reads it from, so no path can miss it.
static TIP: RwLock<Option<u32>> = RwLock::new(None);

pub(crate) fn tip() -> Option<u32> {
    *TIP.read().unwrap_or_else(|e| e.into_inner())
}

/// At launch. Returns what to tell the user when the saved choice could not be read.
pub(crate) fn load(dir: &Path) -> Option<String> {
    let saved = crate::files::load::<Option<u32>>(&dir.join(FILE), "swap protection setting");
    *TIP.write().unwrap_or_else(|e| e.into_inner()) =
        saved.value.flatten().filter(|t| validate(*t).is_ok());
    (saved.problem).map(|_| {
        "The saved swap protection setting could not be read. Check it in the spot ticket before \
         you trade"
            .into()
    })
}

fn validate(tip: u32) -> Result<()> {
    if (MIN_TIP..=MAX_PRIORITY_LAMPORTS).contains(&tip) {
        return Ok(());
    }
    Err(reject(
        "tip_invalid",
        format!("the tip must be {MIN_TIP} to {MAX_PRIORITY_LAMPORTS} lamports"),
    ))
}

pub(crate) fn set(dir: &Path, tip: Option<u32>) -> Result<()> {
    tip.map_or(Ok(()), validate)?;
    let mut now = TIP.write().unwrap_or_else(|e| e.into_inner());
    crate::files::save(&dir.join(FILE), &tip)
        .map_err(|e| Error::Other(format!("swap protection not saved: {e}")))?;
    *now = tip;
    Ok(())
}

pub(super) fn request(tip: u32) -> Value {
    json!({ "jitoTipLamports": tip })
}

/// True for the tip transfer the user agreed to: their tip at most, straight to a Jito account.
/// A tip account out of a lookup table is refused: Jito would not count it.
pub(super) fn is_tip(accounts: &[[u8; 32]], data: &[u8], loaded: &[[u8; 32]], max: u32) -> bool {
    let [_, to] = accounts else { return false };
    let lamports = match data {
        [2, 0, 0, 0, amount @ ..] => amount.try_into().map(u64::from_le_bytes),
        _ => return false,
    };
    TIP_ACCOUNTS.contains(&Pubkey(*to).to_string().as_str())
        && !loaded.contains(to)
        && lamports.is_ok_and(|l| (u64::from(MIN_TIP)..=max.into()).contains(&l))
}

/// Tip a landed tx (`getTransaction` json) paid, in lamports.
pub(super) fn tip_paid(tx: &Value) -> u64 {
    let keys = tx["transaction"]["message"]["accountKeys"].as_array();
    (keys.into_iter().flatten().enumerate())
        .filter(|(_, k)| k.as_str().is_some_and(|k| TIP_ACCOUNTS.contains(&k)))
        .filter_map(|(i, _)| {
            let lamports = |k: &str| tx["meta"][k][i].as_u64();
            lamports("postBalances")?.checked_sub(lamports("preBalances")?)
        })
        .sum()
}

async fn offer(url: &str, tx: &str) -> Result<()> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "sendTransaction",
        "params": [tx, {"encoding": "base64"}]});
    let r = jup(HTTP.post(url).json(&body)).await?;
    match &r["error"] {
        Value::Null => Ok(()),
        e => Err(reject("jito", e["message"].as_str().unwrap_or("refused"))),
    }
}

/// Offers the signed tx to Jito until it lands or can't any more. Only our own RPC says whether
/// it landed. The bundle either lands whole or costs nothing, tip included.
pub(super) async fn send_and_confirm(
    rpc: &Rpc,
    tx: &[u8],
    sig: &str,
    last_valid: u64,
) -> Result<Landed> {
    deliver(rpc, URL, tx, sig, last_valid, CONFIRM_TIMEOUT).await
}

async fn deliver(
    rpc: &Rpc,
    url: &str,
    tx: &[u8],
    sig: &str,
    last_valid: u64,
    timeout: Duration,
) -> Result<Landed> {
    let tx = base64::engine::general_purpose::STANDARD.encode(tx);
    let give_up = Instant::now() + timeout;
    let mut is_first = true;
    loop {
        match offer(url, &tx).await {
            // refused at the first try: Jito doesn't have it, and nobody else was asked
            Err(Error::Rejected { message, .. }) if is_first => {
                return Err(reject(
                    "protected_refused",
                    format!(
                        "Jito refused the swap: {message}. Nothing was sent. Desk doesn't send it \
                         the public way while protection is on"
                    ),
                ));
            }
            Err(e) => tracing::debug!(error = %e, "jito did not take the swap this time"),
            Ok(()) => {}
        }
        is_first = false;
        match confirm_only(rpc, sig, last_valid, AGAIN).await {
            Err(Error::Unknown(_)) if Instant::now() < give_up => {}
            r => return r,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::pending::tests::{rpc, serve};
    use super::*;

    #[test]
    fn only_the_agreed_tip_to_a_jito_account_counts() {
        let jito = Pubkey::from_base58(TIP_ACCOUNTS[3]).unwrap().0;
        let pay = |n: u64| [&[2, 0, 0, 0][..], &n.to_le_bytes()].concat();
        let me = [1; 32];
        assert!(is_tip(&[me, jito], &pay(5_000), &[], 5_000));
        assert!(is_tip(&[me, jito], &pay(1_000), &[], 5_000));
        assert!(!is_tip(&[me, jito], &pay(5_001), &[], 5_000), "above it");
        assert!(!is_tip(&[me, jito], &pay(999), &[], 5_000), "too small");
        assert!(!is_tip(&[me, [6; 32]], &pay(5_000), &[], 5_000));
        assert!(
            !is_tip(&[me, jito], &pay(5_000), &[jito], 5_000),
            "looked up"
        );
        assert!(!is_tip(&[me, jito], &[3, 0, 0, 0], &[], 5_000));
    }

    #[test]
    fn the_paid_tip_is_read_from_the_transaction() {
        let tx = json!({"transaction": {"message": {"accountKeys": ["me", "x", TIP_ACCOUNTS[0]]}},
            "meta": {"preBalances": [9, 1, 70], "postBalances": [1, 5, 1070]}});
        assert_eq!(tip_paid(&tx), 1_000);
        assert_eq!(tip_paid(&json!({})), 0);
    }

    #[test]
    fn the_choice_survives_a_restart_and_its_limits_hold() {
        let dir = std::env::temp_dir().join(format!("desk-jito-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(set(&dir, Some(999)).is_err());
        assert!(set(&dir, Some(MAX_PRIORITY_LAMPORTS + 1)).is_err());
        // written by hand: `set` would switch it on for the tests running beside this one
        crate::files::save(&dir.join(FILE), &Some(20_000_u32)).unwrap();
        let read = crate::files::load::<Option<u32>>(&dir.join(FILE), "x").value;
        assert_eq!(read, Some(Some(20_000)));
    }

    /// Protection on: the public RPC is never asked to send, whatever Jito answers.
    #[tokio::test]
    async fn protected_swaps_never_go_out_the_public_way() {
        let ok = json!({"value": [{"err": null, "confirmationStatus": "confirmed"}]});
        let unseen = json!({"value": [null]});
        // answering an unlisted method panics the server thread, so a public send would fail this
        let node = |status: &Value| {
            rpc(&[
                ("getSignatureStatuses", status.clone()),
                ("getBlockHeight", json!(200)),
            ])
        };
        let (url, asked) = serve(|_| json!({"result": "sig"}));
        let run = async |rpc: Rpc, url: &str, last_valid| {
            deliver(&rpc, url, b"tx", "sig", last_valid, Duration::from_secs(5)).await
        };
        assert_eq!(run(node(&ok), &url, 300).await.unwrap(), Landed::Ok);
        assert_eq!(asked.lock().unwrap()[0]["method"], "sendTransaction");
        assert_eq!(
            run(node(&unseen), &url, 100).await.unwrap(),
            Landed::Expired
        );

        let (url, asked) = serve(|_| json!({"error": {"message": "bad tip"}}));
        let e = run(node(&ok), &url, 300).await.unwrap_err().to_string();
        assert!(
            e.contains("Nothing was sent") && e.contains("bad tip"),
            "{e}"
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
    }
}
