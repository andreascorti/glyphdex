//! Editing session for one open note: dirty tracking, autosave and the
//! conflict rule (R1, R2). Pure logic with no UI types, so it is unit tested.
//!
//! Safety rules, in order of importance:
//! - never write when the file on disk no longer matches what this session
//!   last read or wrote (an external edit would be clobbered): `Conflict`;
//! - never write when nothing changed;
//! - writes are atomic (temp file then rename, done by `Vault::write_atomic`).

use glyphdex_core::Vault;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    /// Text equals what is on disk.
    Clean,
    /// Edited, not yet written.
    Dirty,
    /// The last save succeeded.
    Saved,
    /// The file changed on disk behind our back; we refused to overwrite it.
    Conflict,
    /// The write failed.
    Failed(String),
    /// A note with no file (the demo note): edits live in memory only.
    Unsaved,
}

impl SaveState {
    pub fn label(&self) -> String {
        match self {
            SaveState::Clean => String::new(),
            SaveState::Dirty => "Editing…".into(),
            SaveState::Saved => "Saved".into(),
            SaveState::Conflict => "Changed on disk, not saved".into(),
            SaveState::Failed(e) => format!("Save failed: {e}"),
            SaveState::Unsaved => "Demo note, not saved".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Session {
    /// Vault-relative path, `None` for the in-memory demo note.
    pub rel: Option<String>,
    /// Current text (what the editor holds).
    pub text: String,
    /// Last text known to be on disk.
    disk: String,
    pub state: SaveState,
}

impl Session {
    pub fn open(rel: Option<String>, text: String) -> Self {
        Self {
            state: if rel.is_some() {
                SaveState::Clean
            } else {
                SaveState::Unsaved
            },
            rel,
            disk: text.clone(),
            text,
        }
    }

    /// Adopt the editor's text as the baseline without marking it edited. Used
    /// right after loading, when the editor may normalize line endings.
    pub fn rebase(&mut self, editor_text: &str) {
        self.text = editor_text.to_string();
    }

    /// The editor content changed. Returns true when this was a real change.
    pub fn set_text(&mut self, text: &str) -> bool {
        if text == self.text {
            return false;
        }
        self.text = text.to_string();
        self.state = if self.rel.is_some() {
            SaveState::Dirty
        } else {
            SaveState::Unsaved
        };
        true
    }

    pub fn needs_save(&self) -> bool {
        self.rel.is_some() && self.text != self.disk
    }

    /// The text last read from or written to disk by this session.
    pub fn disk_text(&self) -> &str {
        &self.disk
    }

    /// Write the note if it changed and the file on disk is still ours.
    pub fn save(&mut self, vault: Option<&Vault>) -> &SaveState {
        let (Some(rel), Some(vault)) = (self.rel.clone(), vault) else {
            return &self.state;
        };
        if !self.needs_save() {
            if self.state == SaveState::Dirty {
                self.state = SaveState::Clean;
            }
            return &self.state;
        }
        match vault.read(&rel) {
            Ok(on_disk) if on_disk != self.disk => {
                self.state = SaveState::Conflict;
            }
            Err(e) => {
                self.state = SaveState::Failed(e.to_string());
            }
            Ok(_) => match vault.write_atomic(&rel, &self.text) {
                Ok(()) => {
                    self.disk = self.text.clone();
                    self.state = SaveState::Saved;
                }
                Err(e) => self.state = SaveState::Failed(e.to_string()),
            },
        }
        &self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn temp_vault(name: &str) -> (PathBuf, Vault) {
        let dir = std::env::temp_dir().join(format!(
            "glyphdex-session-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).expect("create temp vault");
        fs::write(dir.join("a.md"), "one\n").expect("seed note");
        let vault = Vault::open(&dir).expect("open vault");
        (dir, vault)
    }

    #[test]
    fn edit_then_save_writes_the_file_atomically() {
        let (dir, vault) = temp_vault("save");
        let mut s = Session::open(Some("a.md".into()), "one\n".into());
        assert!(s.set_text("one\ntwo\n"));
        assert_eq!(s.state, SaveState::Dirty);
        assert_eq!(s.save(Some(&vault)), &SaveState::Saved);
        assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), "one\ntwo\n");
        assert!(!s.needs_save());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn external_change_is_never_overwritten() {
        let (dir, vault) = temp_vault("conflict");
        let mut s = Session::open(Some("a.md".into()), "one\n".into());
        fs::write(dir.join("a.md"), "edited elsewhere\n").unwrap();
        s.set_text("mine\n");
        assert_eq!(s.save(Some(&vault)), &SaveState::Conflict);
        assert_eq!(
            fs::read_to_string(dir.join("a.md")).unwrap(),
            "edited elsewhere\n",
            "the external edit must survive"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unchanged_text_never_touches_the_disk() {
        let (dir, vault) = temp_vault("noop");
        let mut s = Session::open(Some("a.md".into()), "one\n".into());
        assert!(!s.set_text("one\n"));
        let before = fs::metadata(dir.join("a.md")).unwrap().modified().unwrap();
        assert_eq!(s.save(Some(&vault)), &SaveState::Clean);
        let after = fs::metadata(dir.join("a.md")).unwrap().modified().unwrap();
        assert_eq!(before, after);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rebase_absorbs_editor_normalization_without_dirtying() {
        let mut s = Session::open(Some("a.md".into()), "a\r\nb\r\n".into());
        s.rebase("a\nb\n");
        assert_eq!(s.state, SaveState::Clean);
        assert!(
            s.needs_save(),
            "text differs from disk, but only a real edit saves"
        );
        assert!(!s.set_text("a\nb\n"), "no event, no change");
    }

    #[test]
    fn demo_note_is_never_saved() {
        let mut s = Session::open(None, "demo".into());
        s.set_text("changed");
        assert_eq!(s.state, SaveState::Unsaved);
        assert_eq!(s.save(None), &SaveState::Unsaved);
    }
}
