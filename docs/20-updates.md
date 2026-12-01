# Updates

How Glyphdex updates itself, how the signing key is made and kept, and how a release is published. The decisions are in [ADR 0017](adr/0017-in-app-updates.md).

## What the user sees

- At launch and every 24 hours the app asks GitHub for `latest.json` (a conditional request, so an unchanged file costs almost nothing). Settings, Updates switches this off; Check now asks at once.
- A newer version shows a quiet "Update available" chip at the right of the status bar (on every page, not only under a note). The chip opens a dialog with the release notes and three choices: Install and restart, Skip this version, Later. Skipping is remembered in the config (`update_skipped_version`) until a newer version appears; Check now still offers it.
- Install and restart downloads the update, checks it, saves your notes, quits, swaps the app and opens the new one. With Download automatically on, the download happens as soon as the version is found and the chip reads "Restart to update".
- Entry points, all showing the same state and wording (one source: `StateFile` in `crates/glyphdex-update/src/state.rs`):
  - The chip (above) opens the update dialog.
  - About Glyphdex (app menu or command palette) shows the logo, version, description, licence, project link, the same update line as Settings and the chip, and a Check now button. When a version is on offer (or downloading or ready), a Show button closes About and opens the update dialog, which holds the release notes, Install and restart, Skip this version and Later.
  - The menu bar helper shows the update line in its menu (checking, available, downloading, ready, up to date with the last check time, or the error). Clicking it opens `glyphdex://updates`: the update dialog when a version is on offer, else About. The helper reads the text from the state file the app writes, it has no wording of its own.
  - Settings, Updates shows the same line, Check now, a Show button for the dialog, and the toggles.
- A macOS notification for a new version exists and is off by default (Settings, Updates, Notify me).
- Nothing about you is sent: the requests carry no identifier beyond what HTTP itself sends.

If Glyphdex is in a folder it cannot write to, the app opens the release page and shows the download in Finder, and you replace the app by hand.

## What is checked

Every release has an Ed25519 signature over `latest.json` (`latest.json.sig`) and one over each `.app.tar.gz`. The app trusts the public key compiled into it (`EMBEDDED_PUBLIC_KEY` in `crates/glyphdex-update/src/lib.rs`). Before anything is unpacked it checks the manifest signature, the file size, the sha256 and the artifact signature. A release without a signature file is ignored. Only the entry for the Mac's own architecture is read, so a bad entry for the other one never blocks an update. Plain HTTP is accepted only for `localhost` (tests).

After the swap, if both the old and the new app carry an Apple team identifier, the two must match. With the current ad-hoc signing there is none and the check is skipped and logged (`~/Library/Application Support/dev.glyphdex.app/updates/install.log`).

## Where files go

| What | Where |
| --- | --- |
| Downloads | `~/Library/Caches/dev.glyphdex.app/updates/<version>/` (older versions are deleted after a success) |
| Unpacked app | `~/Library/Application Support/dev.glyphdex.app/staging/` |
| State for the menu bar helper | `~/Library/Application Support/dev.glyphdex.app/updates/state.json` |
| Install log and last result | `~/Library/Application Support/dev.glyphdex.app/updates/install.log`, `last-install.json` |

## The signing key

Create it once, on your machine:

```bash
scripts/update-keygen.sh
```

It prints `PRIVATE_KEY=...` and `PUBLIC_KEY=...`.

1. Put the private key in the repo secret `UPDATE_SIGNING_KEY` (Settings, Secrets and variables, Actions). Never commit it.
2. Put the public key in `EMBEDDED_PUBLIC_KEY` in `crates/glyphdex-update/src/lib.rs`, and release a build with it. Updates published before that build exists cannot be verified by older apps.
3. Back the private key up in a password manager, in a second place that is not GitHub. If it is lost, nobody can publish an update that installed apps accept; they stay on their version until the user installs a new DMG that embeds a new key.

Without `UPDATE_SIGNING_KEY` the release workflow still publishes the DMGs and prints a warning; it publishes no update files, and installed apps ignore that release.

## Rotating the key

Rotate when the key may have leaked, or on a schedule.

1. Run `scripts/update-keygen.sh` for the new pair.
2. Store the old private key in the secret `UPDATE_SIGNING_KEY_PREVIOUS` and the new one in `UPDATE_SIGNING_KEY`.
3. Release. The workflow signs the manifest and the archives with the new key and adds a `rotation` block to `latest.json`: the new public key, signed by the old key. Installed apps accept it because they trust the old key.
4. In the same release, change `EMBEDDED_PUBLIC_KEY` to the new public key, so new installs trust it directly.
5. Once most users have updated, delete `UPDATE_SIGNING_KEY_PREVIOUS`. Keep adding it for as long as you want apps that still embed the old key to follow.

The app does not remember a rotated key: every manifest of the transition carries the block, until a release embeds the new key. If the old key leaked to someone who can also publish releases, rotation cannot protect users who still trust it: tell them to install from the DMG.

## Releasing

Run the Release workflow from main (Actions, Release macOS DMGs and updates). It works out the version, builds both architectures, and publishes:

- `Glyphdex-<version>-macos-<apple-silicon|intel>.dmg` and `SHA256SUMS.txt`, for first installs;
- `Glyphdex-<version>-macos-<apple-silicon|intel>.app.tar.gz`, the update archives;
- `latest.json` and `latest.json.sig`, which the app fetches from `releases/latest/download/`.

GitHub's "latest" skips pre-releases, so a pre-release never reaches installed apps. The release notes in the dialog are the commit subjects since the last release.

Optional Apple secrets (nothing fails without them): `MACOS_CERTIFICATE` (a base64 `.p12` of a Developer ID Application certificate), `MACOS_CERTIFICATE_PASSWORD`, `DEVELOPER_ID_APPLICATION` (the identity name), and for notarization `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`.

## Trying it without a release

- `scripts/update-dry-run.sh` builds fake archives, signs a `latest.json` with a throwaway key and verifies it the way the app does. Nothing is uploaded.
- `scripts/update-install-test.sh` runs the real installer helper on scratch bundles: one that starts (the swap stays) and one that does not (the old app is restored).
- `cargo test -p glyphdex-update` includes an end to end test: a local server, a signed manifest and archive, the real download, and the swap on a scratch bundle.
- A debug build (not release) reads `GLYPHDEX_UPDATE_URL` and `GLYPHDEX_UPDATE_PUBLIC_KEY` to follow a local server. Release builds ignore both. Use a scratch `HOME` and a copy of the dex when you launch it.

## Not covered yet

- Developer ID signing and notarization are optional and untested until a certificate exists.
- Delta updates, a beta channel (the manifest has a `channel` field, only `stable` is followed) and a separate release repo (change `MANIFEST_URL` and `RELEASES_PAGE`).
