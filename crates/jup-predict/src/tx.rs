//! Minimal Solana wire-format handling for the co-signed txs Jupiter returns: decode, verify,
//! sign the user's slot only. Message bytes (incl. blockhash) are never modified, so Jupiter's
//! pre-filled co-signer signature stays valid.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use desk_model::{Error, Pubkey, Result, SignPurpose, Signature, Signer};

/// Jupiter co-signer: 2nd signer on every order tx, arrives pre-signed (PROBED).
pub const COSIGNER: &str = "AJooF3xRkSx1PUC5Y9dNZHy9LMHcx5xKhPxj4iW4jepf";
pub const PREDICTION_PROGRAM: &str = "3ZZuTbwC6aJbvteyVxXUS7gtFYdf7AuXeitx6VyvjvUp";

/// Who may sign besides the fee payer (= user) and which programs a tx may invoke.
pub struct VerifyPolicy {
    pub cosigners: &'static [&'static str],
    pub programs: &'static [&'static str],
}

/// Jupiter Prediction order/claim txs (research checklist step 7).
pub const PREDICT_POLICY: VerifyPolicy = VerifyPolicy {
    cosigners: &[COSIGNER],
    programs: &[
        PREDICTION_PROGRAM,
        "ComputeBudget111111111111111111111111111111",
        SYSTEM_PROGRAM,
        "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL",
        TOKEN_PROGRAM,
        TOKEN_2022_PROGRAM,
        "JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4",
    ],
};

pub(crate) const SYSTEM_PROGRAM: &str = "11111111111111111111111111111111";
pub(crate) const TOKEN_PROGRAM: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
pub(crate) const TOKEN_2022_PROGRAM: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

/// Top-level instructions that hand control of the wallet or a token account to someone else.
/// (CPI variants are caught by the post-simulation state check in `JupPredict::guard`.)
fn forbidden_ix(program: &str, data: &[u8]) -> Option<&'static str> {
    match program {
        SYSTEM_PROGRAM => match data
            .get(..4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        {
            Some(1) => Some("System Assign"),
            Some(10) => Some("System AssignWithSeed"),
            _ => None,
        },
        TOKEN_PROGRAM | TOKEN_2022_PROGRAM => match data.first() {
            Some(4) => Some("Token Approve"),
            Some(6) => Some("Token SetAuthority"),
            Some(13) => Some("Token ApproveChecked"),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tx {
    pub signatures: Vec<[u8; 64]>,
    /// Serialized message, exactly as received. This is what gets signed.
    pub message: Vec<u8>,
}

/// Instruction as (account keys, data).
pub type Ix = (Vec<[u8; 32]>, Vec<u8>);

#[derive(Debug)]
pub(crate) struct MessageInfo {
    pub num_signers: usize,
    /// Static account keys (lookup-table keys excluded).
    pub keys: Vec<[u8; 32]>,
    /// (program index, account indexes, data) per top-level instruction; indexes into
    /// static ++ loaded keys.
    pub ixs: Vec<(usize, Vec<u8>, Vec<u8>)>,
    pub lookups: Vec<Lookup>,
}

/// A v0 address lookup table reference. The runtime loads all `writable` entries of every
/// table, then all `readonly` ones, after the static keys.
#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub table: [u8; 32],
    pub writable: Vec<u8>,
    pub readonly: Vec<u8>,
}

fn bad(what: &str) -> Error {
    Error::Decode(format!("tx: {what}"))
}

fn shortvec(b: &[u8], pos: &mut usize) -> Result<usize> {
    let mut n = 0usize;
    for i in 0..3 {
        let byte = *b.get(*pos).ok_or_else(|| bad("eof in shortvec"))?;
        *pos += 1;
        n |= ((byte & 0x7f) as usize) << (7 * i);
        if byte & 0x80 == 0 {
            return Ok(n);
        }
    }
    Err(bad("shortvec too long"))
}

fn take<'a>(b: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8]> {
    let s = b.get(*pos..*pos + n).ok_or_else(|| bad("eof"))?;
    *pos += n;
    Ok(s)
}

impl Tx {
    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        let mut pos = 0;
        let n = shortvec(b, &mut pos)?;
        let signatures = (0..n)
            .map(|_| take(b, &mut pos, 64).map(|s| s.try_into().unwrap()))
            .collect::<Result<_>>()?;
        Ok(Self {
            signatures,
            message: b[pos..].to_vec(),
        })
    }

    pub fn from_b64(s: &str) -> Result<Self> {
        Self::from_bytes(&B64.decode(s).map_err(|e| bad(&e.to_string()))?)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + 64 * self.signatures.len() + self.message.len());
        let mut n = self.signatures.len();
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
        for s in &self.signatures {
            out.extend_from_slice(s);
        }
        out.extend_from_slice(&self.message);
        out
    }

    pub fn to_b64(&self) -> String {
        B64.encode(self.to_bytes())
    }

    /// The tx id = first signature (fee payer's).
    pub fn signature_b58(&self) -> String {
        bs58::encode(self.signatures.first().copied().unwrap_or([0; 64])).into_string()
    }

    pub(crate) fn info(&self) -> Result<MessageInfo> {
        let m = &self.message;
        let mut pos = 0;
        let v0 = m.first().is_some_and(|b| b & 0x80 != 0);
        if v0 {
            if m[0] != 0x80 {
                return Err(bad("unsupported message version"));
            }
            pos = 1;
        }
        let header = take(m, &mut pos, 3)?;
        let num_signers = header[0] as usize;
        let nkeys = shortvec(m, &mut pos)?;
        let keys: Vec<[u8; 32]> = (0..nkeys)
            .map(|_| take(m, &mut pos, 32).map(|k| k.try_into().unwrap()))
            .collect::<Result<_>>()?;
        take(m, &mut pos, 32)?; // recent blockhash
        let nix = shortvec(m, &mut pos)?;
        let mut ixs = vec![];
        for _ in 0..nix {
            let program = take(m, &mut pos, 1)?[0] as usize;
            let na = shortvec(m, &mut pos)?;
            let accounts = take(m, &mut pos, na)?.to_vec();
            let nd = shortvec(m, &mut pos)?;
            ixs.push((program, accounts, take(m, &mut pos, nd)?.to_vec()));
        }
        let mut lookups = vec![];
        for _ in 0..if v0 { shortvec(m, &mut pos)? } else { 0 } {
            let table = take(m, &mut pos, 32)?.try_into().unwrap();
            let nw = shortvec(m, &mut pos)?;
            let writable = take(m, &mut pos, nw)?.to_vec();
            let nr = shortvec(m, &mut pos)?;
            let readonly = take(m, &mut pos, nr)?.to_vec();
            lookups.push(Lookup {
                table,
                writable,
                readonly,
            });
        }
        Ok(MessageInfo {
            num_signers,
            keys,
            ixs,
            lookups,
        })
    }

    /// Lookup tables to resolve (RPC `getAddressLookupTable`) into `verify`'s `loaded` keys.
    pub fn lookups(&self) -> Result<Vec<Lookup>> {
        Ok(self.info()?.lookups)
    }

    /// Fee payer = `user`, other signers ⊆ `policy.cosigners`, programs ⊆ `policy.programs`.
    /// `loaded`: lookup-table keys in runtime order; empty = programs must be static keys.
    pub fn verify(&self, user: &Pubkey, policy: &VerifyPolicy, loaded: &[[u8; 32]]) -> Result<()> {
        let info = self.info()?;
        let reject = |m: String| {
            Err(Error::Rejected {
                code: "tx_verify_failed".into(),
                message: m,
            })
        };
        if info.num_signers == 0
            || info.num_signers != self.signatures.len()
            || info.keys.len() < info.num_signers
        {
            return reject(format!(
                "{} signers, {} signature slots",
                info.num_signers,
                self.signatures.len()
            ));
        }
        if info.keys[0] != user.0 {
            return reject(format!(
                "fee payer {} is not the user",
                Pubkey(info.keys[0])
            ));
        }
        for k in &info.keys[1..info.num_signers] {
            let k = Pubkey(*k).to_string();
            if !policy.cosigners.contains(&k.as_str()) {
                return reject(format!("unexpected signer {k}"));
            }
        }
        let wanted: usize = info
            .lookups
            .iter()
            .map(|l| l.writable.len() + l.readonly.len())
            .sum();
        if !loaded.is_empty() && loaded.len() != wanted {
            return reject(format!("{} loaded keys, tx loads {wanted}", loaded.len()));
        }
        for (idx, _, data) in &info.ixs {
            let Some(p) = info.keys.iter().chain(loaded).nth(*idx) else {
                return reject(format!("program index {idx} not resolved"));
            };
            let p = Pubkey(*p).to_string();
            if !policy.programs.contains(&p.as_str()) {
                return reject(format!("unexpected program {p}"));
            }
            if let Some(what) = forbidden_ix(&p, data) {
                return reject(format!("forbidden instruction {what}"));
            }
        }
        Ok(())
    }

    /// Top-level instructions of `program`. `loaded` as in `verify`.
    pub fn ixs_of(&self, program: &str, loaded: &[[u8; 32]]) -> Result<Vec<Ix>> {
        let info = self.info()?;
        let all: Vec<[u8; 32]> = info.keys.iter().chain(loaded).copied().collect();
        let key = |i: &u8| {
            all.get(*i as usize)
                .copied()
                .ok_or_else(|| bad("account not resolved"))
        };
        info.ixs
            .iter()
            .filter(|(p, ..)| {
                all.get(*p)
                    .is_some_and(|k| Pubkey(*k).to_string() == program)
            })
            .map(|(_, accounts, data)| {
                Ok((
                    accounts.iter().map(key).collect::<Result<_>>()?,
                    data.clone(),
                ))
            })
            .collect()
    }

    /// Sign the message into the user's slot (0). Nothing else is touched.
    pub async fn sign_user(
        &mut self,
        signer: &dyn Signer,
        purpose: SignPurpose,
    ) -> Result<Signature> {
        let info = self.info()?;
        let pk = signer.pubkey();
        let slot = info.keys[..info.num_signers.min(info.keys.len())]
            .iter()
            .position(|k| *k == pk.0)
            .ok_or_else(|| Error::Signer(format!("{pk} is not a signer of this tx")))?;
        let sig = signer.sign(&self.message, purpose).await?;
        *self
            .signatures
            .get_mut(slot)
            .ok_or_else(|| bad("missing signature slot"))? = sig.0;
        Ok(sig)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ed25519_dalek::{Signer as _, SigningKey, Verifier, VerifyingKey};

    pub struct FakeSigner(pub SigningKey);

    impl FakeSigner {
        pub fn new(seed: u8) -> Self {
            Self(SigningKey::from_bytes(&[seed; 32]))
        }
    }

    #[async_trait::async_trait]
    impl Signer for FakeSigner {
        fn pubkey(&self) -> Pubkey {
            Pubkey(self.0.verifying_key().to_bytes())
        }
        async fn sign(&self, message: &[u8], _: SignPurpose) -> Result<Signature> {
            Ok(Signature(self.0.sign(message).to_bytes()))
        }
    }

    fn pk(s: &str) -> [u8; 32] {
        Pubkey::from_base58(s).unwrap().0
    }

    /// v0 tx shaped like the PROBED Jupiter build: 2 signers (user empty, co-signer filled),
    /// ComputeBudget + JUP6 + prediction program ixs, one address lookup table.
    pub fn build_tx(user: [u8; 32], extra_program: Option<[u8; 32]>) -> Tx {
        build_tx_ixs(
            user,
            extra_program
                .map(|p| (p, vec![0xde, 0xad, 0xbe]))
                .into_iter()
                .collect(),
        )
    }

    /// Same, plus `extra` top-level instructions (program, data).
    pub fn build_tx_ixs(user: [u8; 32], extra: Vec<([u8; 32], Vec<u8>)>) -> Tx {
        let mut ixs = vec![
            (
                pk("ComputeBudget111111111111111111111111111111"),
                vec![0xde, 0xad, 0xbe],
            ),
            (
                pk("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4"),
                vec![0xde, 0xad, 0xbe],
            ),
            (pk(PREDICTION_PROGRAM), vec![0xde, 0xad, 0xbe]),
        ];
        ixs.extend(extra);
        let mut keys = vec![user, pk(COSIGNER)];
        for (p, _) in &ixs {
            if !keys.contains(p) {
                keys.push(*p);
            }
        }
        let mut m = vec![0x80, 2, 0, 3, keys.len() as u8];
        keys.iter().for_each(|k| m.extend_from_slice(k));
        m.extend_from_slice(&[7u8; 32]); // blockhash
        m.push(ixs.len() as u8);
        for (p, data) in &ixs {
            let idx = keys.iter().position(|k| k == p).unwrap() as u8;
            m.extend_from_slice(&[idx, 2, 0, 1, data.len() as u8]);
            m.extend_from_slice(data);
        }
        m.push(1); // one ALT
        m.extend_from_slice(&[9u8; 32]);
        m.extend_from_slice(&[1, 0, 1, 1]);
        Tx {
            signatures: vec![[0; 64], [0xcc; 64]],
            message: m,
        }
    }

    #[test]
    fn roundtrip_and_info() {
        let user = FakeSigner::new(1).pubkey();
        let tx = build_tx(user.0, None);
        let back = Tx::from_b64(&tx.to_b64()).unwrap();
        assert_eq!(back, tx);
        let info = tx.info().unwrap();
        assert_eq!(info.num_signers, 2);
        assert_eq!(info.ixs.len(), 3);
        assert_eq!(
            Pubkey(info.keys[info.ixs[2].0]).to_string(),
            PREDICTION_PROGRAM
        );
        assert_eq!(info.lookups[0].table, [9; 32]);
        assert_eq!(info.ixs[2].2, vec![0xde, 0xad, 0xbe]);
        let jup = tx
            .ixs_of("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4", &[])
            .unwrap();
        assert_eq!(
            jup,
            vec![(vec![user.0, pk(COSIGNER)], vec![0xde, 0xad, 0xbe])]
        );
        assert!(Tx::from_bytes(&[2, 0, 0]).is_err());
    }

    #[test]
    fn verify_rules() {
        let user = FakeSigner::new(1).pubkey();
        build_tx(user.0, None)
            .verify(&user, &PREDICT_POLICY, &[])
            .unwrap();
        // wrong fee payer
        let other = FakeSigner::new(2).pubkey();
        assert!(
            build_tx(other.0, None)
                .verify(&user, &PREDICT_POLICY, &[])
                .is_err()
        );
        // unknown program
        let evil = build_tx(user.0, Some([5; 32]));
        let e = evil.verify(&user, &PREDICT_POLICY, &[]).unwrap_err();
        assert!(e.to_string().contains("unexpected program"), "{e}");
        // co-signer swapped for an unknown signer
        let mut t = build_tx(user.0, None);
        t.message[5 + 32..5 + 64].copy_from_slice(&[4; 32]);
        assert!(
            t.verify(&user, &PREDICT_POLICY, &[])
                .unwrap_err()
                .to_string()
                .contains("unexpected signer")
        );
        // slot count mismatch
        let mut t = build_tx(user.0, None);
        t.signatures.pop();
        assert!(t.verify(&user, &PREDICT_POLICY, &[]).is_err());
    }

    #[test]
    fn verify_rejects_authority_ixs() {
        let user = FakeSigner::new(1).pubkey();
        let reject = |prog: &str, data: Vec<u8>| {
            let t = build_tx_ixs(user.0, vec![(pk(prog), data)]);
            t.verify(&user, &PREDICT_POLICY, &[])
                .unwrap_err()
                .to_string()
        };
        assert!(reject(SYSTEM_PROGRAM, vec![1, 0, 0, 0, 9]).contains("System Assign"));
        assert!(reject(SYSTEM_PROGRAM, vec![10, 0, 0, 0]).contains("AssignWithSeed"));
        for prog in [TOKEN_PROGRAM, TOKEN_2022_PROGRAM] {
            assert!(reject(prog, vec![4, 1, 0, 0, 0, 0, 0, 0, 0]).contains("Approve"));
            assert!(reject(prog, vec![13, 1]).contains("ApproveChecked"));
            assert!(reject(prog, vec![6, 2, 1]).contains("SetAuthority"));
        }
        // benign System Transfer (2), CreateAccount (0) and Token TransferChecked (12) still pass
        let ok = build_tx_ixs(
            user.0,
            vec![
                (pk(SYSTEM_PROGRAM), vec![2, 0, 0, 0, 1]),
                (pk(SYSTEM_PROGRAM), vec![0, 0, 0, 0]),
                (pk(TOKEN_PROGRAM), vec![12, 1]),
            ],
        );
        ok.verify(&user, &PREDICT_POLICY, &[]).unwrap();
    }

    #[test]
    fn verify_resolves_lookup_table_programs() {
        const SWAP: VerifyPolicy = VerifyPolicy {
            cosigners: &[],
            programs: &["JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4"],
        };
        let user = FakeSigner::new(1).pubkey();
        // one signer, one ix whose program (index 1) is the table's first loaded key
        let mut m = vec![0x80, 1, 0, 0, 1];
        m.extend_from_slice(&user.0);
        m.extend_from_slice(&[7; 32]);
        m.extend_from_slice(&[1, 1, 0, 0]);
        m.push(1);
        m.extend_from_slice(&[9; 32]);
        m.extend_from_slice(&[1, 0, 1, 3]);
        let tx = Tx {
            signatures: vec![[0; 64]],
            message: m,
        };
        let err = |loaded: &[[u8; 32]]| tx.verify(&user, &SWAP, loaded).unwrap_err().to_string();
        let jup = pk(SWAP.programs[0]);
        tx.verify(&user, &SWAP, &[jup, [3; 32]]).unwrap();
        assert!(err(&[]).contains("not resolved"));
        assert!(err(&[[5; 32], jup]).contains("unexpected program"));
        assert!(err(&[jup]).contains("loaded keys"));
        assert_eq!(tx.lookups().unwrap()[0].readonly, vec![3]);
        // a co-signed predict tx has a signer the swap policy doesn't pin
        let predict = build_tx(user.0, None);
        assert!(
            predict
                .verify(&user, &SWAP, &[])
                .unwrap_err()
                .to_string()
                .contains("unexpected signer")
        );
    }

    #[tokio::test]
    async fn signs_only_user_slot() {
        let signer = FakeSigner::new(1);
        let mut tx = build_tx(signer.pubkey().0, None);
        let before = tx.clone();
        let sig = tx.sign_user(&signer, SignPurpose::Trade).await.unwrap();
        assert_eq!(tx.message, before.message, "message/blockhash untouched");
        assert_eq!(
            tx.signatures[1], before.signatures[1],
            "co-signer slot untouched"
        );
        assert_ne!(tx.signatures[0], before.signatures[0]);
        assert_eq!(tx.signatures[0], sig.0);
        let vk = VerifyingKey::from_bytes(&signer.pubkey().0).unwrap();
        vk.verify(
            &tx.message,
            &ed25519_dalek::Signature::from_bytes(&tx.signatures[0]),
        )
        .unwrap();
        assert_eq!(tx.signature_b58(), sig.to_base58());
        // a stranger can't sign
        let mut tx2 = before.clone();
        assert!(
            tx2.sign_user(&FakeSigner::new(9), SignPurpose::Trade)
                .await
                .is_err()
        );
        assert_eq!(tx2, before);
    }
}
