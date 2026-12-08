# Release

Push a `v*` tag (e.g. `git tag v0.1.0 && git push origin v0.1.0`). `.github/workflows/release.yml`
builds a signed + notarized DMG on macOS and attaches it to a draft GitHub release.

## Repo secrets

| Secret | What |
|---|---|
| `APPLE_CERTIFICATE` | Developer ID Application cert + key, `.p12` exported then `base64 -i cert.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | password of that `.p12` |
| `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Kimia Labs (TEAMID)` |
| `APPLE_ID` | Apple ID email used for notarization |
| `APPLE_PASSWORD` | app-specific password for that Apple ID |
| `APPLE_TEAM_ID` | 10-char team ID |
| `HELIUS_RPC_URL` | Helius RPC URL (has the key); baked in via `option_env!`, never commit it |

## Checklist

- [ ] Bump `version` in `client/src-tauri/tauri.conf.json`, `client/package.json`
- [ ] CI green on the release commit
- [ ] Tag + push, wait for the `release` run
- [ ] On a fresh Mac: DMG installs, launches without a Gatekeeper warning
- [ ] Log shows `desk-signer: protection = Secure Enclave key wrap` (needs the entitlements +
      provisioning profile from `crates/signer/README.md`; not wired yet)
- [ ] Publish the draft release

Builds Apple Silicon only (`macos-latest` runner).
