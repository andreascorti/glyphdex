//! glyphdex menu bar helper: shows today / overdue task counts and opens
//! Glyphdex on click. A separate process from the GPUI app; it only writes to tick a task done.

mod complete;
mod counts;
mod updates;
mod watch;

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    // An explicit dex (argument) is fixed; otherwise the helper follows the
    // dex chosen in Glyphdex Settings, re-read on every refresh.
    let explicit = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if let Some(d) = &explicit
        && !d.is_dir()
    {
        eprintln!("glyphdex-menubar: not a directory: {}", d.display());
        std::process::exit(2);
    }
    mac::run(explicit);
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("glyphdex-menubar only runs on macOS");
    std::process::exit(1);
}
