//! glyphdex-mcp: the Glyphdex MCP server as a library, so the stdio binary and
//! the app (HTTP, ADR 0012) serve the same tools.

pub mod graph_tools;
pub mod http;
pub mod mapping;
pub mod privacy;
pub mod protocol;
pub mod provenance;
pub mod report_tools;
pub mod tools;

use glyphdex_core::Vault;
use glyphdex_core::config::Config;

/// The server for `vault` with the privacy folders, OKF type rules and
/// provenance settings of `config`: what the app serves over HTTP.
pub fn server_from_config(vault: Vault, config: &Config, read_only: bool) -> protocol::Server {
    protocol::Server::new(
        tools::Tools::new(vault, read_only)
            .with_type_rules(config.okf_type_rules())
            .with_privacy(privacy::Privacy::new(config.agent_blocked_folders.clone())),
    )
}
