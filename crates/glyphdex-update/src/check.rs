//! Checking for an update: manifest, signature, platform, version.

use ed25519_dalek::VerifyingKey;

use crate::error::{Error, Result};
use crate::fetch::{Fetched, Fetcher};
use crate::manifest::{Manifest, PlatformEntry};
use crate::{sign, version};

/// An update that passed every check and can be downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub pub_date: Option<String>,
    pub entry: PlatformEntry,
    /// The key the artifact signature must verify with (a rotated key may differ
    /// from the embedded one).
    pub key_b64: String,
}

impl Release {
    pub fn key(&self) -> Result<VerifyingKey> {
        sign::parse_public_key(&self.key_b64)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    /// The manifest has not changed since the last check (ETag matched).
    NotModified,
    UpToDate {
        etag: Option<String>,
    },
    Available {
        release: Box<Release>,
        etag: Option<String>,
    },
}

pub struct CheckParams<'a> {
    pub manifest_url: &'a str,
    pub current_version: &'a str,
    pub platform: &'a str,
    pub trusted: &'a [VerifyingKey],
    pub etag: Option<&'a str>,
}

/// The only channel this build follows.
pub const CHANNEL: &str = "stable";

pub fn check(fetcher: &dyn Fetcher, p: &CheckParams<'_>) -> Result<CheckOutcome> {
    // No manifest at all means no signed release has been published.
    let (bytes, etag) = match fetcher.get(p.manifest_url, p.etag) {
        Ok(Fetched::NotModified) => return Ok(CheckOutcome::NotModified),
        Ok(Fetched::Body { bytes, etag }) => (bytes, etag),
        Err(Error::Network(m)) if m.contains("HTTP 404") => return Err(Error::Unsigned),
        Err(e) => return Err(e),
    };
    let sig_url = format!("{}.sig", p.manifest_url);
    let signature = match fetcher.get(&sig_url, None) {
        Ok(Fetched::Body { bytes, .. }) => String::from_utf8_lossy(&bytes).trim().to_string(),
        Ok(Fetched::NotModified) => return Err(Error::Unsigned),
        Err(Error::Network(m)) if m.contains("HTTP 404") => return Err(Error::Unsigned),
        Err(e) => return Err(e),
    };
    // Signature first: nothing in an unverified manifest is acted on.
    let manifest = Manifest::parse(&bytes)?;
    let key = sign::resolve_manifest_key(p.trusted, &manifest, &bytes, &signature)?;
    if manifest.channel != CHANNEL {
        return Ok(CheckOutcome::UpToDate { etag });
    }
    if !version::is_newer(&manifest.version, p.current_version)? {
        return Ok(CheckOutcome::UpToDate { etag });
    }
    let entry = manifest.entry(p.platform)?;
    Ok(CheckOutcome::Available {
        release: Box::new(Release {
            version: manifest.version,
            notes: manifest.notes,
            pub_date: manifest.pub_date,
            entry,
            key_b64: sign::public_key_b64_of(&key),
        }),
        etag,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::tests::{MemFetcher, entry_for};
    use ed25519_dalek::SigningKey;

    const URL: &str = "https://x.test/latest.json";

    fn key(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }

    fn manifest_json(version: &str, platform: &str, k: &SigningKey) -> Vec<u8> {
        let entry = entry_for(b"archive", k, "https://x.test/a.tar.gz");
        serde_json::to_vec(&serde_json::json!({
            "version": version,
            "notes": "notes",
            "channel": "stable",
            "platforms": { platform: entry, "other-os": {"junk": 1} },
        }))
        .unwrap()
    }

    fn fetcher(manifest: &[u8], sig_key: &SigningKey) -> MemFetcher {
        let mut f = MemFetcher::default();
        f.files.insert(URL.into(), manifest.to_vec());
        f.files.insert(
            format!("{URL}.sig"),
            sign::sign(sig_key, manifest).into_bytes(),
        );
        f.etags.insert(URL.into(), "\"e1\"".into());
        f
    }

    fn params<'a>(
        trusted: &'a [VerifyingKey],
        current: &'a str,
        etag: Option<&'a str>,
    ) -> CheckParams<'a> {
        CheckParams {
            manifest_url: URL,
            current_version: current,
            platform: "darwin-aarch64",
            trusted,
            etag,
        }
    }

    #[test]
    fn newer_release_is_available() {
        let k = key(1);
        let f = fetcher(&manifest_json("0.2.0", "darwin-aarch64", &k), &k);
        let trusted = [k.verifying_key()];
        match check(&f, &params(&trusted, "0.1.0", None)).unwrap() {
            CheckOutcome::Available { release, etag } => {
                assert_eq!(release.version, "0.2.0");
                assert_eq!(etag.as_deref(), Some("\"e1\""));
                assert_eq!(release.key().unwrap(), k.verifying_key());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn same_or_older_is_up_to_date() {
        let k = key(1);
        let trusted = [k.verifying_key()];
        for v in ["0.1.0", "0.0.9"] {
            let f = fetcher(&manifest_json(v, "darwin-aarch64", &k), &k);
            assert!(matches!(
                check(&f, &params(&trusted, "0.1.0", None)).unwrap(),
                CheckOutcome::UpToDate { .. }
            ));
        }
    }

    #[test]
    fn matching_etag_is_not_modified() {
        let k = key(1);
        let f = fetcher(&manifest_json("0.2.0", "darwin-aarch64", &k), &k);
        let trusted = [k.verifying_key()];
        assert_eq!(
            check(&f, &params(&trusted, "0.1.0", Some("\"e1\""))).unwrap(),
            CheckOutcome::NotModified
        );
    }

    #[test]
    fn unsigned_release_is_reported_as_unsigned() {
        let k = key(1);
        let mut f = fetcher(&manifest_json("0.2.0", "darwin-aarch64", &k), &k);
        f.files.remove(&format!("{URL}.sig"));
        let trusted = [k.verifying_key()];
        assert!(
            check(&f, &params(&trusted, "0.1.0", None))
                .unwrap_err()
                .is_unsigned()
        );
    }

    #[test]
    fn manifest_signed_by_an_unknown_key_is_refused() {
        let f = fetcher(&manifest_json("0.2.0", "darwin-aarch64", &key(1)), &key(9));
        let trusted = [key(1).verifying_key()];
        assert!(matches!(
            check(&f, &params(&trusted, "0.1.0", None)),
            Err(Error::BadSignature(_))
        ));
    }

    #[test]
    fn a_bad_entry_for_another_platform_does_not_block() {
        let k = key(1);
        // "other-os" is junk in every manifest of this test module.
        let f = fetcher(&manifest_json("0.2.0", "darwin-aarch64", &k), &k);
        let trusted = [k.verifying_key()];
        assert!(matches!(
            check(&f, &params(&trusted, "0.1.0", None)).unwrap(),
            CheckOutcome::Available { .. }
        ));
        // And a manifest without our platform is an error only for us.
        let f = fetcher(&manifest_json("0.2.0", "darwin-x86_64", &k), &k);
        assert!(matches!(
            check(&f, &params(&trusted, "0.1.0", None)),
            Err(Error::NoPlatform(_))
        ));
    }

    #[test]
    fn rotated_key_is_returned_for_the_artifact() {
        let (old, new) = (key(1), key(2));
        let entry = entry_for(b"archive", &new, "https://x.test/a.tar.gz");
        let manifest = serde_json::to_vec(&serde_json::json!({
            "version": "0.2.0", "channel": "stable",
            "platforms": {"darwin-aarch64": entry},
            "rotation": sign::make_rotation(&old, &new),
        }))
        .unwrap();
        let f = fetcher(&manifest, &new);
        let trusted = [old.verifying_key()];
        match check(&f, &params(&trusted, "0.1.0", None)).unwrap() {
            CheckOutcome::Available { release, .. } => {
                assert_eq!(release.key().unwrap(), new.verifying_key())
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn other_channels_are_ignored() {
        let k = key(1);
        let entry = entry_for(b"a", &k, "https://x.test/a");
        let manifest = serde_json::to_vec(&serde_json::json!({
            "version": "9.0.0", "channel": "beta", "platforms": {"darwin-aarch64": entry},
        }))
        .unwrap();
        let f = fetcher(&manifest, &k);
        let trusted = [k.verifying_key()];
        assert!(matches!(
            check(&f, &params(&trusted, "0.1.0", None)).unwrap(),
            CheckOutcome::UpToDate { .. }
        ));
    }
}
