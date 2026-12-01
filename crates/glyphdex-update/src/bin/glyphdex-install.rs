//! The detached helper that swaps the installed app for a staged one (ADR 0015).
//!
//!   glyphdex-install --target APP --new APP --version V --support-dir DIR
//!       [--wait-pid PID]... [--quit-name PROCESS]... [--start-timeout SECS]
//!
//! The app copies this binary out of its bundle, starts it detached and quits.
//! The helper waits for the given pids to exit, stops the named processes (the
//! menu bar helper inside the target bundle only), swaps the bundles, relaunches with `open` and waits for the
//! new app's start marker. On failure it restores the previous app. It logs to
//! `<support-dir>/updates/install.log` and leaves `last-install.json` for the
//! app to show. Exit code 0 on success, 1 when the update failed (previous app
//! restored), 2 on bad arguments.
//!
//! `GLYPHDEX_INSTALL_OPEN` replaces `/usr/bin/open`, for the tests.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use glyphdex_update::install::{
    InstallResult, OpenLauncher, SwapPlan, quit_in_bundle, reset_state_after_failure, swap,
    team_identifier, wait_for_exit, write_result,
};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn flags(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == name)
        .map(|w| w[1].clone())
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(target), Some(new_app), Some(version), Some(support)) = (
        flag(&args, "--target"),
        flag(&args, "--new"),
        flag(&args, "--version"),
        flag(&args, "--support-dir"),
    ) else {
        eprintln!(
            "usage: glyphdex-install --target APP --new APP --version V --support-dir DIR [--wait-pid N] [--quit-name P] [--start-timeout S]"
        );
        std::process::exit(2);
    };
    let support = PathBuf::from(support);
    let _ = std::fs::create_dir_all(support.join("updates"));
    let mut logfile = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(support.join("updates/install.log"))
        .ok();
    let mut log = |m: &str| {
        if let Some(f) = logfile.as_mut() {
            let _ = writeln!(f, "{m}");
        }
    };
    log(&format!("--- installing {version} into {target}"));

    for pid in flags(&args, "--wait-pid") {
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if !wait_for_exit(pid, Duration::from_secs(60)) {
            let message =
                format!("the app (pid {pid}) did not quit in time, the update was not installed");
            log(&message);
            finish(&support, &version, false, &message);
        }
    }
    for name in flags(&args, "--quit-name") {
        // Only the helper running from inside the target bundle.
        quit_in_bundle(std::path::Path::new(&target), &name);
    }

    let timeout = flag(&args, "--start-timeout")
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);
    let launcher = OpenLauncher {
        command: std::env::var_os("GLYPHDEX_INSTALL_OPEN")
            .map_or_else(|| "/usr/bin/open".into(), PathBuf::from),
        support_dir: support.clone(),
        version: version.clone(),
        timeout: Duration::from_secs(timeout),
    };
    let (target, new_app) = (PathBuf::from(target), PathBuf::from(new_app));
    let result = swap(
        &SwapPlan {
            target: &target,
            new_app: &new_app,
            version: &version,
            team_id: &team_identifier,
        },
        &launcher,
        &mut log,
    );
    // The staging folder is not needed any more, whatever happened.
    if let Some(staging) = new_app.parent().and_then(|v| v.parent())
        && staging.file_name().is_some_and(|n| n == "staging")
    {
        let _ = std::fs::remove_dir_all(staging);
    }
    match result {
        Ok(()) => finish(&support, &version, true, &format!("Updated to {version}")),
        Err(e) => {
            log(&format!("failed: {e}"));
            finish(&support, &version, false, &e.to_string());
        }
    }
}

fn finish(support: &std::path::Path, version: &str, ok: bool, message: &str) -> ! {
    if !ok {
        // The old app is (re)launched: do not leave `installing` in state.json.
        reset_state_after_failure(support, message);
    }
    let _ = write_result(
        support,
        &InstallResult {
            version: version.to_string(),
            ok,
            message: message.to_string(),
        },
    );
    std::process::exit(if ok { 0 } else { 1 });
}
