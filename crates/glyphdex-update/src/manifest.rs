//! The update manifest (`latest.json`), Tauri style (ADR 0017).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// The platform key of this build, like `darwin-aarch64`.
pub fn platform_key() -> String {
    let os = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

/// One platform's artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformEntry {
    pub url: String,
    /// Lowercase hex sha256 of the artifact.
    pub sha256: String,
    pub size: u64,
    /// Base64 Ed25519 signature of the artifact bytes.
    pub signature: String,
}

/// A new public key announced by the key that is currently trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rotation {
    /// Base64 of the new 32 byte public key.
    pub new_public_key: String,
    /// Base64 signature, made by a trusted key, of `crate::sign::rotation_message`.
    pub signature: String,
}

/// The manifest with the platform entries still raw, so that an entry for a
/// platform we do not run on can be malformed without breaking us.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default = "stable")]
    pub channel: String,
    pub platforms: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Rotation>,
}

fn stable() -> String {
    "stable".to_string()
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Manifest> {
        serde_json::from_slice(bytes).map_err(|e| Error::Manifest(e.to_string()))
    }

    /// The entry for `platform`, parsed and validated. Other entries are never
    /// looked at.
    pub fn entry(&self, platform: &str) -> Result<PlatformEntry> {
        let raw = self
            .platforms
            .get(platform)
            .ok_or_else(|| Error::NoPlatform(platform.to_string()))?;
        let entry: PlatformEntry = serde_json::from_value(raw.clone())
            .map_err(|e| Error::Manifest(format!("entry {platform}: {e}")))?;
        validate_entry(&entry)?;
        Ok(entry)
    }
}

fn validate_entry(entry: &PlatformEntry) -> Result<()> {
    if entry.sha256.len() != 64
        || !entry
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::Manifest(
            "sha256 is not 64 lowercase hex digits".into(),
        ));
    }
    if entry.size == 0 {
        return Err(Error::Manifest("size is zero".into()));
    }
    if entry.signature.is_empty() {
        return Err(Error::Manifest("signature is empty".into()));
    }
    if !url_allowed(&entry.url) {
        return Err(Error::Manifest(format!("url not allowed: {}", entry.url)));
    }
    Ok(())
}

/// HTTPS anywhere; plain HTTP only to loopback (local test servers).
pub fn url_allowed(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|p| {
            url.strip_prefix(p)
                .is_some_and(|rest| rest.starts_with(['/', ':']))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry_json(url: &str) -> String {
        format!(
            r#"{{"url":"{url}","sha256":"{}","size":10,"signature":"AAAA"}}"#,
            "a".repeat(64)
        )
    }

    #[test]
    fn parses_and_picks_own_platform() {
        let json = format!(
            r#"{{"version":"1.0.0","notes":"n","platforms":{{"darwin-aarch64":{}}}}}"#,
            entry_json("https://x.test/a.tar.gz")
        );
        let m = Manifest::parse(json.as_bytes()).unwrap();
        assert_eq!(m.channel, "stable");
        assert_eq!(m.entry("darwin-aarch64").unwrap().size, 10);
        assert!(matches!(
            m.entry("darwin-x86_64"),
            Err(Error::NoPlatform(_))
        ));
    }

    #[test]
    fn a_bad_other_platform_entry_does_not_block() {
        let json = format!(
            r#"{{"version":"1.0.0","platforms":{{"darwin-aarch64":{},"darwin-x86_64":{{"nonsense":true}}}}}}"#,
            entry_json("https://x.test/a.tar.gz")
        );
        let m = Manifest::parse(json.as_bytes()).unwrap();
        assert!(m.entry("darwin-aarch64").is_ok());
        assert!(matches!(m.entry("darwin-x86_64"), Err(Error::Manifest(_))));
    }

    #[test]
    fn rejects_unsafe_entries() {
        for url in [
            "http://evil.test/a.tar.gz",
            "file:///etc/passwd",
            "ftp://x/a",
        ] {
            let json = format!(
                r#"{{"version":"1.0.0","platforms":{{"p":{}}}}}"#,
                entry_json(url)
            );
            assert!(
                Manifest::parse(json.as_bytes())
                    .unwrap()
                    .entry("p")
                    .is_err(),
                "{url}"
            );
        }
        let json = r#"{"version":"1.0.0","platforms":{"p":{"url":"https://x/a","sha256":"XYZ","size":1,"signature":"s"}}}"#;
        assert!(
            Manifest::parse(json.as_bytes())
                .unwrap()
                .entry("p")
                .is_err()
        );
    }

    #[test]
    fn loopback_http_is_allowed() {
        assert!(url_allowed("http://127.0.0.1:8080/a"));
        assert!(url_allowed("http://localhost/a"));
        assert!(!url_allowed("http://127.0.0.1.evil.test/a"));
        assert!(!url_allowed("http://localhost.evil.test/a"));
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(Manifest::parse(b"not json").is_err());
    }
}
