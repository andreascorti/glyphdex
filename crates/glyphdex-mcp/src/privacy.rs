//! Folders agents must not read or write (Glyphdex Settings and
//! `--blocked-folder`). A path is blocked when it is a listed folder or
//! inside one: a prefix match on whole path segments, case sensitive like
//! the vault. `Private` blocks `Private/a.md` but not `Privately/a.md`.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Privacy {
    folders: Vec<String>,
}

fn clean(f: &str) -> String {
    f.trim().replace('\\', "/").trim_matches('/').to_string()
}

impl Privacy {
    /// Empty and duplicate entries are dropped.
    pub fn new(folders: impl IntoIterator<Item = String>) -> Self {
        let mut out: Vec<String> = Vec::new();
        for f in folders {
            let f = clean(&f);
            if !f.is_empty() && !out.contains(&f) {
                out.push(f);
            }
        }
        Self { folders: out }
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    /// True when `rel` (a note or folder path, vault relative) is a blocked
    /// folder or inside one.
    pub fn is_blocked(&self, rel: &str) -> bool {
        let rel = rel.trim_matches('/');
        self.folders.iter().any(|f| {
            rel == f
                || rel
                    .strip_prefix(f.as_str())
                    .is_some_and(|r| r.starts_with('/'))
        })
    }

    /// The error returned for a blocked path. It does not say whether the
    /// path exists.
    pub fn refusal(&self, rel: &str) -> String {
        format!(
            "`{rel}` is in a folder the user keeps private from agents; it cannot be read or changed"
        )
    }

    pub fn check(&self, rel: &str) -> Result<(), String> {
        if self.is_blocked(rel) {
            Err(self.refusal(rel))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_whole_segments_only_and_case_sensitively() {
        let p = Privacy::new(["Private/".to_string(), " /Work/HR ".into(), "".into()]);
        assert_eq!(p.folders(), ["Private", "Work/HR"]);
        for blocked in ["Private", "Private/a.md", "Private/x/y.md", "Work/HR/p.md"] {
            assert!(p.is_blocked(blocked), "{blocked}");
        }
        for open in [
            "Privately/a.md",
            "private/a.md",
            "Work/a.md",
            "Work/HRx/a.md",
            "x/Private/a.md",
            "",
        ] {
            assert!(!p.is_blocked(open), "{open}");
        }
        assert!(Privacy::default().check("Private/a.md").is_ok());
        assert!(p.check("Private/a.md").unwrap_err().contains("private"));
    }
}
