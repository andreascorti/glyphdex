//! Start the menu bar helper (`Glyphdex Menu.app`) when the app opens, so its
//! icon is there without a manual launch. macOS only, and only when the helper
//! is not already running.

use std::path::{Path, PathBuf};

const HELPER_BIN: &str = "glyphdex-menubar";
/// Set to skip the launch (tests, scratch runs).
const OPT_OUT: &str = "GLYPHDEX_NO_MENUBAR";

/// The helper binary next to the app bundle (`Glyphdex.app/../Glyphdex Menu.app`)
/// or inside it (`Contents/Helpers/Glyphdex Menu.app`).
pub fn find_helper(exe: &Path) -> Option<PathBuf> {
    // exe = <dir>/Glyphdex.app/Contents/MacOS/glyphdex
    let contents = exe.parent()?.parent()?;
    let bundle = contents.parent()?;
    let rel = ["Contents", "MacOS", HELPER_BIN];
    let candidates = [
        contents.join("Helpers").join("Glyphdex Menu.app"),
        bundle.parent()?.join("Glyphdex Menu.app"),
    ];
    candidates
        .into_iter()
        .map(|app| rel.iter().fold(app, |p, s| p.join(s)))
        .find(|p| p.is_file())
}

fn running() -> bool {
    std::process::Command::new("pgrep")
        .args(["-x", HELPER_BIN])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Launch the helper if it exists and is not running. Never fails the app.
pub fn ensure_running() {
    if !cfg!(target_os = "macos") || std::env::var_os(OPT_OUT).is_some() {
        return;
    }
    let Some(helper) = std::env::current_exe().ok().and_then(|e| find_helper(&e)) else {
        return;
    };
    if running() {
        return;
    }
    // No dex argument: the helper follows the dex chosen in Settings.
    let _ = std::process::Command::new(helper)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_helper_beside_or_inside_the_bundle() {
        let t = tempfile::tempdir().unwrap();
        let exe = t.path().join("Glyphdex.app/Contents/MacOS/glyphdex");
        assert!(find_helper(&exe).is_none());
        let beside = t.path().join("Glyphdex Menu.app/Contents/MacOS");
        std::fs::create_dir_all(&beside).unwrap();
        std::fs::write(beside.join(HELPER_BIN), "").unwrap();
        assert_eq!(find_helper(&exe).unwrap(), beside.join(HELPER_BIN));
        let inside = t
            .path()
            .join("Glyphdex.app/Contents/Helpers/Glyphdex Menu.app/Contents/MacOS");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join(HELPER_BIN), "").unwrap();
        assert_eq!(find_helper(&exe).unwrap(), inside.join(HELPER_BIN));
    }
}
