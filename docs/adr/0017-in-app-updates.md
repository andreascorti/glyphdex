# ADR 0015: In-app updates

Status: accepted

## Context

Updating Glyphdex meant finding the new DMG on GitHub, mounting it and dragging the app over the old one. The goal is that the user updates without leaving the app, with at most one restart: check, notify, download, verify, install, relaunch.

The builds are ad-hoc signed today. There is no Apple Developer ID yet, so nothing can rely on Apple's notarization or on a stable code signing identity to prove where an update comes from. The update channel therefore needs its own proof of origin.

## Decision

**Hosting.** GitHub Releases. The release carries a manifest asset `latest.json`, fetched from `https://github.com/andreascorti/glyphdex/releases/latest/download/latest.json`. The URL is one constant (`glyphdex_update::MANIFEST_URL`), so moving to a separate release repo is a one line change. The repo is public, so the app needs no token.

**Manifest.** Tauri style JSON: `version`, `notes`, `pub_date`, `channel` (only `stable` today, the field is kept), and `platforms` keyed `darwin-aarch64` and `darwin-x86_64`, each with `url`, `sha256`, `size` and `signature`. The app parses only the entry for its own platform, so a malformed entry for another platform never blocks an update. The manifest itself is signed too: a detached `latest.json.sig` sits next to it.

**Update artifact.** A `.app.tar.gz` per architecture holding `Glyphdex.app`, which includes the nested helper `Glyphdex Menu.app`. The DMG stays for first installs.

**Signing.** Our own Ed25519 keypair (`ed25519-dalek`, pinned exactly). The public key is embedded in the app. The private key lives only in the GitHub secret `UPDATE_SIGNING_KEY` and never in the repo. The release workflow signs when the secret exists and skips signing with a clear warning when it does not; the app ignores unsigned releases. The artifact signature covers the bytes of the `.app.tar.gz`; the manifest signature covers the bytes of `latest.json`. Both are verified before anything is unpacked.

**Key rotation.** A manifest may carry a `rotation` block with a new public key and a signature of that key made by the key currently embedded in the app. The manifest and artifacts are then signed with the new key. The app accepts them when the rotation signature verifies against a key it already trusts. The new key is not persisted: every manifest of the transition carries the block until an app release embeds the new key. This lets us replace a key that is suspected of leaking, as long as the old key was not the one leaked to an attacker who can also publish releases (see consequences).

**Developer ID is optional.** The release workflow accepts optional signing and notarization secrets and does not fail without them. After an install, if both the old and the new bundle have a team identifier they must match; with ad-hoc signing the check is skipped and the skip is logged.

**Storage.** Downloads go to `~/Library/Caches/<bundle-id>/updates/<version>/` (resumed when a partial file exists, size and sha256 checked, older versions deleted after a success). The unpacked app is staged in `~/Library/Application Support/<bundle-id>/staging/`, which sits on the same volume as `/Applications` and `~/Applications` on a normal Mac, so the final move is an atomic rename. When it is not the same volume the helper copies into a sibling folder of the install location first, then renames.

**Install.** The app quits (and with it the menu bar helper). A small detached helper, `glyphdex-install`, renames the old bundle to a backup next to it, moves the new one in, relaunches, and deletes the backup once the new app reports a successful start. On any failure it restores the backup. When the install location is not writable, the app opens the release page and reveals the download in Finder instead.

**Notify.** A check on launch, then every 24 hours, with `If-None-Match` so an unchanged manifest costs one tiny request. It can be switched off in Settings. The state machine follows Zed's: Idle, Checking, Downloading with progress, Installing, ReadyToRestart, UpToDate, Errored. A quiet "Update available" chip in the status bar opens a dialog with the release notes, Install and restart, and Skip this version (stored in the config). Settings gets an Updates section: automatic check, Check now, last check time, automatic download. The menu bar helper shows the same state in its menu. A macOS notification exists and is off by default. No user data and no telemetry are sent: the requests carry no identifier beyond what HTTP itself sends.

**Versions.** Compared with semver; pre-release and build fields are ignored on the stable channel (a pre-release manifest version is never offered).

**Transport.** Requests and downloads run through the `curl` that ships with macOS (`/usr/bin/curl`), over HTTPS. This avoids a second TLS stack and C build dependencies for a few small requests, and gives resume and conditional requests for free. Plain HTTP is accepted only for loopback hosts, which is what the tests use.

## Assumptions

- There is no Developer ID certificate yet. A file fetched by `curl` carries no quarantine flag, so Gatekeeper does not assess the unpacked app, as it does not for a build made locally. This is assumed, not yet checked on a real installed update; if it proves wrong, the optional signing and notarization secrets are the way out.
- The repo is public, so the manifest and artifacts need no authentication. A private repo would need a different host.
- Only macOS is supported (the only platform Glyphdex ships on).

## Consequences of losing the signing key

- Lost private key (no leak): nobody can publish a signed update any more. Installed apps keep working but stop updating until the user installs a new DMG that embeds a new public key. A rotation is only possible while the old private key still exists, so the key is backed up (see `docs/20-updates.md`).
- Leaked private key: an attacker who can also publish to the release repo can ship a malicious update. Rotate to a new key immediately, release, and tell users to install from the DMG if they distrust the interim. The rotation block does not help against someone holding the old key, which is why the key is also protected as a GitHub secret with limited access.

## Options considered

**Sparkle.**

- Pros: mature, handles delta updates, EdDSA signatures, the standard on macOS.
- Cons: an Objective-C framework to embed and bridge from Rust, its own appcast format, and a UI we would restyle. We need a small state machine we can drive from our own status bar, so the integration cost outweighs the features we would use.

**The Zed flow (mount a DMG, copy the app).**

- Pros: reuses the DMG we already build.
- Cons: mounting disk images from a background process is slower and more fragile than unpacking a tarball, and needs `hdiutil` cleanup paths. A `.app.tar.gz` unpacks directly.

**The Tauri updater plugin.**

- Pros: the manifest and signature scheme we copied are well tested.
- Cons: it needs Tauri, and Glyphdex is a GPUI app. Only the manifest shape is borrowed.

**Notify only (link to the release page).**

- Pros: no signing story needed.
- Cons: does not meet the goal of updating without leaving the app. It stays as the fallback for a non writable install location.
