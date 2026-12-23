//! Sends SOL and tokens from the wallet to another Solana address.
//!
//! Three steps: `send_prepare` checks the address and builds and simulates the transaction,
//! `send_approve` asks for Touch ID or the password for exactly that send, `send_funds` signs and
//! sends it once. The bytes to be signed are read back and must hold the one transfer and
//! nothing else. An unknown result stays on record (transfers.rs) and is looked up, never resent.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use desk_jup_predict::tx::{Tx, VerifyPolicy};
use desk_model::{Decimal, Error, Pubkey, Result, SignPurpose, Signer};
use desk_phoenix::tx::{self, Landed, Rpc, send_and_confirm, spk};
use desk_phoenix::{AccountMeta, Instruction, Priority};
use desk_signer::MAIN;
use serde::Serialize;
use serde_json::{Value, json};
use ts_rs::TS;

use crate::app::{App, Password, blocking, unix_ms};
use crate::spot::{
    ATA, COMPUTE_BUDGET, CONFIRM_TIMEOUT, SOL_RESERVE_LAMPORTS, SYSTEM, TOKEN, TOKEN_2022, reject,
};
use crate::transfers::{MoveKind, MoveStatus, Moves, OwnMove};

/// Time to read the address before the prepared send is dropped.
const PREPARED_TTL_MS: i64 = 5 * 60_000;
const SIGNATURE_FEE: u64 = 5_000;
/// The most a send pays on top to be picked up faster: 0.0005 SOL.
const MAX_PRIORITY_LAMPORTS: u64 = 500_000;
/// Solana's minimum for an account without data.
const EMPTY_ACCOUNT_RENT: u64 = 890_880;
/// Mint extensions that change nothing about a plain transfer. Everything else is refused: fees
/// taken on the way, code that runs on a transfer, amounts that aren't what they show, frozen or
/// paused tokens.
const SAFE_EXTENSIONS: [&str; 8] = [
    "metadataPointer",
    "tokenMetadata",
    "mintCloseAuthority",
    "permanentDelegate",
    "groupPointer",
    "tokenGroup",
    "groupMemberPointer",
    "tokenGroupMember",
];

const POLICY: VerifyPolicy = VerifyPolicy {
    cosigners: &[],
    programs: &[COMPUTE_BUDGET, SYSTEM, TOKEN, TOKEN_2022, ATA],
};

/// What will be sent, for the user to check. `to` is the address in full.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SendPreview {
    pub id: String,
    pub to: String,
    /// None: SOL.
    pub mint: Option<String>,
    /// Exact decimal string.
    pub amount: String,
    /// The most the network takes.
    pub network_fee_sol: f64,
    /// One-time cost of the receiver's token account; 0 when it exists.
    pub account_cost_sol: f64,
    /// Things to be sure about before sending.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct TokenPart {
    mint: Pubkey,
    program: Pubkey,
    decimals: u8,
    from: Pubkey,
    to: Pubkey,
    creates: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Transfer {
    owner: Pubkey,
    to: Pubkey,
    raw: u64,
    token: Option<TokenPart>,
}

#[derive(Debug, Clone)]
struct Prepared {
    transfer: Transfer,
    cu: u32,
    micro_lamports: u64,
    /// The most lamports that may leave the wallet.
    max_out: u64,
    preview: SendPreview,
    at: i64,
}

static PREPARED: LazyLock<Mutex<HashMap<String, Prepared>>> = LazyLock::new(Default::default);

fn prepared() -> MutexGuard<'static, HashMap<String, Prepared>> {
    PREPARED.lock().unwrap_or_else(|e| e.into_inner())
}

fn sol(lamports: u64) -> f64 {
    lamports as f64 / 1e9
}

fn pk(s: &str) -> Pubkey {
    Pubkey::from_base58(s).expect("program id")
}

fn ata(owner: &Pubkey, program: &Pubkey, mint: &Pubkey) -> Pubkey {
    let seeds = [&owner.0[..], &program.0, &mint.0];
    let found = solana_pubkey::Pubkey::find_program_address(&seeds, &spk(&pk(ATA)));
    Pubkey(found.0.to_bytes())
}

/// `amount` in the token's smallest unit. More decimals than the token has is an error, not
/// rounded.
fn raw_amount(amount: Decimal, decimals: u8) -> Result<u64> {
    let bad = |m: String| reject("amount_invalid", m);
    let unit = 10u64
        .checked_pow(decimals.into())
        .ok_or_else(|| Error::Decode("token decimals".into()))?;
    let raw = amount
        .checked_mul(Decimal::from(unit))
        .ok_or_else(|| bad("The amount is too large".into()))?;
    if raw <= Decimal::ZERO {
        return Err(bad("Enter an amount".into()));
    }
    if raw != raw.trunc() {
        return Err(bad(format!("At most {decimals} decimals")));
    }
    (raw.normalize().to_string().parse()).map_err(|_| bad("The amount is too large".into()))
}

/// The address as typed, without looking at the chain.
fn parse_to(to: &str, owner: &Pubkey, mint: Option<&Pubkey>) -> Result<Pubkey> {
    let bad = |m: &str| Err(reject("address_invalid", m));
    let Ok(key) = Pubkey::from_base58(to.trim()) else {
        return bad("This is not a Solana address");
    };
    if key == *owner {
        return bad("This is your own wallet");
    }
    if Some(&key) == mint {
        return bad("This is the token's own address, not a wallet. Tokens sent there are lost");
    }
    if [SYSTEM, TOKEN, TOKEN_2022, ATA, COMPUTE_BUDGET].contains(&key.to_string().as_str()) {
        return bad("This is a Solana program, not a wallet. Funds sent there are lost");
    }
    Ok(key)
}

/// What the chain says about the destination: refused when funds would be lost there, else what
/// the user should be sure about. `account`: its `getAccountInfo` value.
fn judge(to: &Pubkey, account: &Value) -> Result<Vec<String>> {
    let program = account["owner"].as_str().unwrap_or(SYSTEM);
    if [TOKEN, TOKEN_2022].contains(&program) {
        return Err(reject(
            "address_invalid",
            "This is a token account or a token, not a wallet. Use the wallet address of the receiver",
        ));
    }
    if account["executable"] == true {
        return Err(reject(
            "address_invalid",
            "This is a program, not a wallet. Funds sent there are lost",
        ));
    }
    let mut warnings = vec![];
    if program != SYSTEM || !spk(to).is_on_curve() {
        warnings.push(
            "This address belongs to a program (a multisig vault, for example), not to a normal \
             wallet. Exchanges and most apps can't return funds sent to a wrong one"
                .into(),
        );
    } else if account.is_null() {
        warnings.push(
            "This address has never been used on Solana. That is normal for a new wallet, but \
             check every character"
                .into(),
        );
    }
    Ok(warnings)
}

/// Token program and decimals of a mint that can be sent safely.
fn check_mint(account: &Value) -> Result<(Pubkey, u8)> {
    let info = &account["data"]["parsed"]["info"];
    let program = account["owner"].as_str().unwrap_or_default();
    let decimals = info["decimals"].as_u64().and_then(|d| d.try_into().ok());
    let is_mint = account["data"]["parsed"]["type"] == "mint";
    let (true, true, Some(decimals)) = ([TOKEN, TOKEN_2022].contains(&program), is_mint, decimals)
    else {
        return Err(reject("mint_invalid", "This is not a token"));
    };
    let extensions = info["extensions"].as_array().into_iter().flatten();
    for e in extensions {
        let name = e["extension"].as_str().unwrap_or("unknown");
        if !SAFE_EXTENSIONS.contains(&name) {
            return Err(reject(
                "token_unsupported",
                format!(
                    "This token has its own transfer rules ({name}), so Desk doesn't send it. Use \
                     the issuer's app or another wallet"
                ),
            ));
        }
    }
    Ok((pk(program), decimals))
}

/// Raw amount in an own token account.
fn held(account: &Value) -> Result<u64> {
    let info = &account["data"]["parsed"]["info"];
    if info["state"] == "frozen" {
        return Err(reject(
            "frozen",
            "The issuer froze this token in your wallet",
        ));
    }
    if account.is_null() {
        return Ok(0);
    }
    (info["tokenAmount"]["amount"].as_str())
        .and_then(|a| a.parse().ok())
        .ok_or_else(|| Error::Decode("token account".into()))
}

/// Whether the receiver's token account is there. One that was handed to someone else is refused.
fn has_account(account: &Value, to: &Pubkey, mint: &Pubkey) -> Result<bool> {
    if account.is_null() || account["owner"] == SYSTEM {
        return Ok(false);
    }
    let info = &account["data"]["parsed"]["info"];
    let is = |field: &str, key: &Pubkey| info[field] == key.to_string().as_str();
    if !is("owner", to) || !is("mint", mint) {
        return Err(reject(
            "address_invalid",
            "The receiver's account for this token belongs to someone else. Ask for another address",
        ));
    }
    if info["state"] == "frozen" {
        return Err(reject(
            "frozen",
            "The receiver's account for this token is frozen",
        ));
    }
    Ok(true)
}

fn transfer_ixs(t: &Transfer) -> Vec<Instruction> {
    let meta = |k: &Pubkey, is_signer, is_writable| AccountMeta {
        pubkey: spk(k),
        is_signer,
        is_writable,
    };
    let Some(token) = &t.token else {
        let mut data = 2u32.to_le_bytes().to_vec();
        data.extend(t.raw.to_le_bytes());
        return vec![Instruction {
            program_id: spk(&pk(SYSTEM)),
            accounts: vec![meta(&t.owner, true, true), meta(&t.to, false, true)],
            data,
        }];
    };
    let mut ixs = vec![];
    if token.creates {
        ixs.push(Instruction {
            program_id: spk(&pk(ATA)),
            accounts: vec![
                meta(&t.owner, true, true),
                meta(&token.to, false, true),
                meta(&t.to, false, false),
                meta(&token.mint, false, false),
                meta(&pk(SYSTEM), false, false),
                meta(&token.program, false, false),
            ],
            // CreateIdempotent
            data: vec![1],
        });
    }
    // TransferChecked
    let mut data = vec![12];
    data.extend(t.raw.to_le_bytes());
    data.push(token.decimals);
    ixs.push(Instruction {
        program_id: spk(&token.program),
        accounts: vec![
            meta(&token.from, false, true),
            meta(&token.mint, false, false),
            meta(&token.to, false, true),
            meta(&t.owner, true, false),
        ],
        data,
    });
    ixs
}

/// Reads the bytes about to be signed: this transfer, its token account and the fee as prepared,
/// and not one instruction more.
fn check(tx: &Tx, t: &Transfer, cu: u32, micro_lamports: u64) -> Result<()> {
    tx.verify(&t.owner, &POLICY, &[])?;
    let wrong = |what: &str| {
        let m = format!("the transaction is not the one you confirmed ({what}). Nothing was sent");
        Err(reject("tx_verify_failed", m))
    };
    let only = |program: &str, want: Vec<(Vec<[u8; 32]>, Vec<u8>)>| -> Result<bool> {
        Ok(tx.ixs_of(program, &[])? == want)
    };
    let mut limit = vec![2];
    limit.extend(cu.to_le_bytes());
    let mut price = vec![3];
    price.extend(micro_lamports.to_le_bytes());
    if !only(COMPUTE_BUDGET, vec![(vec![], limit), (vec![], price)])? {
        return wrong("fee");
    }
    let (system, tokens, create) = match &t.token {
        None => {
            let mut data = vec![2, 0, 0, 0];
            data.extend(t.raw.to_le_bytes());
            (vec![(vec![t.owner.0, t.to.0], data)], vec![], vec![])
        }
        Some(k) => {
            let mut data = vec![12];
            data.extend(t.raw.to_le_bytes());
            data.push(k.decimals);
            let create = (
                vec![
                    t.owner.0,
                    k.to.0,
                    t.to.0,
                    k.mint.0,
                    pk(SYSTEM).0,
                    k.program.0,
                ],
                vec![1],
            );
            (
                vec![],
                vec![(vec![k.from.0, k.mint.0, k.to.0, t.owner.0], data)],
                if k.creates { vec![create] } else { vec![] },
            )
        }
    };
    let program = t.token.as_ref().map(|k| k.program.to_string());
    if !only(SYSTEM, system)? {
        return wrong("transfer");
    }
    for p in [TOKEN, TOKEN_2022] {
        let want = if program.as_deref() == Some(p) {
            tokens.clone()
        } else {
            vec![]
        };
        if !only(p, want)? {
            return wrong("token transfer");
        }
    }
    if !only(ATA, create)? {
        return wrong("token account");
    }
    Ok(())
}

/// The unsigned transaction and its last valid block height, checked.
async fn build(rpc: &Rpc, t: &Transfer, cu: u32, micro_lamports: u64) -> Result<(Tx, u64)> {
    let (blockhash, last_valid) = rpc.latest_blockhash().await?;
    let ixs = tx::with_budget(cu, micro_lamports, &transfer_ixs(t));
    let message = tx::compile(&spk(&t.owner), &ixs, blockhash)?;
    let tx = Tx::from_bytes(&tx::wire(&[[0; 64]], &tx::message_bytes(&message)))?;
    check(&tx, t, cu, micro_lamports)?;
    Ok((tx, last_valid))
}

/// Compute units used. An error if it would fail or take more than `max_out` from the wallet.
async fn simulate(rpc: &Rpc, tx: &Tx, t: &Transfer, max_out: u64) -> Result<u64> {
    let bytes = tx.to_bytes();
    let owner = spk(&t.owner);
    let before = rpc.balance(&owner).await?;
    let (cost, used) = tokio::try_join!(
        rpc.simulate_lamports_after(&bytes, &owner),
        rpc.simulate(&bytes)
    )?;
    if let Some(e) = cost.0.or(used.0) {
        let why = match tx::map_sim_error(&e, &used.2, &transfer_ixs(t)) {
            Error::Rejected { message, .. } => message,
            e => e.to_string(),
        };
        return Err(reject(
            "simulation_failed",
            format!("Solana would refuse this send: {why}. Nothing was sent"),
        ));
    }
    let after = cost
        .1
        .ok_or_else(|| Error::Decode("simulated balance".into()))?;
    if before.saturating_sub(after) > max_out {
        return Err(reject(
            "send_unsafe",
            "This send would take more SOL than shown. Nothing was sent",
        ));
    }
    Ok(used.1.unwrap_or(tx::MAX_CU.into()))
}

async fn account(rpc: &Rpc, key: &Pubkey) -> Result<Value> {
    let params = json!([key.to_string(), {"encoding": "jsonParsed", "commitment": "confirmed"}]);
    Ok(rpc.call("getAccountInfo", params).await?["value"].clone())
}

async fn prepare(
    rpc: &Rpc,
    owner: Pubkey,
    to: &str,
    mint: Option<&str>,
    amount: Decimal,
) -> Result<Prepared> {
    let mint = mint
        .map(|m| Pubkey::from_base58(m).map_err(|_| reject("mint_invalid", "not a token")))
        .transpose()?;
    let to = parse_to(to, &owner, mint.as_ref())?;
    let destination = account(rpc, &to).await?;
    let warnings = judge(&to, &destination)?;
    let lamports = rpc.balance(&spk(&owner)).await?;
    let mut account_cost = 0;
    let (raw, token) = match mint {
        None => {
            let raw = raw_amount(amount, 9)?;
            if destination.is_null() && raw < EMPTY_ACCOUNT_RENT {
                return Err(reject(
                    "amount_invalid",
                    format!(
                        "A new address needs at least {} SOL",
                        sol(EMPTY_ACCOUNT_RENT)
                    ),
                ));
            }
            (raw, None)
        }
        Some(mint) => {
            let (program, decimals) = check_mint(&account(rpc, &mint).await?)?;
            let raw = raw_amount(amount, decimals)?;
            let (from, to_account) = (ata(&owner, &program, &mint), ata(&to, &program, &mint));
            let (mine, theirs) = tokio::try_join!(account(rpc, &from), account(rpc, &to_account))?;
            if held(&mine)? < raw {
                return Err(reject(
                    "not_enough",
                    "Not enough of this token in the wallet",
                ));
            }
            let creates = !has_account(&theirs, &to, &mint)?;
            if creates {
                // Token-2022 accounts made this way also carry "immutable owner"
                let size = if program == pk(TOKEN) { 165 } else { 170 };
                let rent = rpc.call("getMinimumBalanceForRentExemption", json!([size]));
                account_cost =
                    (rent.await?.as_u64()).ok_or_else(|| Error::Decode("rent".into()))?;
            }
            let part = TokenPart {
                mint,
                program,
                decimals,
                from,
                to: to_account,
                creates,
            };
            (raw, Some(part))
        }
    };
    let sent = if token.is_none() { raw } else { 0 };
    let max_fee = SIGNATURE_FEE + MAX_PRIORITY_LAMPORTS;
    let needs = sent
        .saturating_add(account_cost)
        .saturating_add(if token.is_none() {
            SOL_RESERVE_LAMPORTS
        } else {
            max_fee + EMPTY_ACCOUNT_RENT
        });
    if lamports < needs {
        let m = if token.is_none() {
            let free = lamports.saturating_sub(SOL_RESERVE_LAMPORTS);
            let kept = sol(SOL_RESERVE_LAMPORTS);
            format!(
                "You can send up to {} SOL. {kept} SOL stays for fees",
                sol(free)
            )
        } else {
            format!(
                "This needs {} SOL for fees and the receiver's token account, the wallet has {}",
                sol(needs),
                sol(lamports)
            )
        };
        return Err(reject(tx::INSUFFICIENT_SOL, m));
    }
    let transfer = Transfer {
        owner,
        to,
        raw,
        token,
    };
    // the first run finds what it uses, the fee is set from that
    let probe_out = sent + account_cost + SIGNATURE_FEE;
    let (probe, _) = build(rpc, &transfer, tx::MAX_CU, 0).await?;
    let cu = tx::cu_limit(simulate(rpc, &probe, &transfer, probe_out).await?);
    let cap = MAX_PRIORITY_LAMPORTS * 1_000_000 / u64::from(cu);
    let writable = tx::writable_accounts(&transfer_ixs(&transfer));
    let micro_lamports = rpc.priority_fee(&writable, Priority::Normal).await.min(cap);
    let fee = SIGNATURE_FEE + (u64::from(cu) * micro_lamports).div_ceil(1_000_000);
    let decimals = transfer.token.as_ref().map_or(9, |k| k.decimals);
    let unit = Decimal::from(10u64.pow(decimals.into()));
    let preview = SendPreview {
        id: desk_engine::pair::new_id(),
        to: to.to_string(),
        mint: mint.map(|m| m.to_string()),
        amount: (Decimal::from(raw) / unit).normalize().to_string(),
        network_fee_sol: sol(fee),
        account_cost_sol: sol(account_cost),
        warnings,
    };
    Ok(Prepared {
        max_out: sent + account_cost + fee,
        transfer,
        cu,
        micro_lamports,
        preview,
        at: unix_ms(),
    })
}

/// Signs and sends `p` once. On record before it goes out; an unknown result stays there.
async fn execute(
    rpc: &Rpc,
    p: &Prepared,
    signer: &dyn Signer,
    moves: &Moves,
    timeout: Duration,
) -> Result<String> {
    let t = &p.transfer;
    if signer.pubkey() != t.owner {
        return Err(reject(
            "wallet_changed",
            "The wallet changed. Nothing was sent",
        ));
    }
    let (mut tx, last_valid) = build(rpc, t, p.cu, p.micro_lamports).await?;
    simulate(rpc, &tx, t, p.max_out).await?;
    let sig = tx.sign_user(signer, SignPurpose::Send).await?.to_base58();
    let id = &p.preview.id;
    moves.add(OwnMove {
        id: id.clone(),
        owner: t.owner.to_string(),
        kind: MoveKind::Send,
        venue: None,
        asset: p.preview.mint.clone().unwrap_or_else(|| "SOL".into()),
        amount: p.preview.amount.parse().unwrap_or_default(),
        to: Some(p.preview.to.clone()),
        at: unix_ms(),
        status: MoveStatus::Sent,
        tx: Some(sig.clone()),
        note: None,
        last_valid: Some(last_valid),
    })?;
    let failed = |code: &str, m: &str| {
        moves.settle(id, MoveStatus::Failed, None, Some(m.to_owned()));
        Err(reject(code, m))
    };
    match send_and_confirm(rpc, &tx.to_bytes(), &sig, last_valid, timeout).await? {
        Landed::Ok => {
            moves.settle(id, MoveStatus::Done, None, None);
            Ok(sig)
        }
        Landed::Failed(e) => failed("send_failed", &format!("Failed on Solana: {e}")),
        Landed::Expired => failed("expired", "It never reached Solana. Nothing moved"),
    }
}

impl App {
    /// Checks the address and the amount and shows what a send would do. Signs nothing.
    pub async fn send_prepare(
        &self,
        to: &str,
        mint: Option<&str>,
        amount: Decimal,
    ) -> Result<SendPreview> {
        let owner = self.owner()?;
        let p = prepare(&Rpc::new(&crate::rpc_url()), owner, to, mint, amount).await?;
        let preview = p.preview.clone();
        let mut all = prepared();
        all.retain(|_, p| unix_ms() - p.at < PREPARED_TTL_MS);
        all.insert(preview.id.clone(), p);
        Ok(preview)
    }

    /// Touch ID or the password for this one send.
    pub async fn send_approve(&self, id: &str, password: Option<Password>) -> Result<()> {
        let what = {
            let all = prepared();
            let p = &find(&all, id)?.preview;
            let asset = p.mint.as_deref().unwrap_or("SOL");
            format!("send {} {asset} to {}", p.amount, p.to)
        };
        let (keys, id) = (self.keys(), id.to_owned());
        blocking(move || keys.confirm_send(password.as_deref().map(String::as_str), &id, &what))
            .await
    }

    /// Sends what `send_prepare` showed and `send_approve` allowed; the transaction signature.
    pub async fn send_funds(&self, id: &str) -> Result<String> {
        let p = {
            let mut all = prepared();
            find(&all, id)?;
            all.remove(id).expect("just found")
        };
        let signer = self.signer(MAIN).await?.for_send(id);
        let rpc = Rpc::new(&crate::rpc_url());
        execute(&rpc, &p, &signer, &self.moves, CONFIRM_TIMEOUT).await
    }
}

fn find<'a>(all: &'a HashMap<String, Prepared>, id: &str) -> Result<&'a Prepared> {
    all.get(id)
        .filter(|p| unix_ms() - p.at < PREPARED_TTL_MS)
        .ok_or_else(|| {
            let m =
                "This took too long or was already sent. Check your transfers, then start again";
            reject("send_expired", m)
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use desk_model::Signature;

    use super::*;
    use crate::spot::fake_rpc;

    const ME: Pubkey = Pubkey([7; 32]);
    const USDC: &str = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
    /// A wallet: on the curve.
    const YOU: &str = "AJooF3xRkSx1PUC5Y9dNZHy9LMHcx5xKhPxj4iW4jepf";

    fn code<T: std::fmt::Debug>(r: Result<T>) -> String {
        match r.unwrap_err() {
            Error::Rejected { code, .. } => code,
            e => format!("{e:?}"),
        }
    }

    fn sol_send() -> Transfer {
        Transfer {
            owner: ME,
            to: pk(YOU),
            raw: 1_000,
            token: None,
        }
    }

    fn token_send(creates: bool) -> Transfer {
        let (mint, program, to) = (pk(USDC), pk(TOKEN), pk(YOU));
        Transfer {
            owner: ME,
            to,
            raw: 5_000_000,
            token: Some(TokenPart {
                mint,
                program,
                decimals: 6,
                from: ata(&ME, &program, &mint),
                to: ata(&to, &program, &mint),
                creates,
            }),
        }
    }

    fn tx_of(ixs: &[Instruction]) -> Tx {
        let m = tx::compile(&spk(&ME), ixs, Default::default()).unwrap();
        Tx::from_bytes(&tx::wire(&[[0; 64]], &tx::message_bytes(&m))).unwrap()
    }

    #[test]
    fn a_wrong_address_is_refused_or_warned_about() {
        let mint = pk(USDC);
        let parse = |s: &str| parse_to(s, &ME, Some(&mint));
        assert_eq!(parse(&format!(" {YOU}\n")).unwrap(), pk(YOU));
        for bad in [
            "",
            "hello",
            // too short, too long, an Ethereum address
            &YOU[2..],
            &format!("{YOU}1"),
            "0x7a3f0000000000000000000000000000000c91e4",
            &ME.to_string(),
            USDC,
            SYSTEM,
            TOKEN,
        ] {
            assert_eq!(code(parse(bad)), "address_invalid", "{bad}");
        }

        let owned = |by: &str| json!({"owner": by, "executable": false});
        assert!(judge(&pk(YOU), &owned(SYSTEM)).unwrap().is_empty());
        assert_eq!(judge(&pk(YOU), &Value::Null).unwrap().len(), 1, "unused");
        assert_eq!(
            judge(&pk(YOU), &owned(YOU)).unwrap().len(),
            1,
            "a program's"
        );
        let off_curve = ata(&pk(YOU), &pk(TOKEN), &mint);
        assert_eq!(judge(&off_curve, &Value::Null).unwrap().len(), 1);
        assert!(judge(&pk(YOU), &owned(TOKEN)).is_err(), "a token account");
        let program =
            json!({"owner": "BPFLoaderUpgradeab1e11111111111111111111111", "executable": true});
        assert!(judge(&pk(YOU), &program).is_err());
    }

    #[test]
    fn amounts_are_exact() {
        let raw = |s: &str, d| raw_amount(s.parse().unwrap(), d);
        assert_eq!(raw("1.5", 9).unwrap(), 1_500_000_000);
        assert_eq!(raw("0.000001", 6).unwrap(), 1);
        assert_eq!(raw("18446744073709551615", 0).unwrap(), u64::MAX);
        for (s, d) in [
            ("0", 6),
            ("-1", 6),
            ("0.0000001", 6),
            ("18446744073709551616", 0),
        ] {
            assert_eq!(code(raw(s, d)), "amount_invalid", "{s}");
        }
    }

    #[test]
    fn tokens_with_their_own_transfer_rules_are_refused() {
        let mint = |program: &str, extensions: Value| json!({"owner": program, "data": {"parsed": {"type": "mint", "info": {"decimals": 6, "extensions": extensions}}}});
        let ext = |name: &str| json!([{"extension": name}]);
        assert_eq!(
            check_mint(&mint(TOKEN, Value::Null)).unwrap(),
            (pk(TOKEN), 6)
        );
        check_mint(&mint(TOKEN_2022, ext("tokenMetadata"))).unwrap();
        for name in [
            "transferFeeConfig",
            "transferHook",
            "nonTransferable",
            "scaledUiAmountConfig",
            "pausableConfig",
            "defaultAccountState",
            "somethingNew",
        ] {
            assert_eq!(
                code(check_mint(&mint(TOKEN_2022, ext(name)))),
                "token_unsupported"
            );
        }
        assert_eq!(code(check_mint(&mint(YOU, Value::Null))), "mint_invalid");
        assert_eq!(code(check_mint(&Value::Null)), "mint_invalid");
    }

    #[test]
    fn the_receivers_token_account_must_be_theirs() {
        let mint = pk(USDC);
        let at = |owner: &str, state: &str| json!({"owner": TOKEN, "data": {"parsed": {"info": {"owner": owner, "mint": USDC, "state": state}}}});
        let has = |v: &Value| has_account(v, &pk(YOU), &mint);
        assert!(!has(&Value::Null).unwrap());
        assert!(has(&at(YOU, "initialized")).unwrap());
        assert_eq!(
            code(has(&at(&ME.to_string(), "initialized"))),
            "address_invalid"
        );
        assert_eq!(code(has(&at(YOU, "frozen"))), "frozen");
    }

    #[test]
    fn only_the_confirmed_transfer_is_ever_signed() {
        for t in [sol_send(), token_send(false), token_send(true)] {
            let good = transfer_ixs(&t);
            let signs = |ixs: &[Instruction]| check(&tx_of(ixs), &t, 200, 3);
            signs(&tx::with_budget(200, 3, &good)).unwrap();

            assert!(signs(&tx::with_budget(200, 4, &good)).is_err(), "fee");
            assert!(signs(&good).is_err(), "no fee set");
            let mut changed = t.clone();
            changed.raw += 1;
            assert!(signs(&tx::with_budget(200, 3, &transfer_ixs(&changed))).is_err());
            let mut twice = good.clone();
            twice.extend(good.clone());
            assert!(signs(&tx::with_budget(200, 3, &twice)).is_err());

            // another receiver, in every place one is named
            for (i, ix) in good.iter().enumerate() {
                for a in 0..ix.accounts.len() {
                    let mut other = good.clone();
                    if other[i].accounts[a].is_signer {
                        continue;
                    }
                    other[i].accounts[a].pubkey = spk(&Pubkey([9; 32]));
                    let r = signs(&tx::with_budget(200, 3, &other));
                    assert!(r.is_err(), "instruction {i}, account {a}");
                }
            }

            // anything on top
            let mut more = good.clone();
            more.push(transfer_ixs(&sol_send()).remove(0));
            assert!(signs(&tx::with_budget(200, 3, &more)).is_err());
        }
        // made an account nobody was told about
        let quiet = tx::with_budget(200, 3, &transfer_ixs(&token_send(true)));
        assert!(check(&tx_of(&quiet), &token_send(false), 200, 3).is_err());
    }

    /// Signs with zeros and counts.
    #[derive(Default)]
    struct Count(AtomicUsize);

    #[async_trait::async_trait]
    impl Signer for Count {
        fn pubkey(&self) -> Pubkey {
            ME
        }
        async fn sign(&self, _: &[u8], purpose: SignPurpose) -> Result<Signature> {
            assert_eq!(purpose, SignPurpose::Send);
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Signature([1; 64]))
        }
    }

    fn chain(sim_err: Value, after: u64, seen: Value, height: u64) -> Rpc {
        let hash = json!({"value": {"blockhash": SYSTEM, "lastValidBlockHeight": 100}});
        let sim = json!({"value": {"err": sim_err, "logs": [], "unitsConsumed": 450, "accounts": [{"lamports": after}]}});
        fake_rpc(&[
            (
                "getAccountInfo",
                json!({"value": {"owner": SYSTEM, "executable": false}}),
            ),
            ("getBalance", json!({"value": 1_000_000_000})),
            ("getLatestBlockhash", hash),
            ("simulateTransaction", sim),
            (
                "getPriorityFeeEstimate",
                json!({"priorityFeeEstimate": 1e12}),
            ),
            ("sendTransaction", json!("sig")),
            ("getSignatureStatuses", json!({"value": [seen]})),
            ("getBlockHeight", json!(height)),
        ])
    }

    fn moves(name: &str) -> Moves {
        let dir = std::env::temp_dir().join(format!("desk-send-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Moves::new(&dir)
    }

    /// 0.5 SOL of 1; at most half a thousandth goes to the network.
    async fn half(rpc: &Rpc) -> Result<Prepared> {
        prepare(rpc, ME, YOU, None, "0.5".parse().unwrap()).await
    }

    #[tokio::test]
    async fn a_send_shows_its_cost_and_keeps_sol_for_fees() {
        let rpc = chain(Value::Null, 499_995_000, Value::Null, 0);
        let p = half(&rpc).await.unwrap();
        assert_eq!(
            (p.preview.amount.as_str(), p.preview.to.as_str()),
            ("0.5", YOU)
        );
        assert!(p.preview.network_fee_sol <= 0.000_505_001, "capped");
        assert_eq!(p.preview.account_cost_sol, 0.0);
        let all = prepare(&rpc, ME, YOU, None, "0.995".parse().unwrap()).await;
        assert_eq!(code(all), tx::INSUFFICIENT_SOL);
        // the simulation takes more than the send may
        let greedy = chain(Value::Null, 400_000_000, Value::Null, 0);
        assert_eq!(code(half(&greedy).await), "send_unsafe");
    }

    #[tokio::test]
    async fn a_send_is_signed_only_after_a_good_simulation_and_an_unknown_one_stays_on_record() {
        let ok = json!({"err": null, "confirmationStatus": "confirmed"});
        let broke = json!({"err": "Broke", "confirmationStatus": "confirmed"});
        let fine = chain(Value::Null, 499_995_000, ok.clone(), 0);
        let p = half(&fine).await.unwrap();
        let wait = Duration::from_secs(1);
        let run = async |name: &str, rpc: Rpc| {
            let (m, s) = (moves(name), Count::default());
            let r = execute(&rpc, &p, &s, &m, wait).await;
            let on_record = m.of(&ME.to_string()).unwrap().first().map(|m| m.status);
            (r, s.0.load(Ordering::SeqCst), on_record)
        };

        let (r, _, status) = run("ok", fine).await;
        assert_eq!((r.is_ok(), status), (true, Some(MoveStatus::Done)));

        let bad = chain(json!("AccountNotFound"), 0, ok, 0);
        let (r, signed, status) = run("sim", bad).await;
        assert_eq!(
            (code(r).as_str(), signed, status),
            ("simulation_failed", 0, None)
        );

        let failed = chain(Value::Null, 499_995_000, broke, 0);
        let (r, _, status) = run("failed", failed).await;
        assert_eq!(
            (code(r).as_str(), status),
            ("send_failed", Some(MoveStatus::Failed))
        );

        let lost = chain(Value::Null, 499_995_000, Value::Null, 0);
        let (r, signed, status) = run("lost", lost).await;
        assert!(matches!(r, Err(Error::Unknown(_))));
        assert_eq!((signed, status), (1, Some(MoveStatus::Sent)));
    }
}
