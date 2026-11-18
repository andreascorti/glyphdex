//! The MCP wire protocol, the parts a tools-only server needs: `initialize`,
//! `ping`, `tools/list` and `tools/call` over JSON-RPC 2.0. Notifications
//! (no `id`) get no reply.

use serde_json::{Value, json};

use crate::tools::{self, Tools};

/// Newest protocol revision this server implements; older ones a client asks
/// for are accepted as-is (the tool surface is the same).
const LATEST: &str = "2025-06-18";
const KNOWN: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

const INSTRUCTIONS: &str = "Glyphdex is the user's notes app. Their notes live in a dex: a folder of markdown notes (Obsidian-compatible). \
Use search_notes or list_notes before creating, to avoid duplicates. Tools only add: they never delete or rewrite existing text. \
Use [[Note title]] for links between notes. To connect notes, read with graph_overview, graph_neighbors, graph_unlinked_mentions and graph_similar, then record each connection with graph_propose (evidence copied verbatim from the note); the user reviews proposals and no note is changed. For diagrams the user may want to edit, use insert_drawing instead of ASCII art.";

pub struct Server {
    tools: Tools,
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

impl Server {
    pub fn new(tools: Tools) -> Self {
        Self { tools }
    }

    /// Handle one JSON-RPC message; `None` for notifications.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(error(&Value::Null, -32700, &format!("parse error: {e}")).to_string());
            }
        };
        self.handle(&msg).map(|v| v.to_string())
    }

    fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id")?.clone();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = asked.filter(|v| KNOWN.contains(v)).unwrap_or(LATEST);
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "glyphdex", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools::definitions()}),
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(error(&id, -32602, "tools/call needs `name`"));
                };
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let (text, is_error) = match self.tools.call(name, &args) {
                    Ok(t) => (t, false),
                    Err(e) => (e, true),
                };
                eprintln!(
                    "glyphdex-mcp: {name} -> {}",
                    if is_error { "error" } else { "ok" }
                );
                json!({"content": [{"type": "text", "text": text}], "isError": is_error})
            }
            other => return Some(error(&id, -32601, &format!("method not found: {other}"))),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> (tempfile::TempDir, Server) {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.md"), "# A\n").unwrap();
        let v = glyphdex_core::Vault::open(d.path()).unwrap();
        (d, Server::new(Tools::new(v, false)))
    }

    fn call(s: &mut Server, msg: Value) -> Value {
        serde_json::from_str(&s.handle_line(&msg.to_string()).expect("a reply")).unwrap()
    }

    #[test]
    fn handshake_list_and_call() {
        let (d, mut s) = server();
        let init = call(
            &mut s,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        let unknown = call(
            &mut s,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}),
        );
        assert_eq!(unknown["result"]["protocolVersion"], LATEST);
        assert!(
            s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
        let list = call(
            &mut s,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        );
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 16);
        let ok = call(
            &mut s,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"create_note","arguments":{"path":"B","content":"# B"}}}),
        );
        assert_eq!(ok["id"], 3);
        assert_eq!(ok["result"]["isError"], false);
        assert!(d.path().join("B.md").exists());
        let bad = call(
            &mut s,
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_note","arguments":{"path":"../x"}}}),
        );
        assert_eq!(
            bad["result"]["isError"], true,
            "tool errors are results, not protocol errors"
        );
    }

    #[test]
    fn protocol_errors() {
        let (_d, mut s) = server();
        assert_eq!(
            call(&mut s, json!({"jsonrpc":"2.0","id":1,"method":"nope"}))["error"]["code"],
            -32601
        );
        let parse: Value = serde_json::from_str(&s.handle_line("{not json").unwrap()).unwrap();
        assert_eq!(parse["error"]["code"], -32700);
        assert_eq!(
            call(&mut s, json!({"jsonrpc":"2.0","id":2,"method":"ping"}))["result"],
            json!({})
        );
    }
}
