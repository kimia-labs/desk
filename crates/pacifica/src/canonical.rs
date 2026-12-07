//! Pacifica signing: canonical JSON exactly like Python
//! `json.dumps(sort_keys-recursive, separators=(",",":"), ensure_ascii=True)`.
//! Hand-written so it never depends on `serde_json::Map` order (`preserve_order`
//! feature unification) and escapes non-ASCII as `\uXXXX` (serde_jcs does not).

use desk_model::{Error, Pubkey, Result, SignPurpose, Signer};
use serde_json::{Map, Value, json};

/// Writes `v` canonically. Floats are refused: signed data carries decimal strings.
pub fn canonical(v: &Value) -> Result<String> {
    let mut out = String::new();
    write(v, &mut out)?;
    Ok(out)
}

fn write(v: &Value, out: &mut String) -> Result<()> {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if n.is_f64() {
                return Err(Error::Other(format!("float {n} in signed payload")));
            }
            out.push_str(&n.to_string());
        }
        Value::String(s) => write_str(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out)?;
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort(); // Python sorts by code point; Rust String Ord is byte order = same for UTF-8
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(k, out);
                out.push(':');
                write(&m[k.as_str()], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

/// The exact bytes Pacifica verifies.
pub fn message(
    op: &str,
    data: &Map<String, Value>,
    timestamp: i64,
    expiry_window: i64,
) -> Result<String> {
    canonical(&json!({
        "timestamp": timestamp,
        "expiry_window": expiry_window,
        "type": op,
        "data": data,
    }))
}

/// Signs `op` + `data` and returns the flattened request body:
/// `{account, agent_wallet, signature, timestamp, expiry_window, ...data}`.
/// `account` is the main wallet; when the signer is a different key it is sent as the agent.
pub async fn signed_body(
    op: &str,
    data: Map<String, Value>,
    account: Pubkey,
    signer: &dyn Signer,
    purpose: SignPurpose,
    timestamp: i64,
    expiry_window: i64,
) -> Result<Value> {
    let msg = message(op, &data, timestamp, expiry_window)?;
    let sig = signer.sign(msg.as_bytes(), purpose).await?;
    let signer_pk = signer.pubkey();
    let mut body = Map::new();
    body.insert("account".into(), account.to_string().into());
    body.insert(
        "agent_wallet".into(),
        if signer_pk == account {
            Value::Null
        } else {
            signer_pk.to_string().into()
        },
    );
    body.insert("signature".into(), sig.to_base58().into());
    body.insert("timestamp".into(), timestamp.into());
    body.insert("expiry_window".into(), expiry_window.into());
    // Payload last so bind_agent_wallet's own `agent_wallet` (the key being bound) wins.
    body.extend(data);
    Ok(Value::Object(body))
}

/// A signed op ready to send: endpoint, op type, payload.
pub(crate) struct Built {
    pub path: &'static str,
    pub op: &'static str,
    pub data: Map<String, Value>,
}

/// Signs with a timestamp taken right before signing. If signing itself (Touch ID) ate more
/// than a third of the expiry, signs once more with a fresh timestamp (Trade signs are silent
/// inside the unlock window). Returns the body and the timestamp that was signed.
pub(crate) async fn signed_body_fresh(
    req: &Built,
    account: Pubkey,
    signer: &dyn Signer,
    purpose: SignPurpose,
    expiry_window: i64,
    now: impl Fn() -> i64,
) -> Result<(Value, i64)> {
    let mut ts = now();
    let mut body = signed_body(
        req.op,
        req.data.clone(),
        account,
        signer,
        purpose,
        ts,
        expiry_window,
    )
    .await?;
    if now() - ts > expiry_window / 3 {
        ts = now();
        body = signed_body(
            req.op,
            req.data.clone(),
            account,
            signer,
            purpose,
            ts,
            expiry_window,
        )
        .await?;
    }
    Ok((body, ts))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use async_trait::async_trait;
    use desk_model::Signature;
    use ed25519_dalek::{Signer as _, SigningKey};

    pub struct FakeSigner(pub SigningKey);

    impl FakeSigner {
        pub fn main() -> Self {
            let seed: [u8; 32] = std::array::from_fn(|i| i as u8);
            Self(SigningKey::from_bytes(&seed))
        }
        pub fn agent() -> Self {
            Self(SigningKey::from_bytes(&[7u8; 32]))
        }
    }

    #[async_trait]
    impl Signer for FakeSigner {
        fn pubkey(&self) -> Pubkey {
            Pubkey(self.0.verifying_key().to_bytes())
        }
        async fn sign(&self, m: &[u8], _: SignPurpose) -> Result<Signature> {
            Ok(Signature(self.0.sign(m).to_bytes()))
        }
    }

    const TS: i64 = 1748970123456;
    const CLOID: &str = "12345678-1234-1234-1234-123456789abc";

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    async fn check(signer: &FakeSigner, op: &str, data: Value, want_msg: &str, want_sig: &str) {
        let msg = message(op, &obj(data), TS, 5000).unwrap();
        assert_eq!(msg, want_msg, "{op}");
        let sig = signer
            .sign(msg.as_bytes(), SignPurpose::Trade)
            .await
            .unwrap();
        assert_eq!(sig.to_base58(), want_sig, "{op}");
    }

    #[test]
    fn keys_match_research() {
        assert_eq!(
            FakeSigner::main().pubkey().to_string(),
            "FAe4sisG95oZ42w7buUn5qEE4TAnfTTFPiguZUHmhiF"
        );
        assert_eq!(
            FakeSigner::agent().pubkey().to_string(),
            "GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB"
        );
    }

    #[tokio::test]
    async fn seven_vectors() {
        let main = FakeSigner::main();
        let agent = FakeSigner::agent();
        check(&main, "create_order",
            json!({"amount":"0.1","client_order_id":CLOID,"price":"100000","reduce_only":false,"side":"bid","symbol":"BTC","tif":"GTC"}),
            r#"{"data":{"amount":"0.1","client_order_id":"12345678-1234-1234-1234-123456789abc","price":"100000","reduce_only":false,"side":"bid","symbol":"BTC","tif":"GTC"},"expiry_window":5000,"timestamp":1748970123456,"type":"create_order"}"#,
            "44hTdxjK2fdyLA8ABqLWswGAUYewSH6pZhFAYxMt9owf4hV5iBqPMp2q7QoZ7jM658pMKfVpyHJ2Sjh2D812Dcnz").await;
        check(&main, "set_position_tpsl",
            json!({"symbol":"BTC","side":"ask","take_profit":{"stop_price":"120000","limit_price":"120300","amount":"0.1","client_order_id":CLOID},"stop_loss":{"stop_price":"99800"}}),
            r#"{"data":{"side":"ask","stop_loss":{"stop_price":"99800"},"symbol":"BTC","take_profit":{"amount":"0.1","client_order_id":"12345678-1234-1234-1234-123456789abc","limit_price":"120300","stop_price":"120000"}},"expiry_window":5000,"timestamp":1748970123456,"type":"set_position_tpsl"}"#,
            "48DVHweCKvyS7kJtRirAb1P49JmeD1jJBxZLMe5hvTc6AiW5dqmymQnF1mxFP5k9B19VLMnLsjAEfhrPZkgmpV99").await;
        check(&main, "bind_agent_wallet",
            json!({"agent_wallet":"GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB"}),
            r#"{"data":{"agent_wallet":"GmaDrppBC7P5ARKV8g3djiwP89vz1jLK23V2GBjuAEGB"},"expiry_window":5000,"timestamp":1748970123456,"type":"bind_agent_wallet"}"#,
            "4tPqfzZqVZBVp1fPi6vGgqVQU7PBFaEWy5AZzrU83Qt7fKD8M963xAhM7AqrVdLyPC71yzVXMQW155D1FGAQMe54").await;
        check(&agent, "create_market_order",
            json!({"symbol":"BTC","amount":"0.1","side":"bid","slippage_percent":"0.5","reduce_only":false,"client_order_id":CLOID}),
            r#"{"data":{"amount":"0.1","client_order_id":"12345678-1234-1234-1234-123456789abc","reduce_only":false,"side":"bid","slippage_percent":"0.5","symbol":"BTC"},"expiry_window":5000,"timestamp":1748970123456,"type":"create_market_order"}"#,
            "4K8AhWS4Q9A4HPS2S15ScYjUYBNww2oc1pLdGHBJtyn8bYdrWszaxsByjbvDBBtRbTPKWzkFp12zeWJbJ8TnAPFC").await;
        check(&main, "cancel_order",
            json!({"symbol":"BTC","order_id":42069}),
            r#"{"data":{"order_id":42069,"symbol":"BTC"},"expiry_window":5000,"timestamp":1748970123456,"type":"cancel_order"}"#,
            "3QYCRL8VYXTEFZrcinczERzqVdfgebUBkT3VwLtKKoZrbK67Mt9RtaNMx3yizYBbAbgPvftbdRcaPR1em8Jbbio8").await;
        check(&main, "cancel_all_orders",
            json!({"all_symbols":true,"exclude_reduce_only":false}),
            r#"{"data":{"all_symbols":true,"exclude_reduce_only":false},"expiry_window":5000,"timestamp":1748970123456,"type":"cancel_all_orders"}"#,
            "wF6gWCnYNjEDDvjsNb9hZ7zaPRstnq4hrYgc8dTJmcEuhxFVZSxeLF4xbh2N1aosCaSKjWEZJHC4XK9XhwYrNff").await;
        // ensure_ascii parity: é must go out as backslash-u00e9; raw UTF-8 would sign different bytes.
        let want = format!(
            r#"{{"data":{{"nil":null,"note":"caf{}u00e9"}},"expiry_window":5000,"timestamp":1748970123456,"type":"unicode_probe"}}"#,
            '\\'
        );
        check(&main, "unicode_probe",
            json!({"note":"caf\u{e9}","nil":null}),
            &want,
            "54RU8SrLg56cWuZvyTnFVEJFgMJHNcREJKiEMWQ5DDWSpr4gYhZ13rRB4kZqoX8tiVNqpYiBuN1YZQXD8mGZ8EAx").await;
    }

    #[test]
    fn escapes_like_python() {
        let s = canonical(&json!({"a":"\"\\\n\u{1}\u{7f}😀","b":[{"z":1,"y":true}]})).unwrap();
        let b = '\\';
        let want = format!(
            r#"{{"a":"{b}"{b}{b}{b}n{b}u0001{b}u007f{b}ud83d{b}ude00","b":[{{"y":true,"z":1}}]}}"#
        );
        assert_eq!(s, want);
        assert!(canonical(&json!({"x": 0.5})).is_err());
    }

    #[tokio::test]
    async fn slow_prompt_re_signs_with_fresh_timestamp() {
        use std::sync::atomic::{AtomicI64, Ordering};
        let main = FakeSigner::main();
        let req = Built {
            path: "/orders/cancel",
            op: "cancel_order",
            data: obj(json!({"symbol":"BTC","order_id":1})),
        };
        // Clock jumps 20s across the first sign (a long Touch ID prompt).
        let calls = AtomicI64::new(0);
        let now = || match calls.fetch_add(1, Ordering::SeqCst) {
            0 => 1_000,
            1 => 21_000,
            _ => 21_001,
        };
        let (body, ts) =
            signed_body_fresh(&req, main.pubkey(), &main, SignPurpose::Trade, 30_000, now)
                .await
                .unwrap();
        assert_eq!(ts, 21_001);
        assert_eq!(body["timestamp"], 21_001);
        let want = signed_body(
            "cancel_order",
            req.data.clone(),
            main.pubkey(),
            &main,
            SignPurpose::Trade,
            21_001,
            30_000,
        )
        .await
        .unwrap();
        assert_eq!(body, want);
        // Fast sign: one signature, original timestamp.
        let calls = AtomicI64::new(0);
        let now = || 5_000 + calls.fetch_add(1, Ordering::SeqCst);
        let (_, ts) =
            signed_body_fresh(&req, main.pubkey(), &main, SignPurpose::Trade, 30_000, now)
                .await
                .unwrap();
        assert_eq!(ts, 5_000);
    }

    #[tokio::test]
    async fn body_flattens_and_marks_agent() {
        let main = FakeSigner::main();
        let agent = FakeSigner::agent();
        let data = obj(json!({"symbol":"BTC","order_id":1}));
        let b = signed_body(
            "cancel_order",
            data.clone(),
            main.pubkey(),
            &agent,
            SignPurpose::Trade,
            TS,
            5000,
        )
        .await
        .unwrap();
        assert_eq!(b["account"], main.pubkey().to_string());
        assert_eq!(b["agent_wallet"], agent.pubkey().to_string());
        assert_eq!(b["symbol"], "BTC");
        assert_eq!(b["expiry_window"], 5000);
        assert!(b.get("type").is_none() && b.get("data").is_none());
        let b = signed_body(
            "cancel_order",
            data,
            main.pubkey(),
            &main,
            SignPurpose::Trade,
            TS,
            5000,
        )
        .await
        .unwrap();
        assert!(b["agent_wallet"].is_null());
        // bind: payload agent_wallet (the key being bound) overrides the signer marker.
        let bind = obj(json!({"agent_wallet": agent.pubkey().to_string()}));
        let b = signed_body(
            "bind_agent_wallet",
            bind,
            main.pubkey(),
            &main,
            SignPurpose::Approve,
            TS,
            5000,
        )
        .await
        .unwrap();
        assert_eq!(b["agent_wallet"], agent.pubkey().to_string());
    }
}
