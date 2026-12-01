//! The update line of the menu: what the app wrote to its update state file
//! (ADR 0015). The helper only shows it; the app does the work. The wording
//! is `StateFile::headline`, shared with the app.

use glyphdex_update::flow::Dirs;
use glyphdex_update::state;

/// The state file path, creating its folder so the watcher has one to watch.
pub fn state_path() -> Option<std::path::PathBuf> {
    let dirs = Dirs::from_env()?;
    let _ = std::fs::create_dir_all(dirs.support.join("updates"));
    Some(state::path(&dirs.support))
}

/// The current line, read from disk.
pub fn current() -> Option<String> {
    let dirs = Dirs::from_env()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    state::read(&dirs.support).headline(now)
}
