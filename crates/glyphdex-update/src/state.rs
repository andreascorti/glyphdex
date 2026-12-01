//! The update state the app writes for other processes (the menu bar helper).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::FailureKind;

/// `state` is one of `idle`, `checking`, `up_to_date`, `available`,
/// `downloading`, `ready`, `installing`, `manual`, `failed` (the offered
/// version could not be installed), `errored` (a check failed).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StateFile {
    pub state: String,
    /// The offered version, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Download progress, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// For `failed`: a `FailureKind` word (`corrupt`, `signature`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Seconds since the Unix epoch of the last finished check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<u64>,
}

/// "just now", "12 minutes ago", "3 hours ago", "2 days ago".
pub fn ago(now: u64, then: u64) -> String {
    let secs = now.saturating_sub(then);
    let (n, unit) = match secs {
        0..=59 => return "just now".to_string(),
        60..=3599 => (secs / 60, "minute"),
        3600..=86399 => (secs / 3600, "hour"),
        _ => (secs / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// The one place that words the update state. The status bar chip, its
/// tooltip, About, Settings and the menu bar helper all read these, so the
/// wording cannot drift apart.
impl StateFile {
    /// The short text of the status bar chip and whether it calls for action
    /// (restart). `None` when the chip is hidden.
    pub fn chip(&self) -> Option<(String, bool)> {
        let quiet = |s: &str| Some((s.to_string(), false));
        match self.state.as_str() {
            "available" | "manual" => quiet("Update available"),
            "downloading" => quiet(&format!("Downloading update {}%", self.percent())),
            "installing" => quiet("Installing update\u{2026}"),
            "ready" => Some(("Restart to update".to_string(), true)),
            "failed" => quiet("Update failed"),
            _ => None,
        }
    }

    /// The chip shows a failure (error look).
    pub fn is_failed(&self) -> bool {
        self.state == "failed"
    }

    /// The failure kind of a `failed` state.
    pub fn failure(&self) -> FailureKind {
        FailureKind::parse(self.kind.as_deref().unwrap_or_default())
    }

    fn percent(&self) -> u32 {
        (self.progress.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0).round() as u32
    }

    /// The full line: chip tooltip, menu bar line, and the body of About and
    /// Settings. `None` when there is nothing to say yet (never checked).
    pub fn headline(&self, now: u64) -> Option<String> {
        let v = self.version.as_deref().unwrap_or("");
        match self.state.as_str() {
            "available" => Some(format!("Update available: {v}")),
            "downloading" => Some(format!("Downloading update {v}: {}%", self.percent())),
            "ready" => Some(format!("Update {v} ready: restart Glyphdex")),
            "installing" => Some("Installing update\u{2026}".to_string()),
            "manual" => Some(format!("Update {v}: install it by hand")),
            "failed" => Some(self.failure().message(v)),
            "checking" => Some("Checking for updates\u{2026}".to_string()),
            "errored" => Some(format!(
                "Last check failed: {}",
                self.error.as_deref().unwrap_or("unknown error")
            )),
            "up_to_date" | "idle" => match self.last_check {
                Some(t) if self.state == "up_to_date" => {
                    Some(format!("Up to date, checked {}", ago(now, t)))
                }
                Some(t) => Some(format!("Checked {}", ago(now, t))),
                None if self.state == "up_to_date" => Some("Up to date".to_string()),
                None => None,
            },
            _ => None,
        }
    }

    /// The line of About and Settings: the version, then the headline.
    pub fn detail(&self, current: &str, enabled: bool, now: u64) -> String {
        if !enabled {
            return format!(
                "Version {current}. Updates work in the installed app, not in this build."
            );
        }
        let h = self
            .headline(now)
            .unwrap_or_else(|| "Not checked yet".to_string());
        format!("Version {current}. {}.", h.trim_end_matches('.'))
    }
}

pub fn path(support_dir: &Path) -> PathBuf {
    support_dir.join("updates/state.json")
}

pub fn read(support_dir: &Path) -> StateFile {
    std::fs::read(path(support_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Atomic write (temp file, rename) so a reader never sees half a file.
pub fn write(support_dir: &Path, state: &StateFile) -> std::io::Result<()> {
    let p = path(support_dir);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
    std::fs::rename(tmp, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(state: &str, version: Option<&str>, progress: Option<f32>) -> StateFile {
        StateFile {
            state: state.into(),
            version: version.map(Into::into),
            progress,
            ..Default::default()
        }
    }

    #[test]
    fn each_state_has_its_wording() {
        let now = 10_000;
        let h = |s: &StateFile| s.headline(now).unwrap();
        assert_eq!(
            h(&st("available", Some("0.3.0"), None)),
            "Update available: 0.3.0"
        );
        assert_eq!(
            h(&st("downloading", Some("0.3.0"), Some(0.456))),
            "Downloading update 0.3.0: 46%"
        );
        assert_eq!(
            h(&st("ready", Some("0.3.0"), None)),
            "Update 0.3.0 ready: restart Glyphdex"
        );
        assert!(h(&st("installing", None, None)).starts_with("Installing"));
        assert!(h(&st("manual", Some("0.3.0"), None)).contains("by hand"));
        assert!(h(&st("checking", None, None)).starts_with("Checking"));
        let mut e = st("errored", None, None);
        e.error = Some("offline".into());
        assert_eq!(h(&e), "Last check failed: offline");
        let mut u = st("up_to_date", None, None);
        assert_eq!(h(&u), "Up to date");
        u.last_check = Some(now - 300);
        assert_eq!(h(&u), "Up to date, checked 5 minutes ago");
        assert_eq!(st("idle", None, None).headline(now), None);
        assert_eq!(st("unknown", None, None).headline(now), None);
        assert_eq!(
            st("idle", None, None).detail("0.1.0", true, now),
            "Version 0.1.0. Not checked yet."
        );
        assert!(
            st("idle", None, None)
                .detail("0.1.0", false, now)
                .contains("installed app")
        );
        assert!(
            st("downloading", None, Some(7.0))
                .headline(now)
                .unwrap()
                .ends_with("100%")
        );
    }

    #[test]
    fn chip_per_state() {
        assert_eq!(st("idle", None, None).chip(), None);
        assert_eq!(st("checking", None, None).chip(), None);
        assert_eq!(st("up_to_date", None, None).chip(), None);
        assert_eq!(st("errored", None, None).chip(), None);
        assert_eq!(
            st("available", Some("1"), None).chip(),
            Some(("Update available".to_string(), false))
        );
        assert_eq!(
            st("downloading", Some("1"), Some(0.25)).chip().unwrap().0,
            "Downloading update 25%"
        );
        assert!(st("ready", Some("1"), None).chip().unwrap().1);
    }

    #[test]
    fn failed_state_wording() {
        let mut f = st("failed", Some("0.9.0"), None);
        f.kind = Some("signature".into());
        f.error = Some("bad signature: x".into());
        assert_eq!(f.chip(), Some(("Update failed".to_string(), false)));
        assert!(f.is_failed());
        let h = f.headline(0).unwrap();
        assert_eq!(
            h,
            "Update 0.9.0 could not be installed: the download did not match its signature. Nothing was changed."
        );
        // The line of About and Settings has one full stop at the end.
        assert!(f.detail("0.1.0", true, 0).ends_with("changed."));
        assert!(!f.detail("0.1.0", true, 0).ends_with(".."));
        f.kind = None;
        assert!(f.headline(0).unwrap().contains("unexpected"));
    }

    #[test]
    fn ago_wording() {
        assert_eq!(ago(100, 100), "just now");
        assert_eq!(ago(1000, 700), "5 minutes ago");
        assert_eq!(ago(10_000, 10_000 - 3600), "1 hour ago");
        assert_eq!(ago(1_000_000, 1_000_000 - 3 * 86_400), "3 days ago");
        assert_eq!(ago(5, 10), "just now");
    }

    #[test]
    fn round_trip_and_missing_file() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(read(t.path()), StateFile::default());
        let s = StateFile {
            state: "downloading".into(),
            version: Some("0.3.0".into()),
            progress: Some(0.5),
            error: None,
            kind: None,
            last_check: Some(1_800_000_000),
        };
        write(t.path(), &s).unwrap();
        assert_eq!(read(t.path()), s);
    }

    #[test]
    fn unknown_or_broken_content_reads_as_default() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("updates")).unwrap();
        std::fs::write(path(t.path()), "not json").unwrap();
        assert_eq!(read(t.path()), StateFile::default());
    }
}
