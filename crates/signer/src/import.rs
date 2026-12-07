//! Parsing user-supplied secrets: base58 (64-byte Solana keypair or 32-byte seed) and BIP39
//! seed phrases derived like Phantom / Solflare (SLIP-0010 ed25519, m/44'/501'/0'/0').

use desk_model::{Error, Result};
use hmac::{Hmac, Mac};
use sha2::Sha512;
use zeroize::Zeroizing;

use crate::{Seed, pubkey_of};

/// Phantom / Solflare default account path, all hardened.
pub const SOLANA_PATH: [u32; 4] = [44, 501, 0, 0];

/// Auto-detects: 12+ words = seed phrase, otherwise base58.
pub fn parse_secret(input: &str) -> Result<Seed> {
    let s = input.trim();
    if s.split_whitespace().count() >= 12 {
        seed_from_mnemonic(s)
    } else {
        seed_from_base58(s)
    }
}

/// 64 bytes = `seed || pubkey` (Solana CLI / Phantom export, pubkey half verified), 32 = seed.
pub fn seed_from_base58(s: &str) -> Result<Seed> {
    let mut buf = Zeroizing::new([0u8; 64]);
    let n = bs58::decode(s)
        .onto(&mut buf[..])
        .map_err(|_| Error::Decode("secret: not valid base58 or too long".into()))?;
    let seed = Seed::new(buf[..32].try_into().expect("32"));
    match n {
        32 => Ok(seed),
        64 if pubkey_of(&seed).0 == buf[32..64] => Ok(seed),
        64 => Err(Error::Decode(
            "secret: public half does not match private half".into(),
        )),
        n => Err(Error::Decode(format!("secret: {n} bytes, want 64 or 32"))),
    }
}

/// English BIP39 phrase, empty passphrase, path m/44'/501'/0'/0'.
pub fn seed_from_mnemonic(phrase: &str) -> Result<Seed> {
    // Never echo the phrase or bip39's error (it may name a word).
    let m = bip39::Mnemonic::parse_normalized(phrase)
        .map_err(|_| Error::Decode("seed phrase: invalid words or checksum".into()))?;
    let bip39_seed = Zeroizing::new(m.to_seed_normalized(""));
    Ok(slip10_ed25519(&bip39_seed[..], &SOLANA_PATH))
}

/// SLIP-0010 ed25519 derivation. Every index is hardened (ed25519 has no public derivation).
pub fn slip10_ed25519(seed: &[u8], path: &[u32]) -> Seed {
    let mut i = hmac512(b"ed25519 seed", &[seed]);
    for idx in path {
        let hardened = (idx | 0x8000_0000).to_be_bytes();
        i = hmac512(&i[32..], &[&[0u8], &i[..32], &hardened]);
    }
    Seed::new(i[..32].try_into().expect("32"))
}

fn hmac512(key: &[u8], parts: &[&[u8]]) -> Zeroizing<[u8; 64]> {
    let mut mac = Hmac::<Sha512>::new_from_slice(key).expect("hmac takes any key length");
    for p in parts {
        mac.update(p);
    }
    Zeroizing::new(mac.finalize().into_bytes().into())
}

/// Phantom-style export: base58 of `seed || pubkey`.
pub(crate) fn to_base58_keypair(seed: &Seed) -> Zeroizing<String> {
    let mut kp = Zeroizing::new([0u8; 64]);
    kp[..32].copy_from_slice(seed.expose());
    kp[32..].copy_from_slice(&pubkey_of(seed).0);
    Zeroizing::new(bs58::encode(&kp[..]).into_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// SLIP-0010 "Test vector 1 for ed25519" (satoshilabs/slips slip-0010.md).
    #[test]
    fn slip10_vector_1() {
        let seed: Vec<u8> = (0u8..16).collect();
        let cases: [(&[u32], &str, &str); 6] = [
            (
                &[],
                "2b4be7f19ee27bbf30c667b642d5f4aa69fd169872f8fc3059c08ebae2eb19e7",
                "a4b2856bfec510abab89753fac1ac0e1112364e7d250545963f135f2a33188ed",
            ),
            (
                &[0],
                "68e0fe46dfb67e368c75379acec591dad19df3cde26e63b93a8e704f1dade7a3",
                "8c8a13df77a28f3445213a0f432fde644acaa215fc72dcdf300d5efaa85d350c",
            ),
            (
                &[0, 1],
                "b1d0bad404bf35da785a64ca1ac54b2617211d2777696fbffaf208f746ae84f2",
                "1932a5270f335bed617d5b935c80aedb1a35bd9fc1e31acafd5372c30f5c1187",
            ),
            (
                &[0, 1, 2],
                "92a5b23c0b8a99e37d07df3fb9966917f5d06e02ddbd909c7e184371463e9fc9",
                "ae98736566d30ed0e9d2f4486a64bc95740d89c7db33f52121f8ea8f76ff0fc1",
            ),
            (
                &[0, 1, 2, 2],
                "30d1dc7e5fc04c31219ab25a27ae00b50f6fd66622f6e9c913253d6511d1e662",
                "8abae2d66361c879b900d204ad2cc4984fa2aa344dd7ddc46007329ac76c429c",
            ),
            (
                &[0, 1, 2, 2, 1_000_000_000],
                "8f94d394a8e8fd6b1bc2f3f49f5c47e385281d5c17e65324b0f62483e37e8793",
                "3c24da049451555d51a7014a37337aa4e12d41e485abccfa46b47dfb2af54b7a",
            ),
        ];
        for (path, private, public) in cases {
            let k = slip10_ed25519(&seed, path);
            assert_eq!(hex(k.expose()), private, "path {path:?}");
            assert_eq!(hex(&pubkey_of(&k).0), public, "path {path:?}");
        }
    }

    /// Trezor firmware fixture common/tests/fixtures/solana/get_address.json.
    #[test]
    fn mnemonic_solana_path_trezor_vector() {
        let k = parse_secret("all all all all all all all all all all all all").unwrap();
        assert_eq!(
            pubkey_of(&k).to_string(),
            "14CCvQzQzHCVgZM3j9soPnXuJXh1RmCfwLVUcdfbZVBS"
        );
    }

    #[test]
    fn mnemonic_rejects_bad_checksum_without_echo() {
        let e = parse_secret("all all all all all all all all all all all abandon").unwrap_err();
        assert!(!e.to_string().contains("abandon"));
    }

    /// RFC 8032 section 7.1 TEST 1 keypair.
    const RFC_SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    const RFC_PUB: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn base58_formats() {
        let seed = unhex(RFC_SEED);
        let mut kp = seed.clone();
        kp.extend(unhex(RFC_PUB));

        let k64 = parse_secret(&bs58::encode(&kp).into_string()).unwrap();
        assert_eq!(hex(&pubkey_of(&k64).0), RFC_PUB);
        let k32 = parse_secret(&format!("  {}\n", bs58::encode(&seed).into_string())).unwrap();
        assert_eq!(k32.expose(), k64.expose());

        // Export round-trips to the same 64-byte form.
        assert_eq!(*to_base58_keypair(&k32), bs58::encode(&kp).into_string());

        // Wrong public half.
        kp[63] ^= 1;
        assert!(parse_secret(&bs58::encode(&kp).into_string()).is_err());
        // Wrong lengths / garbage.
        assert!(parse_secret(&bs58::encode([1u8; 31]).into_string()).is_err());
        assert!(parse_secret(&bs58::encode([1u8; 65]).into_string()).is_err());
        assert!(parse_secret("0OIl").is_err());
    }
}
