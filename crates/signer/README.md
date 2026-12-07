# desk-signer

ed25519 Solana keys for Desk: stored in the macOS Keychain (service `Desk`), unlocked with
Touch ID / password, exposed to venue crates only as `desk_model::Signer`.

## API (app side)

```rust
let ks = desk_signer::Keystore::keychain();          // logs which protection it got
ks.set_mode(TouchIdMode::Window { minutes: 15 })?;   // or EveryTrade (default)
ks.create(MAIN)? / ks.import(MAIN, "<base58 or 12/24 words>")? / ks.import_watch_only(MAIN, "<pubkey>")?
let signer = ks.signer(MAIN)?;                       // impl desk_model::Signer
ks.create(PACIFICA_AGENT)?;                          // agent key, same protection
ks.export(MAIN)?;                                    // base58 64-byte, ALWAYS prompts
ks.delete(MAIN)?;
ks.set_api_secret("jupiter", key)? / ks.api_secret("jupiter")?
ks.lock();   // HOOK: call on sleep, screen lock, app quit (window expiry is automatic)
```

- Import formats: base58 64-byte `seed || pubkey` (Phantom / solana-keygen export; pubkey half
  verified), base58 32-byte seed, English BIP39 phrase (no passphrase) derived at
  `m/44'/501'/0'/0'` (SLIP-0010 ed25519, Phantom / Solflare default).
- Existing names are never overwritten: `delete` first.
- Keychain accounts: `pub:<name>` (base58 pubkey; alone = watch-only), `key:<name>` (sealed
  `seed || pubkey`, first byte = format tag), `api:<name>` (plain API secret).
- Binding: after unseal, the embedded pubkey must match the seed AND `pub:<name>`; a `KeySigner`
  is pinned to the pubkey it was made with and refuses to sign with any other key. A process that
  swaps both items can still make *new* signers use its key (UNFIXED: would need the pubkey
  inside an authenticated, non-replaceable item).

## Touch ID policy

| Purpose | `every_trade` | `window` (N min) |
|---|---|---|
| Trade, Login | prompt every time | one prompt, key cached N min |
| Approve, Deposit, Withdraw, export | prompt | prompt (never cached, never opens a window) |

Cached keys are `ed25519_dalek::SigningKey` (zeroized on drop). Each has a monotonic (`Instant`)
and a wall-clock (`SystemTime`) deadline; it expires when either passes. `Instant` stops while
the Mac sleeps, so the wall deadline is what ends a window across sleep. Expired keys are wiped
by a timer thread (which also stalls in sleep) and on every sign; the app must still call
`lock()` on sleep / screen lock so keys are not in RAM during sleep. Keys are also dropped on
`set_mode()` and `delete()`. These bump an epoch read together with the mode, so a prompt that
finishes after any of them does not re-cache. Prompts are serialized, so concurrent trades share
one Touch ID; an unanswered prompt times out after 120 s.

Policy is tested against a fake `Vault` (counts prompts) and a fake `Clock` (`src/tests.rs`).

## Protection backends (auto-selected, logged at startup)

`KeychainVault::new()` looks for / creates the Secure Enclave key; on failure it logs a `warn`
line `desk-signer: Secure Enclave unavailable (...)` and uses the fallback. Log on success:
`desk-signer: protection = Secure Enclave key wrap`.

### A. Secure Enclave key wrap (release builds)

- One P-256 key in the Secure Enclave (`kSecAttrTokenIDSecureEnclave`, label `Desk wrap key`,
  data-protection keychain, `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`), access control
  `privateKeyUsage | userPresence`.
- Seal: `SecKeyCreateEncryptedData(pub, eciesEncryptionCofactorVariableIVX963SHA256AESGCM, seed)`
  (public key op, no prompt). Stored as generic password `key:<name>`, tag `0x01`.
- Open: `LAContext.evaluateAccessControl(acl, .useKeyDecrypt, reason)` shows our reason ("sign a
  WITHDRAWAL with your main key"), then the key is looked up with `kSecUseAuthenticationContext`
  = that context and `SecKeyCreateDecryptedData` runs without a second sheet (UNVERIFIED: needs
  a signed build; if a second sheet appears, the context reuse is not taking effect).
- Dev-fallback blobs (`0x02`) found by an SE build are re-sealed as `0x01` on first open
  (log `desk-signer: key re-sealed`); until then that key is only fallback-protected.
- `userPresence` chosen over `biometryCurrentSet`: allows password / Apple Watch fallback and
  enrolling a new finger does not make the key (and thus the wallet) unrecoverable. Seed phrase
  backup is still required: the SE key never leaves this Mac.

Requirements (from Apple docs/forums knowledge; exact set UNVERIFIED until a signed build is tried):
- SE keys live only in the **data-protection keychain**, which on macOS requires the binary to
  carry an application identifier: sign with a Team ID and entitlements
  `keychain-access-groups = [<TEAMID>.<bundle id>]` (plus `com.apple.application-identifier`,
  `com.apple.developer.team-identifier`). These are restricted entitlements → embed a
  provisioning profile (`Contents/embedded.provisionprofile`; Tauri: `bundle.macOS.files` +
  `bundle.macOS.entitlements` + `signingIdentity`). Developer ID + profile for distribution.
- Unsigned / ad-hoc builds (`tauri dev`, `cargo test`) get `errSecMissingEntitlement` (-34018)
  → fallback B. VERIFIED 2026-12-07 on this Mac (`probe_protection`): SE key generation fails with
  "OSStatus -34018 failed to add key to keychain"; nothing is left behind.
- LocalAuthentication needs no entitlement.

### B. Dev fallback: login keychain + LocalAuthentication

- Seed stored as generic password `key:<name>` in the login (file-based) keychain, tag `0x02`.
- Before use: `LAContext.evaluatePolicy(.deviceOwnerAuthentication, reason)` (Touch ID, Watch or
  password), blocking until the reply.
- Weaker: the gate is in our code; any process the item's keychain ACL trusts can read the seed.
  Use for development only.
- Legacy keychain ACLs are bound to the creating binary's code signature; an unsigned rebuild may
  show "Desk wants to use your confidential information" (Always Allow).
- A `0x01` (SE-sealed) blob cannot be opened by a fallback build: error says so. `0x02` blobs
  open under either backend (and get upgraded under SE).

## Secrets in memory

`Secret<T>` (zeroized on drop, `Debug` = `Secret(<redacted>)`) for seeds, exports, API secrets,
read blobs. Keychain reads/writes and SE encrypt/decrypt use raw Security calls: inputs are
NoCopy CFData, outputs are copied once into a `Secret` and the CF buffer is wiped before release.
Copies inside securityd / the Security framework are out of our reach. `bip39` built with
`zeroize`. Errors never echo secret input (bad seed phrase errors do not name words). Nothing is
logged except names, pubkeys and the backend choice.

## Tests

`cargo test -p desk-signer`: SLIP-0010 ed25519 vector 1 (all 6 chains, private + public),
Trezor Solana fixture (`all ×12` → `14CCvQzQzHCVgZM3j9soPnXuJXh1RmCfwLVUcdfbZVBS`), RFC 8032
keypair in both base58 formats, policy/window/lock/cancel, watch-only, export, API secrets.

Manual (real Keychain / Touch ID): `cargo test -p desk-signer -- --ignored --nocapture`
- `keychain_roundtrip`: no prompt; writes and removes `api:desk_signer_test`.
- `probe_protection`: prints backend (may create the SE key on signed builds).
- `create_sign_delete_real`: one Touch ID prompt; creates and deletes `desk_signer_test`.
