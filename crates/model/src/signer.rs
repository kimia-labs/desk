use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;

use crate::Result;

/// ed25519 public key (Solana address). Serialized as base58.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pubkey(pub [u8; 32]);

impl Pubkey {
    pub fn from_base58(s: &str) -> Result<Self> {
        let mut out = [0u8; 32];
        let n = bs58::decode(s)
            .onto(&mut out)
            .map_err(|e| crate::Error::Decode(format!("pubkey: {e}")))?;
        if n != 32 {
            return Err(crate::Error::Decode(format!("pubkey: {n} bytes, want 32")));
        }
        Ok(Self(out))
    }
}

impl fmt::Display for Pubkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&bs58::encode(self.0).into_string())
    }
}

impl fmt::Debug for Pubkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Pubkey({self})")
    }
}

impl Serialize for Pubkey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Pubkey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Pubkey::from_base58(&s).map_err(serde::de::Error::custom)
    }
}

/// ed25519 signature, 64 bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature(pub [u8; 64]);

impl Signature {
    pub fn to_base58(&self) -> String {
        bs58::encode(self.0).into_string()
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signature({})", self.to_base58())
    }
}

/// Why we sign. Drives the Touch ID policy: `Trade` may use the unlock window,
/// everything else always prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignPurpose {
    /// Place / cancel / modify orders.
    Trade,
    /// Venue login (Phoenix JWT nonce). Silent within unlock window like Trade.
    Login,
    /// One-time venue setup: Phoenix register, Pacifica agent bind, builder code approve.
    Approve,
    Deposit,
    Withdraw,
    /// Funds to another address. Never covered by a session or by an approval for anything
    /// else: only by one given for that very send.
    Send,
}

/// Holds a key, never exposes it. Venue crates receive `&dyn Signer`.
/// Implemented by `desk-signer` (Keychain + Touch ID) and by test fakes.
#[async_trait]
pub trait Signer: Send + Sync {
    fn pubkey(&self) -> Pubkey;
    /// Sign raw bytes: a JSON payload (Pacifica) or a serialized Solana tx message (Phoenix,
    /// Jupiter). May block on Touch ID; returns `Error::Signer` if the user cancels.
    async fn sign(&self, message: &[u8], purpose: SignPurpose) -> Result<Signature>;
    /// Several messages under one authorization (one Touch ID for one user action).
    async fn sign_many(
        &self,
        messages: &[Vec<u8>],
        purpose: SignPurpose,
    ) -> Result<Vec<Signature>> {
        let mut out = Vec::with_capacity(messages.len());
        for m in messages {
            out.push(self.sign(m, purpose).await?);
        }
        Ok(out)
    }
    /// True when signing now would stop for Touch ID or a password to unlock the session.
    fn is_locked(&self) -> bool {
        false
    }
    /// secp256k1 signature (`r || s || v`, v = 27 or 28) of a 32-byte digest, for EVM-style
    /// venues (Hyperliquid). Only a key stored for such a venue can do it.
    async fn sign_evm(&self, _digest: [u8; 32], _purpose: SignPurpose) -> Result<[u8; 65]> {
        Err(crate::Error::Signer(
            "this key can't sign for Hyperliquid".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pubkey_roundtrip() {
        let s = "11111111111111111111111111111111";
        let pk = Pubkey::from_base58(s).unwrap();
        assert_eq!(pk.0, [0u8; 32]);
        assert_eq!(pk.to_string(), s);
        let json = serde_json::to_string(&pk).unwrap();
        assert_eq!(json, format!("\"{s}\""));
        assert!(Pubkey::from_base58("abc").is_err());
    }
}
