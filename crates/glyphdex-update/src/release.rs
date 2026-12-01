//! Building and signing `latest.json` for a release (used by CI, ADR 0015).

use std::path::PathBuf;

use ed25519_dalek::SigningKey;

use crate::download::sha256_file;
use crate::error::{Error, Result};
use crate::manifest::{Manifest, PlatformEntry};
use crate::sign;

/// One built artifact to publish.
pub struct ArtifactInput {
    /// Manifest platform key, like `darwin-aarch64`.
    pub platform: String,
    /// Where the artifact will be downloaded from.
    pub url: String,
    /// The local file, read for its size, hash and signature.
    pub path: PathBuf,
}

/// Returns the manifest bytes and the detached signature (base64).
///
/// Artifacts are signed with `key`. `rotate_from` is the previous key when the
/// public key changes with this release: it signs the announcement of `key`.
pub fn build_manifest(
    version: &str,
    notes: &str,
    pub_date: &str,
    artifacts: &[ArtifactInput],
    key: &SigningKey,
    rotate_from: Option<&SigningKey>,
) -> Result<(Vec<u8>, String)> {
    if artifacts.is_empty() {
        return Err(Error::Manifest("no artifacts".into()));
    }
    crate::version::core(version)?;
    let mut platforms = std::collections::BTreeMap::new();
    for a in artifacts {
        let bytes = std::fs::read(&a.path)?;
        let entry = PlatformEntry {
            url: a.url.clone(),
            sha256: sha256_file(&a.path)?,
            size: bytes.len() as u64,
            signature: sign::sign(key, &bytes),
        };
        let value = serde_json::to_value(&entry).map_err(|e| Error::Manifest(e.to_string()))?;
        if platforms.insert(a.platform.clone(), value).is_some() {
            return Err(Error::Manifest(format!(
                "duplicate platform {}",
                a.platform
            )));
        }
    }
    let manifest = Manifest {
        version: version.trim_start_matches('v').to_string(),
        notes: notes.to_string(),
        pub_date: Some(pub_date.to_string()),
        channel: crate::check::CHANNEL.to_string(),
        platforms,
        rotation: rotate_from.map(|old| sign::make_rotation(old, key)),
    };
    let mut bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|e| Error::Manifest(e.to_string()))?;
    bytes.push(b'\n');
    let signature = sign::sign(key, &bytes);
    Ok((bytes, signature))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{CheckOutcome, CheckParams, check};
    use crate::download::{fetch_artifact, tests::MemFetcher};

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }

    #[test]
    fn generated_manifest_passes_the_checker_and_the_artifact_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.app.tar.gz");
        std::fs::write(&file, b"pretend archive").unwrap();
        let url = "https://x.test/releases/download/v0.2.0/a.app.tar.gz";
        let (bytes, sig) = build_manifest(
            "v0.2.0",
            "- feat: things",
            "2026-12-01T12:00:00Z",
            &[ArtifactInput {
                platform: "darwin-aarch64".into(),
                url: url.into(),
                path: file.clone(),
            }],
            &key(1),
            None,
        )
        .unwrap();
        let mut f = MemFetcher::default();
        f.files.insert("https://x.test/latest.json".into(), bytes);
        f.files
            .insert("https://x.test/latest.json.sig".into(), sig.into_bytes());
        f.files.insert(url.into(), std::fs::read(&file).unwrap());
        let trusted = [key(1).verifying_key()];
        let outcome = check(
            &f,
            &CheckParams {
                manifest_url: "https://x.test/latest.json",
                current_version: "0.1.0",
                platform: "darwin-aarch64",
                trusted: &trusted,
                etag: None,
            },
        )
        .unwrap();
        let CheckOutcome::Available { release, .. } = outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(release.version, "0.2.0");
        let cache = dir.path().join("cache");
        let got = fetch_artifact(
            &f,
            &release.entry,
            &release.key().unwrap(),
            &cache,
            "0.2.0",
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(std::fs::read(got).unwrap(), b"pretend archive");
    }

    #[test]
    fn rotation_block_is_emitted_and_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.tar.gz");
        std::fs::write(&file, b"x").unwrap();
        let (bytes, sig) = build_manifest(
            "1.0.0",
            "",
            "2026-12-01T00:00:00Z",
            &[ArtifactInput {
                platform: "p".into(),
                url: "https://x/a".into(),
                path: file,
            }],
            &key(2),
            Some(&key(1)),
        )
        .unwrap();
        let m = Manifest::parse(&bytes).unwrap();
        let got = sign::resolve_manifest_key(&[key(1).verifying_key()], &m, &bytes, &sig).unwrap();
        assert_eq!(got, key(2).verifying_key());
    }

    #[test]
    fn refuses_duplicates_empty_and_bad_versions() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        std::fs::write(&file, b"x").unwrap();
        let a = || ArtifactInput {
            platform: "p".into(),
            url: "https://x/a".into(),
            path: file.clone(),
        };
        assert!(build_manifest("1.0.0", "", "d", &[], &key(1), None).is_err());
        assert!(build_manifest("1.0.0", "", "d", &[a(), a()], &key(1), None).is_err());
        assert!(build_manifest("nope", "", "d", &[a()], &key(1), None).is_err());
    }
}
