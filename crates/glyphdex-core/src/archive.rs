//! The archive: an ordinary folder at the dex root, `Archive`.
//!
//! Nothing special happens on disk, so links, backlinks, the graph, search,
//! tasks and related notes keep working for archived notes. The app shows the
//! folder as its own tree below the notes, and leaves archived notes out of
//! suggestions. An archived note keeps its original folder inside `Archive`
//! (`Area/Plan.md` becomes `Archive/Area/Plan.md`), so restoring puts it back.

/// Folder name of the archive, at the dex root.
pub const ARCHIVE_DIR: &str = "Archive";

/// Whether `rel` (a vault path) is the archive folder or lies inside it.
pub fn is_archived(rel: &str) -> bool {
    rel == ARCHIVE_DIR
        || rel
            .strip_prefix(ARCHIVE_DIR)
            .is_some_and(|r| r.starts_with('/'))
}

/// The folder an active note goes to when archived: `Archive` plus the folder
/// it is in now.
pub fn archive_folder(rel: &str) -> String {
    let folder = rel.rsplit_once('/').map_or("", |(d, _)| d);
    if folder.is_empty() {
        ARCHIVE_DIR.to_string()
    } else {
        format!("{ARCHIVE_DIR}/{folder}")
    }
}

/// The folder an archived note goes back to ("" for the dex root).
pub fn restore_folder(rel: &str) -> String {
    let folder = rel.rsplit_once('/').map_or("", |(d, _)| d);
    folder
        .strip_prefix(ARCHIVE_DIR)
        .map_or(folder, |r| r.trim_start_matches('/'))
        .to_string()
}

/// Where the folder `dir` goes when archived: `Archive/<dir>`.
pub fn archive_dir(dir: &str) -> String {
    format!("{ARCHIVE_DIR}/{dir}")
}

/// Where the archived folder `dir` goes back to; `None` for the archive
/// folder itself and for a folder that is not inside it.
pub fn restore_dir(dir: &str) -> Option<String> {
    let rest = dir.strip_prefix(ARCHIVE_DIR)?.strip_prefix('/')?;
    (!rest.is_empty()).then(|| rest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_root_archive_folder_counts() {
        assert!(is_archived("Archive"));
        assert!(is_archived("Archive/Plan.md"));
        assert!(is_archived("Archive/Area/Plan.md"));
        assert!(!is_archived("Archived/Plan.md"));
        assert!(!is_archived("Area/Archive/Plan.md"));
        assert!(!is_archived("Archive.md"));
    }

    #[test]
    fn folders_go_in_and_out_under_their_own_name() {
        assert_eq!(archive_dir("Area/Sub"), "Archive/Area/Sub");
        assert_eq!(restore_dir("Archive/Area/Sub").as_deref(), Some("Area/Sub"));
        assert_eq!(restore_dir("Archive"), None);
        assert_eq!(restore_dir("Area"), None);
        assert_eq!(restore_dir("Archived/Area"), None);
    }

    #[test]
    fn archiving_keeps_the_folder_and_restoring_undoes_it() {
        assert_eq!(archive_folder("Plan.md"), "Archive");
        assert_eq!(archive_folder("Area/Sub/Plan.md"), "Archive/Area/Sub");
        assert_eq!(restore_folder("Archive/Plan.md"), "");
        assert_eq!(restore_folder("Archive/Area/Sub/Plan.md"), "Area/Sub");
        for rel in ["Plan.md", "Area/Plan.md", "A/B/C.md"] {
            let a = format!(
                "{}/{}",
                archive_folder(rel),
                rel.rsplit('/').next().unwrap()
            );
            assert!(is_archived(&a));
            assert_eq!(
                restore_folder(&a),
                rel.rsplit_once('/').map_or("", |(d, _)| d)
            );
        }
    }
}
