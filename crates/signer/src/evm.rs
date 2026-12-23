//! secp256k1 keys for EVM-style venues. Stored like every other key (32 secret bytes), so the
//! same vault, Touch ID and lock rules apply.

use desk_model::{Error, Result};
use k256::ecdsa::SigningKey;
use sha3::{Digest, Keccak256};
use zeroize::Zeroizing;

use crate::Seed;

/// Hyperliquid API wallet key name.
pub const HYPERLIQUID_AGENT: &str = "hyperliquid_agent";
/// A key made in Desk that waits for its approval on Hyperliquid. Not a session key: it signs
/// nothing until `Keystore::promote` makes it the `HYPERLIQUID_AGENT`.
pub const HYPERLIQUID_PENDING: &str = "hyperliquid_pending";

fn key(secret: &[u8; 32]) -> Result<SigningKey> {
    SigningKey::from_slice(secret).map_err(|_| Error::Signer("not a valid private key".into()))
}

/// 64 hex characters, with or without 0x.
pub fn parse_evm_secret(text: &str) -> Result<Seed> {
    let bad = || Error::Signer("want a private key: 0x and 64 hex characters".into());
    let text = text.trim();
    let hex = text.strip_prefix("0x").unwrap_or(text).as_bytes();
    if hex.len() != 64 {
        return Err(bad());
    }
    let mut out = Zeroizing::new([0u8; 32]);
    for (byte, pair) in out.iter_mut().zip(hex.chunks(2)) {
        let digit = |c: u8| (c as char).to_digit(16).ok_or_else(bad);
        *byte = (digit(pair[0])? * 16 + digit(pair[1])?) as u8;
    }
    key(&out)?;
    Ok(Seed::new(*out))
}

/// New random key. (A random value outside the curve order has odds of about 2^-128: retried.)
pub(crate) fn random_evm_secret() -> Result<Seed> {
    loop {
        let secret = Seed::new(crate::vault_file::random::<32>()?);
        if key(secret.expose()).is_ok() {
            return Ok(secret);
        }
    }
}

/// Lowercase 0x address of the key.
pub fn evm_address(secret: &Seed) -> Result<String> {
    let point = key(secret.expose())?
        .verifying_key()
        .to_encoded_point(false);
    let hash = Keccak256::digest(&point.as_bytes()[1..]);
    let hex: String = hash[12..].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("0x{hex}"))
}

/// `r || s || v` with v = 27 or 28.
pub(crate) fn sign_digest(secret: &[u8; 32], digest: &[u8; 32]) -> Result<[u8; 65]> {
    let (sig, recovery) = key(secret)?
        .sign_prehash_recoverable(digest)
        .map_err(|e| Error::Signer(format!("sign: {e}")))?;
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&sig.to_bytes());
    out[64] = 27 + recovery.to_byte();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys_and_derives_the_address() {
        // Private key 1: its address is well known.
        let one = format!("0x{:064x}", 1);
        let seed = parse_evm_secret(&format!(" {one}\n")).unwrap();
        assert_eq!(
            evm_address(&seed).unwrap(),
            "0x7e5f4552091a69125d5dfcb7b8c2659029395bdf"
        );
        assert!(parse_evm_secret("0x1234").is_err());
        assert!(parse_evm_secret(&"zz".repeat(32)).is_err());
        assert!(parse_evm_secret(&"0".repeat(64)).is_err(), "zero key");
    }
}
