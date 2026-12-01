//! The in-app update service (ADR 0015): one app wide entity that checks for a
//! new version, downloads and verifies it, and hands it to the installer. The
//! windows only show its state (status bar chip, dialog, Settings).
//!
//! The steps themselves live in `glyphdex-update`; this file is the state
//! machine around them and the pure helpers the UI uses.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glyphdex_core::config::Config;
use glyphdex_update::check::{CheckOutcome, CheckParams, Release, check};
use glyphdex_update::flow::{Dirs, Staged, download_and_stage};
use glyphdex_update::install::{self, InstallPlan, InstallResult};
use glyphdex_update::state::{self, StateFile};
use glyphdex_update::{FailureKind, VerifyingKey};
use gpui_kit::*;

/// How often the background check runs.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const PROGRESS_POLL: Duration = Duration::from_millis(150);

/// Where an update stands. Follows Zed's states, plus `Available` (found, not
/// downloaded) and `Manual` (cannot be installed in place).
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        done: u64,
        total: u64,
    },
    ReadyToRestart(Staged),
    Installing,
    /// Downloaded, but the app is not where it can be swapped: the release page
    /// is open and the download revealed.
    Manual {
        version: String,
        reason: String,
    },
    Errored(String),
    /// The offered version could not be downloaded or installed. The release
    /// stays known, so Try again works.
    Failed {
        release: Release,
        kind: FailureKind,
        /// The technical text, for the Details line.
        detail: String,
    },
}

/// What the update dialog says for a state, shared by every surface that shows
/// an update (the dialog and About): title, text, release notes, date, version.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub title: String,
    pub body: String,
    pub notes: Vec<NoteBlock>,
    pub date: Option<String>,
    pub version: Option<String>,
    /// The technical detail of a failure, for a Details line.
    pub detail: Option<String>,
}

/// The settings the service follows (a copy of the config keys).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prefs {
    pub check: bool,
    pub auto_download: bool,
    pub skipped: Option<String>,
    pub notify: bool,
}

impl Prefs {
    pub fn from_config(c: &Config) -> Prefs {
        Prefs {
            check: c.update_check,
            auto_download: c.update_auto_download,
            skipped: c.update_skipped_version.clone(),
            notify: c.update_notify,
        }
    }
}

/// What the status bar chip says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    /// The chip is a call to act (restart) rather than a quiet hint.
    pub urgent: bool,
    /// The update failed: the chip gets the error look.
    pub error: bool,
}

impl Status {
    /// The chip for this state, `None` when there is nothing to show.
    pub fn chip(&self) -> Option<Chip> {
        let file = self.to_state_file(None);
        let (label, urgent) = file.chip()?;
        Some(Chip {
            label,
            urgent,
            error: file.is_failed(),
        })
    }

    /// The full line (chip tooltip, About, Settings, menu bar), from the
    /// shared wording in `glyphdex-update`.
    pub fn headline(&self, last_check: Option<u64>) -> Option<String> {
        self.to_state_file(last_check).headline(now_secs())
    }

    /// "Version x. ..." for About and Settings.
    pub fn detail(&self, last_check: Option<u64>, current: &str, enabled: bool) -> String {
        self.to_state_file(last_check)
            .detail(current, enabled, now_secs())
    }

    /// The panel of the update dialog, `None` when no update is in play.
    pub fn panel(&self, current: &str) -> Option<Panel> {
        let panel = |title: String, body: String, notes, date, version| {
            Some(Panel {
                title,
                body,
                notes,
                date,
                version,
                detail: None,
            })
        };
        match self {
            Status::Available(r) => panel(
                format!("Glyphdex {} is available", r.version),
                format!("You have {current}. It downloads, checks the signature and restarts."),
                parse_notes(&r.notes),
                release_date(r.pub_date.as_deref()),
                Some(r.version.clone()),
            ),
            Status::Downloading {
                release,
                done,
                total,
            } => panel(
                format!("Downloading Glyphdex {}", release.version),
                format!(
                    "{}% downloaded. Glyphdex restarts when it is ready.",
                    percent(*done, *total)
                ),
                parse_notes(&release.notes),
                release_date(release.pub_date.as_deref()),
                Some(release.version.clone()),
            ),
            Status::ReadyToRestart(staged) => panel(
                format!("Glyphdex {} is ready", staged.version),
                "Restart to finish the update. Your notes are saved first.".to_string(),
                Vec::new(),
                None,
                Some(staged.version.clone()),
            ),
            Status::Installing => panel(
                "Restarting Glyphdex".to_string(),
                "The update is being installed.".to_string(),
                Vec::new(),
                None,
                None,
            ),
            Status::Manual { version, reason } => panel(
                format!("Glyphdex {version} needs a manual install"),
                format!(
                    "{reason}. The release page is open and the download is shown in Finder: replace Glyphdex.app with the new one."
                ),
                Vec::new(),
                None,
                None,
            ),
            Status::Failed {
                release,
                kind,
                detail,
            } => Some(Panel {
                title: format!("Glyphdex {} was not installed", release.version),
                body: kind.message(&release.version),
                notes: parse_notes(&release.notes),
                date: release_date(release.pub_date.as_deref()),
                version: Some(release.version.clone()),
                detail: Some(detail.clone()),
            }),
            _ => None,
        }
    }

    /// The version on offer, when there is one.
    pub fn version(&self) -> Option<&str> {
        match self {
            Status::Available(r)
            | Status::Downloading { release: r, .. }
            | Status::Failed { release: r, .. } => Some(&r.version),
            Status::ReadyToRestart(s) => Some(&s.version),
            Status::Manual { version, .. } => Some(version),
            _ => None,
        }
    }

    /// The file other processes read (the menu bar helper).
    pub fn to_state_file(&self, last_check: Option<u64>) -> StateFile {
        let (state, progress, error) = match self {
            Status::Failed { detail, .. } => ("failed", None, Some(detail.clone())),
            Status::Idle => ("idle", None, None),
            Status::Checking => ("checking", None, None),
            Status::UpToDate => ("up_to_date", None, None),
            Status::Available(_) => ("available", None, None),
            Status::Downloading { done, total, .. } => (
                "downloading",
                Some(*done as f32 / (*total).max(1) as f32),
                None,
            ),
            Status::ReadyToRestart(_) => ("ready", None, None),
            Status::Installing => ("installing", None, None),
            Status::Manual { .. } => ("manual", None, None),
            Status::Errored(e) => ("errored", None, Some(e.clone())),
        };
        StateFile {
            state: state.to_string(),
            version: self.version().map(str::to_string),
            progress,
            error,
            kind: match self {
                Status::Failed { kind, .. } => Some(kind.as_str().to_string()),
                _ => None,
            },
            last_check,
        }
    }
}

/// The failed status for a download error: a human kind, the raw text kept.
pub fn failed(release: Release, e: &glyphdex_update::Error) -> Status {
    Status::Failed {
        release,
        kind: e.failure_kind(),
        detail: e.to_string(),
    }
}

/// "1 December 2026" from an RFC 3339 timestamp or a plain `YYYY-MM-DD`. Text
/// that is neither stays as published.
pub fn release_date(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    let day = chrono::DateTime::parse_from_rfc3339(raw)
        .map(|d| d.date_naive())
        .or_else(|_| chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d"));
    Some(match day {
        Ok(d) => d.format("%-d %B %Y").to_string(),
        Err(_) => raw.to_string(),
    })
}

pub fn percent(done: u64, total: u64) -> u64 {
    (done.saturating_mul(100) / total.max(1)).min(100)
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A line of release notes with its inline marks, as byte ranges of `text`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rich {
    pub text: String,
    pub bold: Vec<std::ops::Range<usize>>,
    pub code: Vec<std::ops::Range<usize>>,
}

/// One block of release notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteBlock {
    /// Level 1 to 3 (deeper levels count as 3).
    Heading(u8, Rich),
    Bullet(Rich),
    Paragraph(Rich),
}

#[cfg(test)]
impl NoteBlock {
    /// The text without marks.
    pub fn text(&self) -> &str {
        match self {
            NoteBlock::Heading(_, r) | NoteBlock::Bullet(r) | NoteBlock::Paragraph(r) => &r.text,
        }
    }
}

/// `**bold**` and `` `code` `` within one line. A marker without its closing
/// partner stays as written. Nothing else is interpreted, so HTML and links
/// show as plain text.
fn inline(line: &str) -> Rich {
    let mut out = Rich::default();
    let mut rest = line;
    while !rest.is_empty() {
        let (marker, is_bold) = if rest.starts_with("**") {
            ("**", true)
        } else if rest.starts_with('`') {
            ("`", false)
        } else {
            let mut chars = rest.chars();
            if let Some(c) = chars.next() {
                out.text.push(c);
            }
            rest = chars.as_str();
            continue;
        };
        let after = &rest[marker.len()..];
        match after.find(marker).filter(|&end| end > 0) {
            Some(end) => {
                let start = out.text.len();
                out.text.push_str(&after[..end]);
                let range = start..out.text.len();
                if is_bold {
                    out.bold.push(range);
                } else {
                    out.code.push(range);
                }
                rest = &after[end + marker.len()..];
            }
            None => {
                out.text.push_str(marker);
                rest = after;
            }
        }
    }
    out
}

/// The release notes as blocks for the dialog: headings (`#` to `###`),
/// bullets (`-` or `*`), and plain paragraphs. Blank lines are dropped.
pub fn parse_notes(notes: &str) -> Vec<NoteBlock> {
    notes
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let hashes = l.chars().take_while(|&c| c == '#').count();
            if (1..=6).contains(&hashes) && l[hashes..].starts_with(' ') {
                return NoteBlock::Heading(hashes.min(3) as u8, inline(l[hashes..].trim()));
            }
            match l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
                Some(rest) => NoteBlock::Bullet(inline(rest.trim())),
                None => NoteBlock::Paragraph(inline(l)),
            }
        })
        .collect()
}

/// The app wide service. Held as a global entity, so it survives the window
/// being rebuilt when the dex changes.
pub struct UpdateService {
    pub status: Status,
    pub prefs: Prefs,
    pub last_check: Option<u64>,
    /// The running version.
    pub current: String,
    /// False when not running from an installed app (`cargo run`).
    pub enabled: bool,
    /// The dialog of the status bar chip is open.
    pub dialog_open: bool,
    /// The dialog asked to install: do it as soon as the download is staged.
    install_when_ready: bool,
    /// Set when the app should quit so the installer can swap it.
    pub quit_requested: bool,
    /// What the last install attempt did, shown once at the next start.
    pub last_install: Option<InstallResult>,
    etag: Option<String>,
    notified: Option<String>,
    dirs: Option<Dirs>,
    manifest_url: String,
    trusted: Vec<VerifyingKey>,
    task: Option<Task<()>>,
    loop_task: Option<Task<()>>,
}

pub struct GlobalUpdates(pub Entity<UpdateService>);

impl Global for GlobalUpdates {}

impl UpdateService {
    pub fn new(config: &Config) -> UpdateService {
        Self::with_dirs(config, Dirs::from_env())
    }

    /// `new` with the folders given, so tests never touch the real home.
    pub fn with_dirs(config: &Config, dirs: Option<Dirs>) -> UpdateService {
        let exe = std::env::current_exe().ok();
        let bundled = exe.as_deref().and_then(install::running_bundle).is_some();
        let (manifest_url, trusted, forced) = endpoints();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let mut last_install = None;
        if let Some(d) = &dirs {
            // This start proves the new version runs (a waiting installer looks for it).
            install::mark_started(&d.support, &current);
            last_install = install::take_result(&d.support);
            d.clean_old_downloads(&current);
        }
        UpdateService {
            status: Status::Idle,
            prefs: Prefs::from_config(config),
            last_check: dirs
                .as_ref()
                .and_then(|d| state::read(&d.support).last_check),
            current,
            enabled: dirs.is_some() && (bundled || forced),
            dialog_open: false,
            install_when_ready: false,
            quit_requested: false,
            last_install,
            etag: None,
            notified: None,
            dirs,
            manifest_url,
            trusted,
            task: None,
            loop_task: None,
        }
    }

    /// Starts the check on launch and every 24 hours after.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        self.loop_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let alive = this
                    .update(cx, |s, cx| {
                        if s.prefs.check {
                            s.begin_check(false, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
                cx.background_executor().timer(CHECK_INTERVAL).await;
            }
        }));
    }

    pub fn set_prefs(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        self.prefs = prefs;
        cx.notify();
    }

    fn busy(&self) -> bool {
        matches!(
            self.status,
            Status::Checking | Status::Downloading { .. } | Status::Installing
        )
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        self.status = status;
        if let Some(d) = &self.dirs {
            let _ = state::write(&d.support, &self.status.to_state_file(self.last_check));
        }
        cx.notify();
    }

    /// Check now. `manual` (the Check now button) also offers a skipped version
    /// and reports a failure.
    pub fn begin_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if !self.enabled {
            if manual {
                self.set_status(
                    Status::Errored("Updates work in the installed app only".into()),
                    cx,
                );
            }
            return;
        }
        let previous = self.status.clone();
        self.set_status(Status::Checking, cx);
        let (url, current, trusted, etag) = (
            self.manifest_url.clone(),
            self.current.clone(),
            self.trusted.clone(),
            self.etag.clone(),
        );
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    check(
                        &glyphdex_update::CurlFetcher::default(),
                        &CheckParams {
                            manifest_url: &url,
                            current_version: &current,
                            platform: &glyphdex_update::manifest::platform_key(),
                            trusted: &trusted,
                            etag: etag.as_deref(),
                        },
                    )
                })
                .await;
            this.update(cx, |s, cx| s.finish_check(result, previous, manual, cx))
                .ok();
        }));
    }

    fn finish_check(
        &mut self,
        result: glyphdex_update::Result<CheckOutcome>,
        previous: Status,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        let next = match result {
            Ok(CheckOutcome::NotModified) => match previous {
                Status::Checking | Status::Idle => Status::UpToDate,
                other => other,
            },
            Ok(CheckOutcome::UpToDate { etag }) => {
                self.etag = etag;
                Status::UpToDate
            }
            Ok(CheckOutcome::Available { release, etag }) => {
                self.etag = etag;
                if !manual && self.prefs.skipped.as_deref() == Some(release.version.as_str()) {
                    Status::UpToDate
                } else {
                    Status::Available(*release)
                }
            }
            // A release published without a signature is ignored (ADR 0015).
            Err(e) if e.is_unsigned() => Status::UpToDate,
            Err(e) => {
                eprintln!("glyphdex: update check failed: {e}");
                Status::Errored(e.to_string())
            }
        };
        self.last_check = Some(now_secs());
        if let Status::Available(release) = &next {
            self.notify_once(release);
        }
        let auto = matches!(next, Status::Available(_)) && self.prefs.auto_download;
        self.set_status(next, cx);
        if auto {
            self.begin_download(false, cx);
        }
    }

    /// A macOS notification, once per version, only when switched on.
    fn notify_once(&mut self, release: &Release) {
        if !self.prefs.notify || self.notified.as_deref() == Some(release.version.as_str()) {
            return;
        }
        // The version came out of a signed manifest, but keep it to plain
        // characters before it goes into a script.
        if !release
            .version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        {
            return;
        }
        self.notified = Some(release.version.clone());
        let script = format!(
            "display notification \"Glyphdex {} is available\" with title \"Glyphdex\"",
            release.version
        );
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .spawn();
    }

    /// The user chose Install and restart (or Restart now).
    pub fn install_requested(&mut self, cx: &mut Context<Self>) {
        match self.status {
            Status::Available(_) => self.begin_download(true, cx),
            Status::ReadyToRestart(_) => self.install(cx),
            Status::Failed { .. } => self.retry(cx),
            Status::Downloading { .. } => {
                self.install_when_ready = true;
                cx.notify();
            }
            _ => {}
        }
    }

    fn begin_download(&mut self, install_when_ready: bool, cx: &mut Context<Self>) {
        let (Status::Available(release), Some(dirs)) = (self.status.clone(), self.dirs.clone())
        else {
            return;
        };
        self.install_when_ready = install_when_ready;
        let total = release.entry.size;
        self.set_status(
            Status::Downloading {
                release: release.clone(),
                done: 0,
                total,
            },
            cx,
        );
        let done = Arc::new(AtomicU64::new(0));
        let slot: Arc<Mutex<Option<glyphdex_update::Result<Staged>>>> = Arc::default();
        let (job_done, job_slot, job_release) = (done.clone(), slot.clone(), release.clone());
        self.task = Some(cx.spawn(async move |this, cx| {
            let job = cx.background_executor().spawn(async move {
                let result = download_and_stage(
                    &glyphdex_update::CurlFetcher::default(),
                    &job_release,
                    &dirs,
                    &mut |d, _| job_done.store(d, Ordering::Relaxed),
                );
                if let Ok(mut s) = job_slot.lock() {
                    *s = Some(result);
                }
            });
            loop {
                cx.background_executor().timer(PROGRESS_POLL).await;
                let finished = slot.lock().ok().and_then(|mut s| s.take());
                let bytes = done.load(Ordering::Relaxed);
                let release = release.clone();
                let keep_going = this
                    .update(cx, |s, cx| match finished {
                        Some(result) => {
                            s.finish_download(release, result, cx);
                            false
                        }
                        None => {
                            s.set_status(
                                Status::Downloading {
                                    release,
                                    done: bytes,
                                    total,
                                },
                                cx,
                            );
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
            drop(job);
        }));
    }

    fn finish_download(
        &mut self,
        release: Release,
        result: glyphdex_update::Result<Staged>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(staged) => {
                self.set_status(Status::ReadyToRestart(staged), cx);
                if self.install_when_ready {
                    self.install_when_ready = false;
                    self.install(cx);
                }
            }
            Err(e) => {
                self.install_when_ready = false;
                eprintln!("glyphdex: update download failed: {e}");
                self.set_status(failed(release, &e), cx);
            }
        }
    }

    /// Try again after a failure: download the same release once more.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if let Status::Failed { release, .. } = self.status.clone() {
            self.status = Status::Available(release);
            self.begin_download(true, cx);
        }
    }

    /// Hands the staged app to the installer and asks the app to quit, or falls
    /// back to the release page when the app cannot be replaced where it is.
    fn install(&mut self, cx: &mut Context<Self>) {
        let (Status::ReadyToRestart(staged), Some(dirs)) = (self.status.clone(), self.dirs.clone())
        else {
            return;
        };
        let exe = std::env::current_exe().ok();
        let bundle = exe.as_deref().and_then(install::running_bundle);
        let plan = match &bundle {
            Some(b) => install::plan_install(b),
            None => InstallPlan::Manual("Glyphdex is not running from an app bundle".into()),
        };
        let (InstallPlan::Swap, Some(bundle), Some(exe)) = (&plan, &bundle, &exe) else {
            let reason = match plan {
                InstallPlan::Manual(r) => r,
                InstallPlan::Swap => "the app location is unknown".into(),
            };
            cx.open_url(glyphdex_update::RELEASES_PAGE);
            cx.reveal_path(&staged.archive);
            self.set_status(
                Status::Manual {
                    version: staged.version,
                    reason,
                },
                cx,
            );
            return;
        };
        let helper: PathBuf = exe.with_file_name("glyphdex-install");
        match install::spawn_installer(
            &helper,
            &dirs.support,
            bundle,
            &staged.app,
            &staged.version,
            std::process::id(),
        ) {
            Ok(()) => {
                self.set_status(Status::Installing, cx);
                self.quit_requested = true;
                cx.notify();
            }
            Err(e) => {
                eprintln!("glyphdex: could not start the installer: {e}");
                self.set_status(
                    Status::Errored(format!("Could not start the installer: {e}")),
                    cx,
                );
            }
        }
    }

    /// Skip the offered version: no chip for it until a newer one appears.
    pub fn skip(&mut self, version: &str, cx: &mut Context<Self>) {
        self.prefs.skipped = Some(version.to_string());
        self.dialog_open = false;
        if self.status.version() == Some(version) && matches!(self.status, Status::Available(_)) {
            self.set_status(Status::UpToDate, cx);
        }
        cx.notify();
    }

    /// Install and restart was pressed while the download is still running.
    pub fn install_queued(&self) -> bool {
        self.install_when_ready
    }

    pub fn set_dialog(&mut self, open: bool, cx: &mut Context<Self>) {
        self.dialog_open = open;
        cx.notify();
    }
}

/// The manifest URL and trusted keys. Debug builds may point at a local test
/// server with `GLYPHDEX_UPDATE_URL` and `GLYPHDEX_UPDATE_PUBLIC_KEY`; release
/// builds ignore both, so the environment cannot redirect an installed app.
fn endpoints() -> (String, Vec<VerifyingKey>, bool) {
    #[cfg(debug_assertions)]
    {
        if let Ok(url) = std::env::var("GLYPHDEX_UPDATE_URL") {
            let keys = std::env::var("GLYPHDEX_UPDATE_PUBLIC_KEY")
                .ok()
                .and_then(|k| glyphdex_update::sign::parse_public_key(&k).ok())
                .map(|k| vec![k])
                .unwrap_or_default();
            return (url, keys, true);
        }
    }
    (
        glyphdex_update::MANIFEST_URL.to_string(),
        glyphdex_update::sign::embedded_keys(),
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings GPUI's `test` macro; the built-in one is wanted here.
    use glyphdex_update::manifest::PlatformEntry;
    use std::prelude::v1::test;

    fn release(v: &str) -> Release {
        Release {
            version: v.into(),
            notes: String::new(),
            pub_date: None,
            entry: PlatformEntry {
                url: "https://x/a".into(),
                sha256: "a".repeat(64),
                size: 1000,
                signature: "s".into(),
            },
            key_b64: String::new(),
        }
    }

    #[test]
    fn chip_per_state() {
        assert_eq!(Status::Idle.chip(), None);
        assert_eq!(Status::UpToDate.chip(), None);
        assert_eq!(Status::Checking.chip(), None);
        assert_eq!(Status::Errored("x".into()).chip(), None);
        let c = Status::Available(release("0.3.0")).chip().unwrap();
        assert_eq!((c.label.as_str(), c.urgent), ("Update available", false));
        let d = Status::Downloading {
            release: release("0.3.0"),
            done: 250,
            total: 1000,
        }
        .chip()
        .unwrap();
        assert_eq!(d.label, "Downloading update 25%");
        let r = Status::ReadyToRestart(Staged {
            version: "0.3.0".into(),
            app: "a".into(),
            archive: "b".into(),
        })
        .chip()
        .unwrap();
        assert!(r.urgent);
    }

    fn failed_with(e: glyphdex_update::Error) -> Status {
        failed(release("0.9.0"), &e)
    }

    #[test]
    fn each_failure_kind_has_a_human_message() {
        use glyphdex_update::Error;
        let cases = [
            (
                Error::Integrity("sha256 does not match the manifest".into()),
                FailureKind::Corrupt,
            ),
            (Error::BadSignature("x".into()), FailureKind::Signature),
            (Error::Network("curl failed".into()), FailureKind::Network),
            (
                Error::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                FailureKind::Disk,
            ),
            (Error::Manifest("x".into()), FailureKind::Other),
        ];
        for (err, kind) in cases {
            let raw = err.to_string();
            let s = failed_with(err);
            let Status::Failed {
                kind: k, detail, ..
            } = &s
            else {
                panic!("not failed");
            };
            assert_eq!((*k, detail.as_str()), (kind, raw.as_str()));
            // The user wording never carries the raw text.
            let said = s.headline(None).unwrap();
            assert!(!said.contains(&raw), "{said}");
            assert!(said.ends_with("Nothing was changed."));
        }
    }

    #[test]
    fn every_surface_words_a_failure_the_same() {
        use glyphdex_update::Error;
        for e in [
            Error::Integrity("sha256".into()),
            Error::BadSignature("s".into()),
            Error::Network("n".into()),
            Error::Install("d".into()),
        ] {
            let s = failed_with(e);
            let Status::Failed { kind, .. } = &s else {
                panic!()
            };
            let msg = kind.message("0.9.0");
            // Chip tooltip, About and Settings line, menu bar line (the state
            // file), and the dialog body.
            assert_eq!(s.headline(None).unwrap(), msg);
            assert!(s.detail(None, "0.1.0", true).contains(&msg));
            assert_eq!(s.to_state_file(None).headline(now_secs()).unwrap(), msg);
            assert_eq!(s.panel("0.1.0").unwrap().body, msg);
            let chip = s.chip().unwrap();
            assert_eq!((chip.label.as_str(), chip.error), ("Update failed", true));
            // The offered version stays known so Try again works.
            assert_eq!(s.version(), Some("0.9.0"));
            assert_eq!(s.to_state_file(None).version.as_deref(), Some("0.9.0"));
        }
        assert!(!Status::Available(release("1")).chip().unwrap().error);
    }

    #[test]
    fn state_file_mirrors_the_status() {
        let s = Status::Downloading {
            release: release("0.3.0"),
            done: 500,
            total: 1000,
        }
        .to_state_file(Some(7));
        assert_eq!(
            (
                s.state.as_str(),
                s.version.as_deref(),
                s.progress,
                s.last_check
            ),
            ("downloading", Some("0.3.0"), Some(0.5), Some(7))
        );
        let e = Status::Errored("boom".into()).to_state_file(None);
        assert_eq!(
            (e.state.as_str(), e.error.as_deref()),
            ("errored", Some("boom"))
        );
        assert_eq!(Status::UpToDate.to_state_file(None).version, None);
    }

    #[test]
    fn percent_rounding() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(1, 3), 33);
        assert_eq!(percent(5, 3), 100);
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn notes_parse_to_blocks() {
        let blocks = parse_notes(
            "## What is new in 0.9.0\n\n- **feat:** a `thing`\n* fix: b\nPlain text\n#nospace\n#### deep",
        );
        let plain = |t: &str| Rich {
            text: t.into(),
            ..Rich::default()
        };
        assert_eq!(blocks.len(), 6);
        assert_eq!(
            blocks[0],
            NoteBlock::Heading(2, plain("What is new in 0.9.0"))
        );
        assert_eq!(
            blocks[1],
            NoteBlock::Bullet(Rich {
                text: "feat: a thing".into(),
                bold: vec![0..5],
                code: vec![8..13],
            })
        );
        assert_eq!(blocks[2], NoteBlock::Bullet(plain("fix: b")));
        assert_eq!(blocks[3], NoteBlock::Paragraph(plain("Plain text")));
        // A hash without a space is not a heading.
        assert_eq!(blocks[4], NoteBlock::Paragraph(plain("#nospace")));
        assert_eq!(blocks[5], NoteBlock::Heading(3, plain("deep")));
        assert!(parse_notes("").is_empty());
    }

    #[test]
    fn unclosed_marks_and_html_stay_plain() {
        let one = |s: &str| match parse_notes(s).remove(0) {
            NoteBlock::Paragraph(r) => r,
            other => panic!("{other:?}"),
        };
        let r = one("a **b and `c <b>x</b> \u{e9}");
        assert_eq!(r.text, "a **b and `c <b>x</b> \u{e9}");
        assert!(r.bold.is_empty() && r.code.is_empty());
        assert_eq!(one("****").text, "****");
    }

    #[test]
    fn release_date_is_human_readable() {
        let d = |s: &str| release_date(Some(s));
        assert_eq!(
            d("2026-12-01T15:36:54Z").as_deref(),
            Some("1 December 2026")
        );
        assert_eq!(
            d("2026-03-09T23:30:00+02:00").as_deref(),
            Some("9 March 2026")
        );
        assert_eq!(d("2026-12-25").as_deref(), Some("25 December 2026"));
        assert_eq!(d("last Tuesday").as_deref(), Some("last Tuesday"));
        assert_eq!(release_date(None), None);
        let mut r = release("0.9.0");
        r.pub_date = Some("2026-12-01T15:36:54Z".into());
        let p = Status::Available(r).panel("0.1.0").unwrap();
        assert_eq!(p.date.as_deref(), Some("1 December 2026"));
    }

    #[test]
    fn prefs_follow_the_config() {
        let mut c = Config::default();
        assert_eq!(
            Prefs::from_config(&c),
            Prefs {
                check: true,
                auto_download: false,
                skipped: None,
                notify: false
            }
        );
        c.update_skipped_version = Some("0.3.0".into());
        c.update_check = false;
        let p = Prefs::from_config(&c);
        assert!(!p.check);
        assert_eq!(p.skipped.as_deref(), Some("0.3.0"));
    }
}
