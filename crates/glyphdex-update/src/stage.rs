//! Unpacking a verified artifact into the staging folder.

use std::fs::File;
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;

use crate::error::{Error, Result};

/// The bundle every artifact must contain at its top level.
pub const APP_NAME: &str = "Glyphdex.app";

/// Unpacks `archive` into `<staging_dir>/<version>/` and returns the path of
/// the `Glyphdex.app` inside. The previous contents of the staging folder are
/// removed first. Entries that would leave the folder (absolute paths, `..`,
/// links pointing outside) make the whole unpack fail.
pub fn stage(archive: &Path, staging_dir: &Path, version: &str) -> Result<PathBuf> {
    if version.is_empty() || version.contains(['/', '\\']) || version.starts_with('.') {
        return Err(Error::Archive(format!("unusable version '{version}'")));
    }
    let _ = std::fs::remove_dir_all(staging_dir);
    let dest = staging_dir.join(version);
    std::fs::create_dir_all(&dest)?;
    match unpack(archive, &dest) {
        Ok(()) => {}
        Err(e) => {
            let _ = std::fs::remove_dir_all(staging_dir);
            return Err(e);
        }
    }
    let app = dest.join(APP_NAME);
    let binary_dir = app.join("Contents");
    if !binary_dir.is_dir() {
        let _ = std::fs::remove_dir_all(staging_dir);
        return Err(Error::Archive(format!("the archive has no {APP_NAME}")));
    }
    Ok(app)
}

fn unpack(archive: &Path, dest: &Path) -> Result<()> {
    let gz = GzDecoder::new(File::open(archive)?);
    let mut tar = tar::Archive::new(gz);
    tar.set_preserve_permissions(true);
    tar.set_unpack_xattrs(false);
    for entry in tar.entries().map_err(|e| Error::Archive(e.to_string()))? {
        let mut entry = entry.map_err(|e| Error::Archive(e.to_string()))?;
        let path = entry
            .path()
            .map_err(|e| Error::Archive(e.to_string()))?
            .into_owned();
        check_path(&path)?;
        // Only the bundle may be unpacked, so stray top level files are refused.
        match path.components().next() {
            Some(Component::Normal(first)) if first == APP_NAME => {}
            _ => {
                return Err(Error::Archive(format!(
                    "unexpected entry {}",
                    path.display()
                )));
            }
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() || kind.is_hard_link() {
            let target = entry
                .link_name()
                .map_err(|e| Error::Archive(e.to_string()))?
                .ok_or_else(|| Error::Archive("link without target".into()))?
                .into_owned();
            check_link(&path, &target, kind.is_hard_link())?;
        } else if !(kind.is_file() || kind.is_dir()) {
            return Err(Error::Archive(format!(
                "unsupported entry type for {}",
                path.display()
            )));
        }
        // unpack_in refuses anything that would land outside `dest`.
        if !entry
            .unpack_in(dest)
            .map_err(|e| Error::Archive(e.to_string()))?
        {
            return Err(Error::Archive(format!("unsafe entry {}", path.display())));
        }
    }
    Ok(())
}

fn check_path(path: &Path) -> Result<()> {
    for c in path.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => return Err(Error::Archive(format!("unsafe path {}", path.display()))),
        }
    }
    Ok(())
}

/// A symlink may point inside the bundle only: relative, and never above the
/// bundle root once resolved from the link's own folder.
fn check_link(path: &Path, target: &Path, hard: bool) -> Result<()> {
    if hard {
        return check_path(target);
    }
    if target.is_absolute() {
        return Err(Error::Archive(format!(
            "absolute link in {}",
            path.display()
        )));
    }
    // Depth of the link's folder below the bundle root (Glyphdex.app = 0 levels up allowed past it).
    let mut depth: i64 = path.components().count() as i64 - 2;
    for c in target.components() {
        match c {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => return Err(Error::Archive(format!("unsafe link in {}", path.display()))),
        }
        if depth < 0 {
            return Err(Error::Archive(format!(
                "link escapes the bundle: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    /// Builds a `.app.tar.gz` with the given (path, contents) files.
    pub fn make_archive(path: &Path, files: &[(&str, &[u8], u32)]) {
        let gz = GzEncoder::new(File::create(path).unwrap(), Compression::fast());
        let mut b = tar::Builder::new(gz);
        for (name, data, mode) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(*mode);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            b.append_data(&mut h, name, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap();
    }

    pub fn bundle_files() -> Vec<(&'static str, &'static [u8], u32)> {
        vec![
            ("Glyphdex.app/Contents/Info.plist", b"<plist/>", 0o644),
            (
                "Glyphdex.app/Contents/MacOS/glyphdex",
                b"#!/bin/sh\necho hi\n",
                0o755,
            ),
            (
                "Glyphdex.app/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar",
                b"x",
                0o755,
            ),
        ]
    }

    #[test]
    fn unpacks_the_bundle_with_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.tar.gz");
        make_archive(&archive, &bundle_files());
        let app = stage(&archive, &dir.path().join("staging"), "0.2.0").unwrap();
        assert!(app.ends_with("staging/0.2.0/Glyphdex.app"));
        let bin = app.join("Contents/MacOS/glyphdex");
        assert_eq!(
            std::fs::metadata(&bin).unwrap().permissions().mode() & 0o111,
            0o111
        );
        assert!(
            app.join("Contents/Helpers/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar")
                .exists()
        );
    }

    #[test]
    fn previous_staging_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.tar.gz");
        make_archive(&archive, &bundle_files());
        let staging = dir.path().join("staging");
        std::fs::create_dir_all(staging.join("0.1.0")).unwrap();
        stage(&archive, &staging, "0.2.0").unwrap();
        assert!(!staging.join("0.1.0").exists());
    }

    #[test]
    fn rejects_traversal_and_stray_entries() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../evil", "/abs/evil", "Other.app/Contents/x", "stray.txt"] {
            let archive = dir.path().join("bad.tar.gz");
            // The tar builder refuses ".." itself, so write the raw name.
            let gz = GzEncoder::new(File::create(&archive).unwrap(), Compression::fast());
            let mut b = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(1);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            let raw = h.as_old_mut();
            raw.name[..bad.len()].copy_from_slice(bad.as_bytes());
            h.set_cksum();
            b.append(&h, &b"x"[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
            let r = stage(&archive, &dir.path().join("staging"), "1.0.0");
            assert!(r.is_err(), "{bad} should be refused");
        }
        assert!(!dir.path().join("evil").exists());
    }

    #[test]
    fn rejects_links_that_escape() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("l.tar.gz");
        let gz = GzEncoder::new(File::create(&archive).unwrap(), Compression::fast());
        let mut b = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.set_size(0);
        h.set_mode(0o755);
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_cksum();
        b.append_link(&mut h, "Glyphdex.app/Contents/link", "../../../etc/passwd")
            .unwrap();
        b.into_inner().unwrap().finish().unwrap();
        assert!(stage(&archive, &dir.path().join("s"), "1.0.0").is_err());
    }

    #[test]
    fn link_checks() {
        let p = Path::new("Glyphdex.app/Contents/Frameworks/x");
        assert!(check_link(p, Path::new("../MacOS/glyphdex"), false).is_ok());
        assert!(check_link(p, Path::new("../../../x"), false).is_err());
        assert!(check_link(p, Path::new("/etc/passwd"), false).is_err());
    }

    #[test]
    fn archive_without_the_app_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.tar.gz");
        make_archive(&archive, &[("Glyphdex.app/readme", b"x", 0o644)]);
        assert!(stage(&archive, &dir.path().join("s"), "1.0.0").is_err());
    }
}
