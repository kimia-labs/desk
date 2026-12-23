//! Signed actions. The venue re-encodes an action as msgpack in a fixed field order and checks
//! the signature against that, so field order here is part of the protocol.

use desk_model::{Result, SignPurpose, Signer};
use serde_json::{Value, json};
use sha3::{Digest, Keccak256};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Str(String),
    Int(u64),
    /// Below zero only.
    Neg(i64),
    Bool(bool),
    List(Vec<Val>),
    /// Field order is signed.
    Map(Vec<(&'static str, Val)>),
}

impl From<&str> for Val {
    fn from(s: &str) -> Self {
        Self::Str(s.into())
    }
}
impl From<String> for Val {
    fn from(s: String) -> Self {
        Self::Str(s)
    }
}
impl From<bool> for Val {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}
impl From<u64> for Val {
    fn from(n: u64) -> Self {
        Self::Int(n)
    }
}

impl From<i64> for Val {
    fn from(n: i64) -> Self {
        u64::try_from(n).map_or(Self::Neg(n), Self::Int)
    }
}

impl Val {
    pub fn json(&self) -> Value {
        match self {
            Self::Str(s) => json!(s),
            Self::Int(n) => json!(n),
            Self::Neg(n) => json!(n),
            Self::Bool(b) => json!(b),
            Self::List(l) => l.iter().map(Self::json).collect(),
            Self::Map(m) => {
                Value::Object(m.iter().map(|(k, v)| ((*k).to_owned(), v.json())).collect())
            }
        }
    }

    fn pack(&self, out: &mut Vec<u8>) {
        match self {
            Self::Str(s) => pack_str(s, out),
            Self::Int(n) => pack_int(*n, out),
            Self::Neg(n) => pack_neg(*n, out),
            Self::Bool(b) => out.push(if *b { 0xc3 } else { 0xc2 }),
            Self::List(l) => {
                pack_len(l.len(), 0x90, 0xdc, out);
                l.iter().for_each(|v| v.pack(out));
            }
            Self::Map(m) => {
                pack_len(m.len(), 0x80, 0xde, out);
                for (k, v) in m {
                    pack_str(k, out);
                    v.pack(out);
                }
            }
        }
    }
}

fn pack_len(len: usize, short: u8, long: u8, out: &mut Vec<u8>) {
    if len < 16 {
        out.push(short | len as u8);
    } else {
        out.push(long);
        out.extend((len as u16).to_be_bytes());
    }
}

/// Every string here is a keyword, a number, an address or a cloid: under 256 bytes.
fn pack_str(s: &str, out: &mut Vec<u8>) {
    if s.len() < 32 {
        out.push(0xa0 | s.len() as u8);
    } else {
        out.extend([0xd9, s.len() as u8]);
    }
    out.extend(s.as_bytes());
}

fn pack_int(n: u64, out: &mut Vec<u8>) {
    if n < 0x80 {
        out.push(n as u8);
    } else if let Ok(n) = u8::try_from(n) {
        out.extend([0xcc, n]);
    } else if let Ok(n) = u16::try_from(n) {
        out.push(0xcd);
        out.extend(n.to_be_bytes());
    } else if let Ok(n) = u32::try_from(n) {
        out.push(0xce);
        out.extend(n.to_be_bytes());
    } else {
        out.push(0xcf);
        out.extend(n.to_be_bytes());
    }
}

fn pack_neg(n: i64, out: &mut Vec<u8>) {
    if n >= -32 {
        out.push(n as i8 as u8);
    } else if let Ok(n) = i8::try_from(n) {
        out.extend([0xd0, n as u8]);
    } else if let Ok(n) = i16::try_from(n) {
        out.push(0xd1);
        out.extend(n.to_be_bytes());
    } else if let Ok(n) = i32::try_from(n) {
        out.push(0xd2);
        out.extend(n.to_be_bytes());
    } else {
        out.push(0xd3);
        out.extend(n.to_be_bytes());
    }
}

fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Keccak256::new();
    parts.iter().for_each(|p| h.update(p));
    h.finalize().into()
}

fn action_hash(action: &Val, nonce: u64, expires_after: Option<u64>) -> [u8; 32] {
    let mut data = vec![];
    action.pack(&mut data);
    data.extend(nonce.to_be_bytes());
    data.push(0); // no vault
    if let Some(at) = expires_after {
        data.push(0);
        data.extend(at.to_be_bytes());
    }
    keccak(&[&data])
}

fn word(n: u64) -> [u8; 32] {
    let mut w = [0; 32];
    w[24..].copy_from_slice(&n.to_be_bytes());
    w
}

/// EIP-712 digest of the "phantom agent" that stands for the action.
fn digest(hash: &[u8; 32], mainnet: bool) -> [u8; 32] {
    let domain = keccak(&[
        &keccak(&[
            b"EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)",
        ]),
        &keccak(&[b"Exchange"]),
        &keccak(&[b"1"]),
        &word(1337),
        &[0; 32],
    ]);
    let source: &[u8] = if mainnet { b"a" } else { b"b" };
    let agent = keccak(&[
        &keccak(&[b"Agent(string source,bytes32 connectionId)"]),
        &keccak(&[source]),
        hash,
    ]);
    keccak(&[b"\x19\x01", &domain, &agent])
}

/// The full `/exchange` body.
pub(crate) async fn signed(
    action: &Val,
    nonce: u64,
    expires_after: Option<u64>,
    mainnet: bool,
    signer: &dyn Signer,
) -> Result<Value> {
    let digest = digest(&action_hash(action, nonce, expires_after), mainnet);
    let sig = signer.sign_evm(digest, SignPurpose::Trade).await?;
    let hex = |b: &[u8]| -> String {
        let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
        // the SDK drops leading zeros
        format!("0x{}", hex.trim_start_matches('0'))
    };
    let mut body = json!({
        "action": action.json(),
        "nonce": nonce,
        "signature": { "r": hex(&sig[..32]), "s": hex(&sig[32..64]), "v": sig[64] },
        "vaultAddress": null,
    });
    if let Some(at) = expires_after {
        body["expiresAfter"] = json!(at);
    }
    Ok(body)
}

/// Vectors from the official Python SDK's tests/signing_test.py.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use async_trait::async_trait;
    use desk_model::{Error, Pubkey, Signature};
    use desk_signer::{HYPERLIQUID_AGENT, Keystore, SystemClock, parse_evm_secret};

    /// The SDK's public test key, through the real key store.
    pub(crate) struct TestKey(Box<dyn Signer>);

    #[derive(Default)]
    struct MemVault(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);
    impl desk_signer::Vault for MemVault {
        fn get(&self, a: &str) -> Result<Option<desk_signer::Secret<Vec<u8>>>> {
            Ok((self.0.lock().unwrap().get(a).cloned()).map(desk_signer::Secret::new))
        }
        fn set(&self, a: &str, d: &[u8]) -> Result<()> {
            self.0.lock().unwrap().insert(a.into(), d.into());
            Ok(())
        }
        fn delete(&self, a: &str) -> Result<()> {
            self.0.lock().unwrap().remove(a);
            Ok(())
        }
        fn seal(&self, p: &[u8]) -> Result<desk_signer::Secret<Vec<u8>>> {
            Ok(desk_signer::Secret::new(p.to_vec()))
        }
        fn open(&self, b: &[u8], _: &str) -> Result<desk_signer::Secret<Vec<u8>>> {
            Ok(desk_signer::Secret::new(b.to_vec()))
        }
    }

    impl TestKey {
        pub fn new() -> Self {
            Self::from_hex("0123456789012345678901234567890123456789012345678901234567890123")
        }
        pub fn from_hex(hex: &str) -> Self {
            let ks = Keystore::new(Box::new(MemVault::default()), Box::new(SystemClock));
            ks.import_evm(&parse_evm_secret(hex).unwrap()).unwrap();
            Self(Box::new(ks.signer(HYPERLIQUID_AGENT).unwrap()))
        }
    }

    #[async_trait]
    impl Signer for TestKey {
        fn pubkey(&self) -> Pubkey {
            self.0.pubkey()
        }
        async fn sign(&self, _: &[u8], _: SignPurpose) -> Result<Signature> {
            Err(Error::Signer("ed25519 not expected".into()))
        }
        async fn sign_evm(&self, d: [u8; 32], p: SignPurpose) -> Result<[u8; 65]> {
            self.0.sign_evm(d, p).await
        }
    }

    fn order(asset: u64, px: &str, sz: &str, tif: &str, cloid: Option<&str>) -> Val {
        let mut o = vec![
            ("a", asset.into()),
            ("b", true.into()),
            ("p", px.into()),
            ("s", sz.into()),
            ("r", false.into()),
            (
                "t",
                Val::Map(vec![("limit", Val::Map(vec![("tif", tif.into())]))]),
            ),
        ];
        o.extend(cloid.map(|c| ("c", c.into())));
        Val::Map(vec![
            ("type", "order".into()),
            ("orders", Val::List(vec![Val::Map(o)])),
            ("grouping", "na".into()),
        ])
    }

    #[test]
    fn hash_matches_production() {
        let h = action_hash(
            &order(4, "1670.1", "0.0147", "Ioc", None),
            1677777606040,
            None,
        );
        let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "0fcbeda5ae3c4950a548021552a4fea2226858c4453571bf3f24ba017eac2908"
        );
    }

    #[tokio::test]
    async fn signatures_match_the_sdk() {
        let key = TestKey::new();
        let plain = order(1, "100", "100", "Gtc", None);
        let named = order(
            1,
            "100",
            "100",
            "Gtc",
            Some("0x00000000000000000000000000000001"),
        );
        for (action, mainnet, r, s, v) in [
            (
                &plain,
                true,
                "0xd65369825a9df5d80099e513cce430311d7d26ddf477f5b3a33d2806b100d78e",
                "0x2b54116ff64054968aa237c20ca9ff68000f977c93289157748a3162b6ea940e",
                28,
            ),
            (
                &plain,
                false,
                "0x82b2ba28e76b3d761093aaded1b1cdad4960b3af30212b343fb2e6cdfa4e3d54",
                "0x6b53878fc99d26047f4d7e8c90eb98955a109f44209163f52d8dc4278cbbd9f5",
                27,
            ),
            (
                &named,
                true,
                "0x41ae18e8239a56cacbc5dad94d45d0b747e5da11ad564077fcac71277a946e3",
                "0x3c61f667e747404fe7eea8f90ab0e76cc12ce60270438b2058324681a00116da",
                27,
            ),
            (
                &named,
                false,
                "0xeba0664bed2676fc4e5a743bf89e5c7501aa6d870bdb9446e122c9466c5cd16d",
                "0x7f3e74825c9114bc59086f1eebea2928c190fdfbfde144827cb02b85bbe90988",
                28,
            ),
        ] {
            let body = signed(action, 0, None, mainnet, &key).await.unwrap();
            assert_eq!(body["signature"], json!({"r": r, "s": s, "v": v}));
        }
    }

    #[test]
    fn long_lists_and_big_numbers_pack() {
        let mut out = vec![];
        Val::List(vec![Val::Int(300); 16]).pack(&mut out);
        assert_eq!(out[..6], [0xdc, 0, 16, 0xcd, 1, 44]);
        out.clear();
        Val::Int(70_000).pack(&mut out);
        assert_eq!(out, [0xce, 0, 1, 17, 112]);
    }

    /// The msgpack spec's encodings of numbers below zero.
    #[test]
    fn numbers_below_zero_pack() {
        for (n, want) in [
            (-1_i64, &[0xff][..]),
            (-32, &[0xe0]),
            (-33, &[0xd0, 0xdf]),
            (-129, &[0xd1, 0xff, 0x7f]),
            (-5_000_000, &[0xd2, 0xff, 0xb3, 0xb4, 0xc0]),
            (
                -3_000_000_000,
                &[0xd3, 0xff, 0xff, 0xff, 0xff, 0x4d, 0x2f, 0xa2, 0x00],
            ),
            (5, &[5]),
        ] {
            let mut out = vec![];
            Val::from(n).pack(&mut out);
            assert_eq!(out, want, "{n}");
        }
    }
}
