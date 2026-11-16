//! glyphdex menu bar helper: shows today / overdue task counts and opens
//! Glyphdex on click. A separate process from the GPUI app; read-only on the vault.

mod counts;

#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() {
    let vault = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("GLYPHDEX_VAULT"));
    let Some(vault) = vault else {
        eprintln!(
            "glyphdex-menubar: pass the vault path as the first argument or set GLYPHDEX_VAULT"
        );
        std::process::exit(2);
    };
    let vault = std::path::PathBuf::from(vault);
    if !vault.is_dir() {
        eprintln!("glyphdex-menubar: not a directory: {}", vault.display());
        std::process::exit(2);
    }
    mac::run(vault);
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("glyphdex-menubar only runs on macOS");
    std::process::exit(1);
}
