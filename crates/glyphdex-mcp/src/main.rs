//! glyphdex-mcp: an MCP server over stdio, so an AI assistant can create and
//! edit notes, tasks and drawings in a Glyphdex vault.
//!
//! Usage: `glyphdex-mcp [--dex <path>] [--read-only] [--type-rules <file.json>]
//! [--blocked-folder <path>]...`. Without `--dex`
//! (or the older `--vault`): `GLYPHDEX_DEX`, then the dex chosen in Glyphdex
//! Settings.
//! Messages are newline-delimited JSON-RPC 2.0 on stdin/stdout; logs go to
//! stderr. The running Glyphdex app picks up changes through its file
//! watcher.

mod graph_tools;
mod mapping;
mod privacy;
mod protocol;
mod provenance;
mod tools;

use std::io::{BufRead, Write};

use glyphdex_core::Vault;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: glyphdex-mcp [--dex <path>] [--read-only] [--type-rules <file.json>] [--blocked-folder <path>]...\n  --blocked-folder: a dex folder hidden from every tool, repeatable; adds to the folders set in Glyphdex Settings\n  --type-rules: JSON array of {{folder, type}} for okf_index and okf_read\n  without --dex: GLYPHDEX_DEX, then the dex chosen in Glyphdex Settings"
        );
        return;
    }
    let read_only = args.iter().any(|a| a == "--read-only");
    let explicit = args
        .iter()
        .position(|a| a == "--dex" || a == "--vault")
        .and_then(|i| args.get(i + 1).map(std::path::PathBuf::from));
    let config = glyphdex_core::config::Config::load();
    let Some(vault_path) = glyphdex_core::config::resolve_dex(explicit, &config) else {
        eprintln!("glyphdex-mcp: no dex: pass --dex <path> or choose one in Glyphdex Settings");
        std::process::exit(2);
    };
    let vault_path = vault_path.display().to_string();
    let vault = match Vault::open(&vault_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("glyphdex-mcp: cannot open dex {vault_path}: {e}");
            std::process::exit(2);
        }
    };
    eprintln!(
        "glyphdex-mcp: serving {} ({})",
        vault.root().display(),
        if read_only { "read-only" } else { "read-write" }
    );
    let type_rules = match args
        .iter()
        .position(|a| a == "--type-rules")
        .map(|i| args.get(i + 1))
    {
        // Without the flag, use the rules chosen in Glyphdex Settings.
        None => config.okf_type_rules(),
        Some(None) => {
            eprintln!("glyphdex-mcp: --type-rules needs a file");
            std::process::exit(2);
        }
        Some(Some(p)) => match tools::load_type_rules(std::path::Path::new(p)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("glyphdex-mcp: --type-rules {p}: {e}");
                std::process::exit(2);
            }
        },
    };
    let mut blocked = config.agent_blocked_folders.clone();
    for (i, a) in args.iter().enumerate() {
        if a == "--blocked-folder" {
            match args.get(i + 1) {
                Some(f) => blocked.push(f.clone()),
                None => {
                    eprintln!("glyphdex-mcp: --blocked-folder needs a folder");
                    std::process::exit(2);
                }
            }
        }
    }
    let privacy = privacy::Privacy::new(blocked);
    if !privacy.is_empty() {
        eprintln!(
            "glyphdex-mcp: hiding {} folder(s) from agents",
            privacy.folders().len()
        );
    }
    let mut server = protocol::Server::new(
        tools::Tools::new(vault, read_only)
            .with_type_rules(type_rules)
            .with_privacy(privacy),
    );
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(&line)
            && writeln!(stdout, "{reply}")
                .and_then(|()| stdout.flush())
                .is_err()
        {
            break;
        }
    }
}
