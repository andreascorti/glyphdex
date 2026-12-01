//! Downloading an update artifact into the cache and proving it is genuine.

use std::io::Read;
use std::path::{Path, PathBuf};

use ed25519_dalek::VerifyingKey;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::fetch::Fetcher;
use crate::manifest::PlatformEntry;
use crate::sign;

/// Lowercase hex sha256 of a file, read in chunks.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file name taken from the URL, reduced to safe characters.
fn file_name(url: &str) -> String {
    let last = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    let clean: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if clean.is_empty() || clean.starts_with('.') {
        "Glyphdex.app.tar.gz".to_string()
    } else {
        clean
    }
}

/// The version folder name must be a plain path component.
fn safe_version(version: &str) -> Result<&str> {
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
    {
        return Err(Error::Manifest(format!("unusable version '{version}'")));
    }
    Ok(version)
}

/// Checks size, sha256 and signature of `path`.
pub fn verify_artifact(path: &Path, entry: &PlatformEntry, key: &VerifyingKey) -> Result<()> {
    let size = std::fs::metadata(path)?.len();
    if size != entry.size {
        return Err(Error::Integrity(format!(
            "size {size}, expected {}",
            entry.size
        )));
    }
    let sha = sha256_file(path)?;
    if sha != entry.sha256 {
        return Err(Error::Integrity(
            "sha256 does not match the manifest".into(),
        ));
    }
    sign::verify(key, &std::fs::read(path)?, &entry.signature)
}

/// Downloads the artifact of `version` into `<updates_dir>/<version>/`, checks
/// it, and removes the folders of other versions. A file already there that
/// verifies is reused. A file that fails verification is deleted.
pub fn fetch_artifact(
    fetcher: &dyn Fetcher,
    entry: &PlatformEntry,
    key: &VerifyingKey,
    updates_dir: &Path,
    version: &str,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf> {
    let version_dir = updates_dir.join(safe_version(version)?);
    std::fs::create_dir_all(&version_dir)?;
    let dest = version_dir.join(file_name(&entry.url));
    if dest.exists() && verify_artifact(&dest, entry, key).is_ok() {
        progress(entry.size, entry.size);
    } else {
        let _ = std::fs::remove_file(&dest);
        fetcher.download(&entry.url, &dest, entry.size, progress)?;
        if let Err(e) = verify_artifact(&dest, entry, key) {
            let _ = std::fs::remove_file(&dest);
            return Err(e);
        }
    }
    remove_other_versions(updates_dir, version);
    Ok(dest)
}

/// Deletes every folder in `updates_dir` except `keep`.
pub fn remove_other_versions(updates_dir: &Path, keep: &str) {
    let Ok(entries) = std::fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy() != keep {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fetch::{Fetched, part_path};
    use ed25519_dalek::SigningKey;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Serves bytes from memory.
    #[derive(Default)]
    pub struct MemFetcher {
        pub files: HashMap<String, Vec<u8>>,
        pub etags: HashMap<String, String>,
        pub downloads: RefCell<u32>,
    }

    impl Fetcher for MemFetcher {
        fn get(&self, url: &str, etag: Option<&str>) -> Result<Fetched> {
            let Some(bytes) = self.files.get(url) else {
                return Err(Error::Network(format!("HTTP 404 for {url}")));
            };
            let tag = self.etags.get(url).cloned();
            if tag.is_some() && tag.as_deref() == etag {
                return Ok(Fetched::NotModified);
            }
            Ok(Fetched::Body {
                bytes: bytes.clone(),
                etag: tag,
            })
        }
        fn download(
            &self,
            url: &str,
            dest: &Path,
            expected: u64,
            progress: &mut dyn FnMut(u64, u64),
        ) -> Result<()> {
            *self.downloads.borrow_mut() += 1;
            let bytes = self
                .files
                .get(url)
                .ok_or_else(|| Error::Network("404".into()))?;
            progress(bytes.len() as u64 / 2, expected);
            std::fs::write(part_path(dest), bytes)?;
            std::fs::rename(part_path(dest), dest)?;
            Ok(())
        }
    }

    pub fn entry_for(bytes: &[u8], key: &SigningKey, url: &str) -> PlatformEntry {
        PlatformEntry {
            url: url.to_string(),
            sha256: sha256_bytes(bytes),
            size: bytes.len() as u64,
            signature: sign::sign(key, bytes),
        }
    }

    #[test]
    fn good_download_is_kept_and_other_versions_removed() {
        let key = SigningKey::from_bytes(&[1; 32]);
        let data = b"archive bytes".to_vec();
        let url = "https://x.test/Glyphdex-0.2.0.app.tar.gz";
        let entry = entry_for(&data, &key, url);
        let mut f = MemFetcher::default();
        f.files.insert(url.into(), data.clone());
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("0.1.5")).unwrap();
        let mut last = (0, 0);
        let path = fetch_artifact(
            &f,
            &entry,
            &key.verifying_key(),
            dir.path(),
            "0.2.0",
            &mut |d, t| last = (d, t),
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), data);
        assert!(!dir.path().join("0.1.5").exists());
        // A second call reuses the verified file.
        fetch_artifact(
            &f,
            &entry,
            &key.verifying_key(),
            dir.path(),
            "0.2.0",
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(*f.downloads.borrow(), 1);
        assert_eq!(last.1, entry.size);
    }

    #[test]
    fn wrong_sha_is_rejected_and_deleted() {
        let key = SigningKey::from_bytes(&[1; 32]);
        let data = b"archive bytes".to_vec();
        let url = "https://x.test/a.tar.gz";
        let mut entry = entry_for(&data, &key, url);
        entry.sha256 = "0".repeat(64);
        let mut f = MemFetcher::default();
        f.files.insert(url.into(), data);
        let dir = tempfile::tempdir().unwrap();
        let err = fetch_artifact(
            &f,
            &entry,
            &key.verifying_key(),
            dir.path(),
            "1.0.0",
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, Error::Integrity(_)));
        assert!(!dir.path().join("1.0.0/a.tar.gz").exists());
    }

    #[test]
    fn tampered_file_fails_the_signature_even_with_a_matching_hash() {
        let key = SigningKey::from_bytes(&[1; 32]);
        let signed = b"genuine archive".to_vec();
        let url = "https://x.test/a.tar.gz";
        let mut entry = entry_for(&signed, &key, url);
        // The attacker swaps the file and also fixes size and hash in the entry,
        // but cannot produce a signature.
        let evil = b"malicious archi".to_vec();
        entry.sha256 = sha256_bytes(&evil);
        entry.size = evil.len() as u64;
        let mut f = MemFetcher::default();
        f.files.insert(url.into(), evil);
        let dir = tempfile::tempdir().unwrap();
        let err = fetch_artifact(
            &f,
            &entry,
            &key.verifying_key(),
            dir.path(),
            "1.0.0",
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(matches!(err, Error::BadSignature(_)));
    }

    #[test]
    fn wrong_size_is_rejected() {
        let key = SigningKey::from_bytes(&[1; 32]);
        let data = b"archive bytes".to_vec();
        let url = "https://x.test/a.tar.gz";
        let mut entry = entry_for(&data, &key, url);
        entry.size += 1;
        let mut f = MemFetcher::default();
        f.files.insert(url.into(), data);
        let dir = tempfile::tempdir().unwrap();
        assert!(
            fetch_artifact(
                &f,
                &entry,
                &key.verifying_key(),
                dir.path(),
                "1.0.0",
                &mut |_, _| {}
            )
            .is_err()
        );
    }

    #[test]
    fn hostile_version_and_file_names_are_neutralised() {
        assert!(safe_version("../../etc").is_err());
        assert_eq!(file_name("https://x/../../a b.tar.gz?x=1"), "ab.tar.gz");
        assert_eq!(file_name("https://x/"), "Glyphdex.app.tar.gz");
    }
}
