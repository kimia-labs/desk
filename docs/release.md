# Release

Push a `v*` tag (e.g. `git tag v0.1.0 && git push origin v0.1.0`). `.github/workflows/release.yml`
builds a signed + notarized DMG on macOS and attaches it to a draft GitHub release.

## Server address

Set the repository **variable** `DESK_SERVER_URL` (Settings › Secrets and variables › Actions ›
Variables) to the hosted desk-server, like `https://desk.example.com`: https, no path, no slash at
the end. The release stops with a message while it is missing or wrong.

It is built in as `VITE_DESK_SERVER_URL` and does two things: it is the app's default server, and
the only server the app's content policy lets the page reach. A user can type another address in
Settings › Advanced; the app allows that one instead (never both) the next time it starts. Typed
addresses must be `https://`, or `http://localhost` for a server on the same Mac. Changing the
variable needs a new release.

The server must allow the app's origin: `CORS_ORIGINS` unset, or with `tauri://localhost` in it.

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

## Auto-update

Off until you do the steps below; until then Settings › General says updates are not set up. The
app checks at launch and from Settings, installs only when the user clicks, and refuses any file
that isn't signed with your key for the announced version.

You do these yourself, once. Nobody else, and no tool, should make or hold the private key.

1. Make the key on your own Mac, outside the repo, and choose a strong password when asked:
   `cd client && bun run tauri signer generate -w ~/.tauri/desk-updater.key`
2. Back up `~/.tauri/desk-updater.key` and its password somewhere safe and offline. If you lose
   them, installed apps can never update again: every user has to install a new DMG by hand. If
   they leak, someone who can also change your update address can push an app to your users.
3. Decide where installed apps download from (next section).
4. In GitHub, Settings › Secrets and variables › Actions, add the **secrets**:

   | Secret | What |
   |---|---|
   | `TAURI_SIGNING_PRIVATE_KEY` | content of `~/.tauri/desk-updater.key` |
   | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | its password |

   and the **variables** (not secret, they end up in the app):

   | Variable | What |
   |---|---|
   | `UPDATER_PUBKEY` | content of `~/.tauri/desk-updater.key.pub`; setting it turns the updater on |
   | `UPDATER_ENDPOINT` | full `https://` address of `latest.json` |
   | `UPDATER_DOWNLOADS` | only for files hosted outside this repo's releases, see below |

5. Release as usual. The run adds `Desk.app.tar.gz` and `latest.json` to the draft release.

### Decide: where the files live

Installed apps download with no login. Files of a **private** GitHub repo's releases can't be
downloaded that way, and a GitHub token must never be put in the app. So choose one:

- **This repo is public:** `UPDATER_ENDPOINT` =
  `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`. Leave
  `UPDATER_DOWNLOADS` unset. Publishing the draft release is what offers the update.
- **This repo is private:** use a public place that holds only the built files, such as a second
  public repo's releases or a storage bucket. Set `UPDATER_DOWNLOADS` to its base address and
  `UPDATER_ENDPOINT` to the address of `latest.json` there. The workflow does not upload there: copy
  `Desk.app.tar.gz` to `<UPDATER_DOWNLOADS>/<tag>/Desk.app.tar.gz` first, then replace
  `latest.json`, which is what offers the update.

`UPDATER_ENDPOINT` and `UPDATER_PUBKEY` are built into each app, so a version already installed
keeps using the ones it was built with.

### Notes

- Versions released before the updater was on can't update themselves: those users install one DMG.
- The notes users see are the tag's message, so use an annotated tag: `git tag -a v0.2.0`.
- The tag must be `v` + the `version` in `tauri.conf.json`, or the run stops.

## Checklist

- [ ] Bump `version` in `client/src-tauri/tauri.conf.json`, `client/package.json`
- [ ] CI green on the release commit
- [ ] `DESK_SERVER_URL` points at the live server (`curl $URL/health` answers)
- [ ] Tag + push, wait for the `release` run
- [ ] On a fresh Mac: DMG installs, launches without a Gatekeeper warning
- [ ] Log shows `desk-signer: protection = Secure Enclave key wrap` (needs the entitlements +
      provisioning profile from `crates/signer/README.md`; not wired yet)
- [ ] With the updater on: from the previous version, Settings › General offers this one, installs it
      and restarts with the wallets still there (test before announcing)
- [ ] Publish the draft release

Builds Apple Silicon only (`macos-latest` runner).
