//! Live refresh: watch the dex and the settings file, and call back once per
//! burst of changes. The callback runs on the watcher's helper thread: it must
//! only hand off to the main thread, never touch AppKit.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Quiet time after the last event before one refresh fires (an atomic save
/// makes several events).
pub const DEBOUNCE: Duration = Duration::from_millis(300);

/// Is a change at `path` worth a refresh? Notes (`.md`) anywhere in the dex
/// and the hidden Inbox; nothing else hidden (`.obsidian`, `.git`, the rest of
/// `.glyphdex`, temp files) and no non-note files.
pub fn relevant(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    if rel == Path::new(glyphdex_core::inbox::INBOX_REL) {
        return true;
    }
    let hidden = rel
        .components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    !hidden
        && rel
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

/// Collapses a burst of events into one fire after `delay` of quiet. Takes
/// the time as an argument so tests never sleep.
pub struct Debouncer {
    delay: Duration,
    last: Option<Instant>,
}

impl Debouncer {
    pub fn new(delay: Duration) -> Self {
        Debouncer { delay, last: None }
    }

    pub fn event(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// Time left until the pending burst fires; `None` when nothing is pending.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        let due = self.last? + self.delay;
        Some(due.saturating_duration_since(now))
    }

    /// True once per burst, when its quiet time has passed.
    pub fn due(&mut self, now: Instant) -> bool {
        match self.remaining(now) {
            Some(d) if d.is_zero() => {
                self.last = None;
                true
            }
            _ => false,
        }
    }
}

/// The live watchers; dropping it stops them and ends the helper thread.
pub struct Watch {
    _watchers: Vec<RecommendedWatcher>,
}

fn watcher(
    tx: Sender<()>,
    path: &Path,
    mode: RecursiveMode,
    keep: impl Fn(&Path) -> bool + Send + 'static,
) -> notify::Result<RecommendedWatcher> {
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        if ev.paths.iter().any(|p| keep(p)) {
            let _ = tx.send(());
        }
    })?;
    w.watch(path, mode)?;
    Ok(w)
}

/// Watch `dex` (recursively) and single `files` such as the settings file and
/// the update state (each through its folder, filtered on its name); `fire` is
/// called once per debounced burst. Any may be missing or fail to watch: the
/// 60 s timer is the safety net.
pub fn start(
    dex: Option<&Path>,
    files: &[&Path],
    delay: Duration,
    fire: impl Fn() + Send + 'static,
) -> Watch {
    let (tx, rx) = channel::<()>();
    let mut watchers = Vec::new();
    if let Some(dex) = dex {
        let root = dex.canonicalize().unwrap_or_else(|_| dex.to_path_buf());
        let keep = root.clone();
        match watcher(tx.clone(), &root, RecursiveMode::Recursive, move |p| {
            relevant(&keep, p)
        }) {
            Ok(w) => watchers.push(w),
            Err(e) => eprintln!("glyphdex-menubar: cannot watch {}: {e}", root.display()),
        }
    }
    for cfg in files {
        let (Some(dir), Some(name)) = (cfg.parent(), cfg.file_name()) else {
            continue;
        };
        let dir: PathBuf = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let name: OsString = name.to_os_string();
        let d = dir.clone();
        match watcher(tx.clone(), &dir, RecursiveMode::NonRecursive, move |p| {
            p.parent() == Some(d.as_path()) && p.file_name() == Some(name.as_os_str())
        }) {
            Ok(w) => watchers.push(w),
            Err(e) => eprintln!("glyphdex-menubar: cannot watch {}: {e}", dir.display()),
        }
    }
    drop(tx);
    std::thread::spawn(move || {
        let mut d = Debouncer::new(delay);
        loop {
            let got = match d.remaining(Instant::now()) {
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) => rx.recv_timeout(t),
            };
            match got {
                Ok(()) => d.event(Instant::now()),
                Err(RecvTimeoutError::Timeout) => {
                    if d.due(Instant::now()) {
                        fire();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Watch {
        _watchers: watchers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn filter_keeps_notes_and_the_inbox_only() {
        let r = Path::new("/dex");
        for ok in [
            "/dex/a.md",
            "/dex/Work/Plan.md",
            "/dex/Work/Plan.MD",
            "/dex/.glyphdex/inbox.md",
        ] {
            assert!(relevant(r, Path::new(ok)), "{ok}");
        }
        for no in [
            "/dex/a.txt",
            "/dex/noext",
            "/dex/.obsidian/x.md",
            "/dex/.git/x.md",
            "/dex/.glyphdex/other.md",
            "/dex/.glyphdex/.inbox.md.123.tmp",
            "/dex/.hidden.md",
            "/dex/Work/.a.md.1.tmp",
            "/dex/.glyphdex/inbox.md/x.md",
            "/elsewhere/a.md",
            "/dex",
        ] {
            assert!(!relevant(r, Path::new(no)), "{no}");
        }
    }

    #[test]
    fn debouncer_merges_a_burst_and_fires_once() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debouncer::new(ms(300));
        assert_eq!(d.remaining(t0), None);
        assert!(!d.due(t0 + ms(1000)), "nothing pending");
        d.event(t0);
        d.event(t0 + ms(100));
        d.event(t0 + ms(250));
        assert!(!d.due(t0 + ms(400)), "only 150 ms since the last event");
        assert_eq!(d.remaining(t0 + ms(400)), Some(ms(150)));
        assert!(d.due(t0 + ms(550)));
        assert!(!d.due(t0 + ms(900)), "fired once");
        d.event(t0 + ms(1000));
        assert!(d.due(t0 + ms(1300)), "a later burst fires again");
    }

    fn counter() -> (Arc<AtomicUsize>, impl Fn() + Send + 'static) {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        (n, move || {
            n2.fetch_add(1, Ordering::SeqCst);
        })
    }

    fn settle() {
        std::thread::sleep(Duration::from_millis(600));
    }

    #[test]
    fn a_real_watcher_fires_once_for_a_note_and_not_for_other_files() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join(".obsidian")).unwrap();
        fs::create_dir_all(d.path().join(".glyphdex")).unwrap();
        let (n, fire) = counter();
        let _w = start(Some(d.path()), &[], DEBOUNCE, fire);
        settle();

        fs::write(d.path().join("a.txt"), "x").unwrap();
        fs::write(d.path().join(".obsidian/x.md"), "x").unwrap();
        fs::write(d.path().join(".glyphdex/other.md"), "x").unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(n.load(Ordering::SeqCst), 0, "non-notes are ignored");

        // A burst of writes (as an atomic save makes) is one refresh.
        let note = d.path().join("a.md");
        fs::write(&note, "- [ ] t\n").unwrap();
        fs::write(&note, "- [ ] t 📅 2026-11-18\n").unwrap();
        let start = Instant::now();
        while n.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_settings_file_is_watched_by_name() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("config.json");
        let (n, fire) = counter();
        let _w = start(None, &[&cfg], DEBOUNCE, fire);
        settle();
        fs::write(d.path().join("other.json"), "{}").unwrap();
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(n.load(Ordering::SeqCst), 0);
        fs::write(&cfg, "{}").unwrap();
        let start = Instant::now();
        while n.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }
}
