//! Folders and the download-then-stage step shared by the app and the tests.

use std::path::{Path, PathBuf};

use crate::check::Release;
use crate::download::fetch_artifact;
use crate::error::Result;
use crate::fetch::Fetcher;
use crate::stage::stage;

/// The bundle identifier, which names the update folders (ADR 0015).
pub const BUNDLE_ID: &str = "dev.glyphdex.app";

/// Where updates live on disk.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `~/Library/Application Support/<bundle-id>`: staging, the state file, the
    /// install log and the helper copy.
    pub support: PathBuf,
    /// `~/Library/Caches/<bundle-id>/updates`: the downloaded archives.
    pub downloads: PathBuf,
}

impl Dirs {
    pub fn for_home(home: &Path) -> Dirs {
        Dirs {
            support: home.join("Library/Application Support").join(BUNDLE_ID),
            downloads: home.join("Library/Caches").join(BUNDLE_ID).join("updates"),
        }
    }

    pub fn from_env() -> Option<Dirs> {
        std::env::var_os("HOME").map(|h| Dirs::for_home(Path::new(&h)))
    }

    /// Unpacked apps wait here, on the same volume as the install location.
    pub fn staging(&self) -> PathBuf {
        self.support.join("staging")
    }

    /// Deletes downloads of versions that are not newer than the running one.
    pub fn clean_old_downloads(&self, current_version: &str) {
        let Ok(entries) = std::fs::read_dir(&self.downloads) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !crate::version::is_newer(&name, current_version).unwrap_or(false) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// A verified, unpacked update ready to be swapped in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    pub version: String,
    /// The unpacked `Glyphdex.app` in the staging folder.
    pub app: PathBuf,
    /// The verified archive in the cache (revealed in Finder by the manual fallback).
    pub archive: PathBuf,
}

/// Downloads the release, verifies size, hash and signature, and unpacks it.
pub fn download_and_stage(
    fetcher: &dyn Fetcher,
    release: &Release,
    dirs: &Dirs,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Staged> {
    let key = release.key()?;
    let archive = fetch_artifact(
        fetcher,
        &release.entry,
        &key,
        &dirs.downloads,
        &release.version,
        progress,
    )?;
    let app = stage(&archive, &dirs.staging(), &release.version)?;
    Ok(Staged {
        version: release.version.clone(),
        app,
        archive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_follow_the_bundle_id() {
        let d = Dirs::for_home(Path::new("/Users/a"));
        assert_eq!(
            d.support,
            Path::new("/Users/a/Library/Application Support/dev.glyphdex.app")
        );
        assert_eq!(
            d.downloads,
            Path::new("/Users/a/Library/Caches/dev.glyphdex.app/updates")
        );
        assert_eq!(d.staging(), d.support.join("staging"));
    }

    #[test]
    fn old_downloads_are_cleaned_but_newer_ones_stay() {
        let t = tempfile::tempdir().unwrap();
        let d = Dirs {
            support: t.path().join("s"),
            downloads: t.path().join("d"),
        };
        for v in ["0.1.0", "0.2.0", "0.3.0"] {
            std::fs::create_dir_all(d.downloads.join(v)).unwrap();
        }
        d.clean_old_downloads("0.2.0");
        assert!(!d.downloads.join("0.1.0").exists());
        assert!(!d.downloads.join("0.2.0").exists());
        assert!(d.downloads.join("0.3.0").exists());
    }
}
