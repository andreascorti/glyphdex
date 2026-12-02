# Release runbook

Steps in order, with exact commands and file names. How updates work inside the app is in [20-updates.md](20-updates.md) and [ADR 0017](adr/0017-in-app-updates.md). The plan for going public is [21-source-available-release-plan.md](21-source-available-release-plan.md).

## 1. Cut a release

1. Make sure the changes are merged into `main` and the gates are green on a clean checkout:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

2. Move the entries under `## [Unreleased]` in `CHANGELOG.md` to a new `## [X.Y.Z] - YYYY-MM-DD` section, update the compare links at the bottom, and merge that change into `main`.
3. See which version the workflow will pick:

   ```bash
   python3 scripts/release-version.py next auto
   ```

   `auto` reads the conventional commits since the latest `v*` tag: a breaking change or `feat` bumps minor (a breaking change bumps major from 1.0.0), anything else bumps patch. It stops with "Nothing to release" when only `chore(release)` commits are new.
4. In GitHub, open Actions, Release macOS DMGs and updates, Run workflow, branch `main`, and choose the bump (`auto`, `patch`, `minor` or `major`). The workflow refuses any other branch.
5. Wait for the jobs `prepare`, `build` (Intel and Apple silicon), `sign` and `publish`. The `publish` job commits `chore(release): vX.Y.Z` to `main`, then creates the tag and the release.
6. Check the release page for these files:
   - `Glyphdex-X.Y.Z-macos-apple-silicon.dmg` and `Glyphdex-X.Y.Z-macos-intel.dmg`
   - `SHA256SUMS.txt`
   - `Glyphdex-X.Y.Z-macos-apple-silicon.app.tar.gz` and `Glyphdex-X.Y.Z-macos-intel.app.tar.gz`
   - `latest.json` and `latest.json.sig`
7. If a run fails after the version bump commit, run the workflow again: `release-version.py next` uses the version in `Cargo.toml` when it is ahead of the latest tag. If the tag or release already exists, delete that release and tag first, or the `prepare` job fails.

A pre-release version (one containing a hyphen) is published as a GitHub pre-release. GitHub's "latest" skips pre-releases, so installed apps never see it.

## 2. Secrets the workflow uses

Set them under Settings, Secrets and variables, Actions of the repo that runs the workflow.

| Secret | Used for | When absent |
| --- | --- | --- |
| `MACOS_CERTIFICATE` | Base64 of the Developer ID Application `.p12` | Notice in the log, the app is signed ad hoc |
| `MACOS_CERTIFICATE_PASSWORD` | Password of that `.p12` and of the temporary keychain | Same as above |
| `DEVELOPER_ID_APPLICATION` | Signing identity name passed to `scripts/bundle-macos.sh` | Same as above |
| `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` | Notarization and stapling in `scripts/notarize-macos.sh` | The script prints a notice and exits 0, the DMG is not notarized |
| `UPDATE_SIGNING_KEY` | Ed25519 private key that signs `latest.json` and the update archives | Warning in the log, the release has DMGs and `SHA256SUMS.txt` only, installed apps ignore it |
| `UPDATE_SIGNING_KEY_PREVIOUS` | Old private key, only during a key rotation | No `rotation` block in `latest.json` |

Nothing fails because a secret is missing. Without the Apple secrets, the DMG opens only after the user approves it in Gatekeeper (see step 4).

Create the update signing key once:

```bash
scripts/update-keygen.sh
```

1. Store `PRIVATE_KEY` in the secret `UPDATE_SIGNING_KEY` and in a password manager.
2. Put `PUBLIC_KEY` in `EMBEDDED_PUBLIC_KEY` in `crates/glyphdex-update/src/lib.rs` and release a build that contains it.
3. Never commit the private key. Rotation steps are in [20-updates.md](20-updates.md).

Export a Developer ID certificate for `MACOS_CERTIFICATE`:

```bash
base64 -i DeveloperID.p12 | pbcopy
```

## 3. Verify the DMG with a scratch HOME

Never launch a test build with the real `HOME` or the real dex.

```bash
VERSION=X.Y.Z
ARCH=apple-silicon   # or intel
SCRATCH="$(mktemp -d /tmp/glyphdex-verify.XXXXXX)"
mkdir -p "$SCRATCH/home" "$SCRATCH/dex"
cp -R examples/glyphdex-demo-dex/. "$SCRATCH/dex/"
gh release download "vX.Y.Z" --pattern "Glyphdex-$VERSION-macos-$ARCH.dmg" --pattern SHA256SUMS.txt --dir "$SCRATCH"
(cd "$SCRATCH" && shasum -a 256 -c SHA256SUMS.txt --ignore-missing)
hdiutil attach "$SCRATCH/Glyphdex-$VERSION-macos-$ARCH.dmg" -mountpoint "$SCRATCH/mnt" -nobrowse
ditto "$SCRATCH/mnt/Glyphdex.app" "$SCRATCH/Glyphdex.app"
hdiutil detach "$SCRATCH/mnt"
HOME="$SCRATCH/home" "$SCRATCH/Glyphdex.app/Contents/MacOS/glyphdex"
```

In the app, choose the copied dex at `$SCRATCH/dex` in the setup wizard.

Check:

- The app opens, the version in About is `X.Y.Z`, and Settings, Updates shows an update line.
- `codesign --verify --deep --strict "$SCRATCH/Glyphdex.app"` exits 0.
- `codesign -dv "$SCRATCH/Glyphdex.app" 2>&1 | grep -E 'Authority|TeamIdentifier|Signature'` shows the Developer ID authority when the certificate secret was set, and `Signature=adhoc` when it was not.

Clean up: `rm -rf "$SCRATCH"`.

## 4. Verify Gatekeeper on a clean Mac

Use a Mac that has never run Glyphdex and is not the build machine, or a fresh macOS user account.

1. Download the DMG from the release page in a browser, so it carries the quarantine flag. Do not use `curl` or `gh`, which skip it.
2. Open the DMG, drag Glyphdex to Applications, and open it from Applications.
3. A notarized and stapled build opens with at most the standard "downloaded from the Internet" prompt.
4. Confirm with:

   ```bash
   spctl --assess --type execute --verbose /Applications/Glyphdex.app
   xcrun stapler validate /Applications/Glyphdex.app
   ```

   Expected for a notarized build: `accepted`, `source=Notarized Developer ID`, and `The validate action worked!`.
5. A build without the Apple secrets is rejected by `spctl`. The user can open it with System Settings, Privacy and Security, Open Anyway, or with `xattr -cr /Applications/Glyphdex.app`. Do not ship that way to the general public.

## 5. Publish: source repo or a public releases repo

OWNER DECISION (open): same repo for source and releases, or a release only repo such as `glyphdex-releases`. Decide before the first public release, because the app reads the update manifest from one URL compiled into it: `MANIFEST_URL` and `RELEASES_PAGE` in `crates/glyphdex-update/src/lib.rs`. Apps already installed keep the old URL.

### Option A: publish from the source repo (current behaviour)

No extra setup. The workflow in `.github/workflows/release-macos.yml` uses `github.token` and creates the release in the repo it runs in. The source repo must be public for installed apps to fetch `latest.json` without a token.

### Option B: publish to a public releases repo

The existing workflow does not do this yet: it creates the release in `${{ github.repository }}` and builds the update URLs from that name. Adapting it is a separate change to the workflow and to `MANIFEST_URL` and `RELEASES_PAGE`. The setup for it:

1. Create the public repo `glyphdex-releases` with a README, the licence text and a copy of `CHANGELOG.md`.
2. Create a fine grained personal access token:
   - Resource owner: the account or org that owns `glyphdex-releases`.
   - Repository access: only `glyphdex-releases`.
   - Permission: Contents, read and write. Nothing else.
   - Set an expiry and write the renewal date in your calendar.
3. In the source repo add it as the secret `RELEASES_REPO_TOKEN`.
4. In the workflow, run `gh release create` with `GH_TOKEN` set to that secret and `--repo <owner>/glyphdex-releases`, and build `base` in the `sign` job from that repo name.
5. Change `MANIFEST_URL` and `RELEASES_PAGE` to the releases repo, and ship a build with the change before the first release that lives there.
6. Upload by hand if the workflow cannot yet (replace `OWNER`):

   ```bash
   gh release create "vX.Y.Z" --repo OWNER/glyphdex-releases \
     --title "Glyphdex vX.Y.Z" --notes-file notes.md \
     Glyphdex-X.Y.Z-macos-*.dmg SHA256SUMS.txt \
     Glyphdex-X.Y.Z-macos-*.app.tar.gz latest.json latest.json.sig
   ```

   The files come from the workflow run artifacts: `gh run download <run-id>`.

OWNER DECISION (open): publish the source with the full git history or a squashed history. Decide after the history scan in step 1 of the plan finds no secrets or personal paths. If it does, use a squashed history, which also means a new repo.

## 6. Go-live checklist

From step 7 of [21-source-available-release-plan.md](21-source-available-release-plan.md). Tick each item before making anything public.

- [ ] OWNER DECISION taken: same repo or release only repo (section 5).
- [ ] OWNER DECISION taken: full or squashed history (section 5).
- [ ] Blockers from the plan cleared: employer IP check, CLA or DCO, Apple Developer account, asset audit.
- [ ] History and content scan done (gitleaks or trufflehog), no secrets or personal paths.
- [ ] Gates green on a clean checkout: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo deny check licenses` once `deny.toml` exists.
- [ ] `LICENSE`, `THIRD_PARTY_NOTICES.md`, `SECURITY.md`, `CONTRIBUTING.md` and `CODE_OF_CONDUCT.md` are in the repo.
- [ ] `UPDATE_SIGNING_KEY` is set, its public key is in `EMBEDDED_PUBLIC_KEY`, and the private key is backed up outside GitHub.
- [ ] Developer ID and notarization secrets are set (section 2), or the owner accepted shipping ad hoc.
- [ ] A release was cut with section 1 and the DMG passed section 3 with a scratch `HOME`.
- [ ] Gatekeeper opened the notarized DMG on a clean Mac (section 4).
- [ ] An installed older build updated to the new release from inside the app (Settings, Updates, Check now).
- [ ] The repo is public.
- [ ] Private vulnerability reporting is enabled (Settings, Code security).
- [ ] Discussions or Issues are enabled, as chosen, with the labels used by the issue forms created first.
- [ ] An ADR records the licence decision and the alternatives.
