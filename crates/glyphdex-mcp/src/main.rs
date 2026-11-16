//! glyphdex-mcp: an MCP server over stdio, so an AI assistant can create and
//! edit notes, tasks and drawings in a Glyphdex vault.
//!
//! Usage: `glyphdex-mcp --vault <path> [--read-only]` (or `GLYPHDEX_VAULT`).
//! Messages are newline-delimited JSON-RPC 2.0 on stdin/stdout; logs go to
//! stderr. The running Glyphdex app picks up changes through its file
//! watcher.

mod protocol;
mod tools;

use std::io::{BufRead, Write};

use glyphdex_core::Vault;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("usage: glyphdex-mcp --vault <path> [--read-only]   (or set GLYPHDEX_VAULT)");
        return;
    }
    let read_only = args.iter().any(|a| a == "--read-only");
    let vault_path = args
        .iter()
        .position(|a| a == "--vault")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| std::env::var("GLYPHDEX_VAULT").ok());
    let Some(vault_path) = vault_path else {
        eprintln!("glyphdex-mcp: pass --vault <path> or set GLYPHDEX_VAULT");
        std::process::exit(2);
    };
    let vault = match Vault::open(&vault_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("glyphdex-mcp: cannot open vault {vault_path}: {e}");
            std::process::exit(2);
        }
    };
    eprintln!(
        "glyphdex-mcp: serving {} ({})",
        vault.root().display(),
        if read_only { "read-only" } else { "read-write" }
    );
    let mut server = protocol::Server::new(tools::Tools::new(vault, read_only));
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
