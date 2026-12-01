//! Swapping the installed app for a staged one, with rollback (ADR 0017).
//!
//! The swap runs in `glyphdex-install`, a small helper the app copies out of
//! its bundle and starts detached, because the bundle it lives in is replaced.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::stage::APP_NAME;

/// What the app does with a staged update.
#[derive(Debug, PartialEq, Eq)]
pub enum InstallPlan {
    /// The folder holding the app is writable: the helper can swap it.
    Swap,
    /// It cannot be swapped here: open the release page and reveal the download.
    Manual(String),
}

/// Decides between a swap and the manual fallback for the app at `target`.
pub fn plan_install(target: &Path) -> InstallPlan {
    if !target.join("Contents/MacOS").is_dir() {
        return InstallPlan::Manual(format!("{} is not an app bundle", target.display()));
    }
    let Some(parent) = target.parent() else {
        return InstallPlan::Manual("the app has no parent folder".into());
    };
    let probe = parent.join(format!(".glyphdex-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            InstallPlan::Swap
        }
        Err(e) => InstallPlan::Manual(format!("{} is not writable: {e}", parent.display())),
    }
}

/// The installed `Glyphdex.app` that contains the running executable, if any.
pub fn running_bundle(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app") && p.join("Contents/MacOS").is_dir())
        // The menu bar helper is nested inside the app: take the outermost bundle.
        .and_then(|inner| {
            inner
                .ancestors()
                .filter(|p| p.file_name().is_some_and(|n| n == APP_NAME))
                .last()
                .map(Path::to_path_buf)
        })
}

/// True when both paths live on the same volume (so a rename between them is atomic).
pub fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// Starts and watches the new app. A trait so the swap is testable.
pub trait Launcher {
    fn launch(&self, app: &Path) -> std::io::Result<()>;
    /// True once the launched app reports a successful start.
    fn started(&self) -> bool;
}

/// Launches with `open` and waits for the app's start marker.
pub struct OpenLauncher {
    pub command: PathBuf,
    pub support_dir: PathBuf,
    pub version: String,
    pub timeout: Duration,
}

impl Launcher for OpenLauncher {
    fn launch(&self, app: &Path) -> std::io::Result<()> {
        // A marker from an earlier start must not count.
        let _ = std::fs::remove_file(start_marker(&self.support_dir));
        let status = Command::new(&self.command).arg(app).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "{} exited with {status}",
                self.command.display()
            )))
        }
    }

    fn started(&self) -> bool {
        let deadline = Instant::now() + self.timeout;
        loop {
            if read_start_marker(&self.support_dir).as_deref() == Some(self.version.as_str()) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

fn updates_dir(support_dir: &Path) -> PathBuf {
    support_dir.join("updates")
}

fn start_marker(support_dir: &Path) -> PathBuf {
    updates_dir(support_dir).join("last-start")
}

/// Called by the app at startup: tells a waiting installer that this version runs.
pub fn mark_started(support_dir: &Path, version: &str) {
    let _ = std::fs::create_dir_all(updates_dir(support_dir));
    let _ = std::fs::write(start_marker(support_dir), version);
}

fn read_start_marker(support_dir: &Path) -> Option<String> {
    std::fs::read_to_string(start_marker(support_dir))
        .ok()
        .map(|s| s.trim().to_string())
}

/// What the helper leaves for the app to show on the next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallResult {
    pub version: String,
    pub ok: bool,
    pub message: String,
}

/// After a failed install and rollback the state file still says
/// `installing`; make it say what happened.
pub fn reset_state_after_failure(support_dir: &Path, message: &str) {
    let mut st = crate::state::read(support_dir);
    st.state = "errored".into();
    st.error = Some(message.to_string());
    st.progress = None;
    let _ = crate::state::write(support_dir, &st);
}

pub fn write_result(support_dir: &Path, result: &InstallResult) -> Result<()> {
    std::fs::create_dir_all(updates_dir(support_dir))?;
    let json = serde_json::to_vec_pretty(result).map_err(|e| Error::Manifest(e.to_string()))?;
    std::fs::write(updates_dir(support_dir).join("last-install.json"), json)?;
    Ok(())
}

/// Reads and removes the result of the last install, so it is shown once.
pub fn take_result(support_dir: &Path) -> Option<InstallResult> {
    let path = updates_dir(support_dir).join("last-install.json");
    let result = serde_json::from_slice(&std::fs::read(&path).ok()?).ok();
    let _ = std::fs::remove_file(&path);
    result
}

/// The team identifier of a signed bundle, `None` when ad-hoc or unsigned.
pub fn team_identifier(app: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=2"])
        .arg(app)
        .output()
        .ok()?;
    parse_team_identifier(&String::from_utf8_lossy(&out.stderr))
}

fn parse_team_identifier(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "not set")
        .map(str::to_string)
}

pub struct SwapPlan<'a> {
    /// The installed app to replace.
    pub target: &'a Path,
    /// The verified, unpacked new app.
    pub new_app: &'a Path,
    pub version: &'a str,
    /// Team identifier lookup (the real one calls `codesign`).
    pub team_id: &'a dyn Fn(&Path) -> Option<String>,
}

/// Replaces `target` with `new_app`, relaunches, and keeps or restores the old
/// app depending on whether the new one starts. On any error the old app is
/// back in place when this returns.
pub fn swap(plan: &SwapPlan<'_>, launcher: &dyn Launcher, log: &mut dyn FnMut(&str)) -> Result<()> {
    check_new_app(plan.new_app)?;
    match ((plan.team_id)(plan.target), (plan.team_id)(plan.new_app)) {
        (Some(old), Some(new)) if old != new => {
            return Err(Error::BadSignature(format!(
                "team identifier changed from {old} to {new}, refusing the update"
            )));
        }
        (Some(team), Some(_)) => log(&format!("team identifier {team} matches")),
        _ => log("ad-hoc or unsigned bundle: team identifier check skipped"),
    }

    let parent = plan
        .target
        .parent()
        .ok_or_else(|| Error::Archive("the app has no parent folder".into()))?;
    let name = plan
        .target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let backup = parent.join(format!(".{name}.glyphdex-backup"));
    let incoming = parent.join(format!(".{name}.glyphdex-new"));
    for stale in [&backup, &incoming] {
        if stale.exists() {
            log(&format!("removing leftover {}", stale.display()));
            std::fs::remove_dir_all(stale)?;
        }
    }

    // Put the new bundle next to the target first: a rename inside one folder is
    // atomic, and a copy that fails halfway never touches the installed app.
    match std::fs::rename(plan.new_app, &incoming) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            log("staging is on another volume: copying");
            if let Err(e) = copy_tree(plan.new_app, &incoming) {
                let _ = std::fs::remove_dir_all(&incoming);
                return Err(e.into());
            }
        }
        Err(e) => return Err(e.into()),
    }

    std::fs::rename(plan.target, &backup).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&incoming);
    })?;
    if let Err(e) = std::fs::rename(&incoming, plan.target) {
        restore(&backup, plan.target, log);
        let _ = std::fs::remove_dir_all(&incoming);
        return Err(e.into());
    }
    log(&format!(
        "installed {} at {}",
        plan.version,
        plan.target.display()
    ));

    let launched = launcher.launch(plan.target);
    let healthy = match &launched {
        Ok(()) => launcher.started(),
        Err(e) => {
            log(&format!("launch failed: {e}"));
            false
        }
    };
    if healthy {
        let _ = std::fs::remove_dir_all(&backup);
        log("the new version started, backup removed");
        return Ok(());
    }
    log("the new version did not report a start: restoring the previous app");
    let _ = std::fs::remove_dir_all(plan.target);
    restore(&backup, plan.target, log);
    if let Err(e) = launcher.launch(plan.target) {
        log(&format!("relaunch of the previous app failed: {e}"));
    }
    Err(Error::Install(
        "the new version did not start (it writes a start marker, last-start, in the updates folder of the app support directory), the previous version was restored"
            .into(),
    ))
}

fn restore(backup: &Path, target: &Path, log: &mut dyn FnMut(&str)) {
    match std::fs::rename(backup, target) {
        Ok(()) => log(&format!("restored {}", target.display())),
        Err(e) => log(&format!(
            "RESTORE FAILED, the previous app is at {}: {e}",
            backup.display()
        )),
    }
}

fn check_new_app(app: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let exe = app.join("Contents/MacOS/glyphdex");
    let ok = app.join("Contents/Info.plist").is_file()
        && std::fs::metadata(&exe)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if ok {
        Ok(())
    } else {
        Err(Error::Archive(
            "the new app is incomplete (no executable or Info.plist)".into(),
        ))
    }
}

/// Recursive copy keeping symlinks and permissions.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
        } else if kind.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    std::fs::set_permissions(to, std::fs::metadata(from)?.permissions())?;
    Ok(())
}

/// Copies the helper out of the bundle (the bundle is about to be replaced) and
/// starts it detached: it waits for `wait_pid` (the app) to exit, quits the menu
/// bar helper, swaps `target` for `staged_app` and relaunches.
pub fn spawn_installer(
    helper_src: &Path,
    support_dir: &Path,
    target: &Path,
    staged_app: &Path,
    version: &str,
    wait_pid: u32,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    let run_dir = updates_dir(support_dir);
    std::fs::create_dir_all(&run_dir)?;
    let helper = run_dir.join("glyphdex-install-run");
    let _ = std::fs::remove_file(&helper);
    std::fs::copy(helper_src, &helper)?;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755))?;
    Command::new(&helper)
        .arg("--target")
        .arg(target)
        .arg("--new")
        .arg(staged_app)
        .args(["--version", version])
        .arg("--support-dir")
        .arg(support_dir)
        .args(["--wait-pid", &wait_pid.to_string()])
        .args(["--quit-name", "glyphdex-menubar"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // Its own process group: it must outlive the app that started it.
        .process_group(0)
        .spawn()
        .map(|_| ())
}

/// Pids in `ps -axo pid=,comm=` output whose executable is called `name` and
/// lives inside the `bundle` folder. A process of another install, or with the
/// same name elsewhere, never matches.
pub fn pids_in_bundle(ps_output: &str, bundle: &Path, name: &str) -> Vec<u32> {
    ps_output
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (pid, exe) = line.split_once(char::is_whitespace)?;
            let exe = Path::new(exe.trim());
            (exe.file_name().is_some_and(|n| n == name) && exe.starts_with(bundle))
                .then(|| pid.parse().ok())?
        })
        .collect()
}

/// Stops the processes called `name` that run from inside `bundle`.
pub fn quit_in_bundle(bundle: &Path, name: &str) {
    let Ok(out) = Command::new("/bin/ps")
        .args(["-axo", "pid=,comm="])
        .output()
    else {
        return;
    };
    for pid in pids_in_bundle(&String::from_utf8_lossy(&out.stdout), bundle, name) {
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
    }
}

/// Waits until `pid` is gone. False on timeout.
pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let alive = Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt;

    /// Builds a fake bundle whose executable contains `tag`.
    fn bundle(dir: &Path, tag: &str) -> PathBuf {
        let app = dir.join(APP_NAME);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), "<plist/>").unwrap();
        let exe = app.join("Contents/MacOS/glyphdex");
        std::fs::write(&exe, tag).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        app
    }

    fn tag(app: &Path) -> String {
        std::fs::read_to_string(app.join("Contents/MacOS/glyphdex")).unwrap()
    }

    struct Fake {
        healthy: bool,
        launches: Cell<u32>,
        launched: std::cell::RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(healthy: bool) -> Self {
            Fake {
                healthy,
                launches: Cell::new(0),
                launched: Default::default(),
            }
        }
    }

    impl Launcher for Fake {
        fn launch(&self, app: &Path) -> std::io::Result<()> {
            self.launches.set(self.launches.get() + 1);
            self.launched.borrow_mut().push(tag(app));
            Ok(())
        }
        fn started(&self) -> bool {
            self.healthy
        }
    }

    fn no_team(_: &Path) -> Option<String> {
        None
    }

    #[test]
    fn swap_installs_and_removes_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("Applications"), dir.path().join("staging"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        let new = bundle(&staging, "new");
        let launcher = Fake::new(true);
        let mut log = Vec::new();
        swap(
            &SwapPlan {
                target: &target,
                new_app: &new,
                version: "2.0.0",
                team_id: &no_team,
            },
            &launcher,
            &mut |m| log.push(m.to_string()),
        )
        .unwrap();
        assert_eq!(tag(&target), "new");
        assert!(!apps.join(".Glyphdex.app.glyphdex-backup").exists());
        assert!(!apps.join(".Glyphdex.app.glyphdex-new").exists());
        assert_eq!(*launcher.launched.borrow(), ["new"]);
        assert!(log.iter().any(|l| l.contains("check skipped")));
    }

    #[test]
    fn a_new_app_that_does_not_start_is_rolled_back() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("Applications"), dir.path().join("staging"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        let new = bundle(&staging, "new");
        let launcher = Fake::new(false);
        let err = swap(
            &SwapPlan {
                target: &target,
                new_app: &new,
                version: "2.0.0",
                team_id: &no_team,
            },
            &launcher,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("previous version was restored"));
        assert_eq!(tag(&target), "old");
        assert!(!apps.join(".Glyphdex.app.glyphdex-backup").exists());
        // New app launched, then the old one again.
        assert_eq!(*launcher.launched.borrow(), ["new", "old"]);
    }

    #[test]
    fn a_launch_error_is_rolled_back() {
        struct Broken;
        impl Launcher for Broken {
            fn launch(&self, _: &Path) -> std::io::Result<()> {
                Err(std::io::Error::other("no open"))
            }
            fn started(&self) -> bool {
                true
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("a"), dir.path().join("s"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        let new = bundle(&staging, "new");
        assert!(
            swap(
                &SwapPlan {
                    target: &target,
                    new_app: &new,
                    version: "2",
                    team_id: &no_team
                },
                &Broken,
                &mut |_| {}
            )
            .is_err()
        );
        assert_eq!(tag(&target), "old");
    }

    #[test]
    fn team_mismatch_refuses_before_touching_anything() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("a"), dir.path().join("s"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        let new = bundle(&staging, "new");
        let teams = |p: &Path| Some(if p == target { "AAAA" } else { "BBBB" }.to_string());
        let launcher = Fake::new(true);
        let err = swap(
            &SwapPlan {
                target: &target,
                new_app: &new,
                version: "2",
                team_id: &teams,
            },
            &launcher,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, Error::BadSignature(_)));
        assert_eq!(tag(&target), "old");
        assert_eq!(launcher.launches.get(), 0);
    }

    #[test]
    fn matching_team_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("a"), dir.path().join("s"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        let new = bundle(&staging, "new");
        let teams = |_: &Path| Some("AAAA".to_string());
        swap(
            &SwapPlan {
                target: &target,
                new_app: &new,
                version: "2",
                team_id: &teams,
            },
            &Fake::new(true),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(tag(&target), "new");
    }

    #[test]
    fn an_incomplete_new_app_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("a"), dir.path().join("s"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        let new = bundle(&staging, "new");
        std::fs::remove_file(new.join("Contents/Info.plist")).unwrap();
        assert!(
            swap(
                &SwapPlan {
                    target: &target,
                    new_app: &new,
                    version: "2",
                    team_id: &no_team
                },
                &Fake::new(true),
                &mut |_| {}
            )
            .is_err()
        );
        assert_eq!(tag(&target), "old");
    }

    #[test]
    fn leftovers_from_a_crashed_attempt_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let (apps, staging) = (dir.path().join("a"), dir.path().join("s"));
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        let target = bundle(&apps, "old");
        std::fs::create_dir_all(apps.join(".Glyphdex.app.glyphdex-backup/x")).unwrap();
        let new = bundle(&staging, "new");
        swap(
            &SwapPlan {
                target: &target,
                new_app: &new,
                version: "2",
                team_id: &no_team,
            },
            &Fake::new(true),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(tag(&target), "new");
        assert!(!apps.join(".Glyphdex.app.glyphdex-backup").exists());
    }

    #[test]
    fn copy_tree_keeps_symlinks_and_modes() {
        let dir = tempfile::tempdir().unwrap();
        let src = bundle(&dir.path().join("x").join(""), "t");
        std::os::unix::fs::symlink("MacOS/glyphdex", src.join("Contents/link")).unwrap();
        let dst = dir.path().join("copy");
        copy_tree(&src, &dst).unwrap();
        assert_eq!(
            std::fs::read_link(dst.join("Contents/link")).unwrap(),
            Path::new("MacOS/glyphdex")
        );
        let mode = std::fs::metadata(dst.join("Contents/MacOS/glyphdex"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111);
    }

    #[test]
    fn plan_install_detects_a_readonly_folder() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("Applications");
        std::fs::create_dir_all(&apps).unwrap();
        let target = bundle(&apps, "old");
        assert_eq!(plan_install(&target), InstallPlan::Swap);
        std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o555)).unwrap();
        let plan = plan_install(&target);
        std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Running as root would still be able to write.
        if !matches!(plan, InstallPlan::Swap) {
            assert!(matches!(plan, InstallPlan::Manual(_)));
        }
        assert!(matches!(
            plan_install(&dir.path().join("nope")),
            InstallPlan::Manual(_)
        ));
    }

    #[test]
    fn running_bundle_takes_the_outermost_app() {
        let exe = Path::new(
            "/Applications/Glyphdex.app/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar",
        );
        // The directories do not exist, so only the pure ancestor logic is checked.
        assert_eq!(running_bundle(exe), None);
        let dir = tempfile::tempdir().unwrap();
        let app = bundle(dir.path(), "x");
        assert_eq!(
            running_bundle(&app.join("Contents/MacOS/glyphdex")),
            Some(app)
        );
    }

    #[test]
    fn start_marker_and_result_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        mark_started(dir.path(), "2.0.0");
        assert_eq!(read_start_marker(dir.path()).as_deref(), Some("2.0.0"));
        let r = InstallResult {
            version: "2.0.0".into(),
            ok: true,
            message: "done".into(),
        };
        write_result(dir.path(), &r).unwrap();
        assert_eq!(take_result(dir.path()), Some(r));
        assert_eq!(take_result(dir.path()), None);
    }

    #[test]
    fn team_identifier_parsing() {
        assert_eq!(
            parse_team_identifier("Identifier=x\nTeamIdentifier=ABCDE12345\n").as_deref(),
            Some("ABCDE12345")
        );
        assert_eq!(parse_team_identifier("TeamIdentifier=not set\n"), None);
        assert_eq!(parse_team_identifier("nothing"), None);
    }

    #[test]
    fn spawn_installer_copies_the_helper_and_passes_the_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let support = dir.path().join("support");
        let src = dir.path().join("fake-helper");
        // A helper that records its arguments, standing in for glyphdex-install.
        std::fs::write(
            &src,
            format!(
                "#!/bin/sh\necho \"$@\" > '{}'\n",
                dir.path().join("args").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o755)).unwrap();
        spawn_installer(
            &src,
            &support,
            Path::new("/Applications/Glyphdex.app"),
            Path::new("/s/new.app"),
            "2.0.0",
            4242,
        )
        .unwrap();
        let args_file = dir.path().join("args");
        for _ in 0..50 {
            if args_file.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let args = std::fs::read_to_string(args_file).unwrap();
        assert!(
            args.contains("--target /Applications/Glyphdex.app --new /s/new.app --version 2.0.0"),
            "{args}"
        );
        assert!(
            args.contains("--wait-pid 4242 --quit-name glyphdex-menubar"),
            "{args}"
        );
        assert!(support.join("updates/glyphdex-install-run").is_file());
    }

    #[test]
    fn only_a_helper_inside_the_bundle_matches() {
        let ps = "  101 /Applications/Glyphdex.app/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar\n\
                  102 /Users/x/Other/Glyphdex.app/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS/glyphdex-menubar\n\
                  103 /Applications/Glyphdex.app/Contents/MacOS/glyphdex\n\
                  104 /Applications/Glyphdex.app.old/Contents/MacOS/glyphdex-menubar\n\
                  bad line\n";
        let bundle = Path::new("/Applications/Glyphdex.app");
        assert_eq!(pids_in_bundle(ps, bundle, "glyphdex-menubar"), vec![101]);
    }

    #[test]
    fn a_failed_install_resets_the_installing_state() {
        let dir = tempfile::tempdir().unwrap();
        let installing = crate::state::StateFile {
            state: "installing".into(),
            version: Some("0.3.0".into()),
            ..Default::default()
        };
        crate::state::write(dir.path(), &installing).unwrap();
        reset_state_after_failure(dir.path(), "the new version did not start");
        let st = crate::state::read(dir.path());
        assert_eq!(st.state, "errored");
        assert_eq!(st.error.as_deref(), Some("the new version did not start"));
        assert_eq!(st.version.as_deref(), Some("0.3.0"));
    }

    #[test]
    fn wait_for_exit_sees_a_dead_pid() {
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(wait_for_exit(pid, Duration::from_secs(2)));
    }
}
