//! End to end over stdio: the real binary against a copy of the real dex.
//! Only read tools and the dry run planner are called, with `--read-only`,
//! and the copy must be byte identical afterwards. Skipped when the copy is
//! absent (`$KIROCREW_SCRATCH/dex-copy`).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn snapshot(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    let mut es: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        if p.is_dir() {
            snapshot(&p, out);
        } else {
            out.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
}

struct Server {
    child: std::process::Child,
    out: BufReader<std::process::ChildStdout>,
    next: u64,
}

impl Server {
    fn start(dex: &Path, extra: &[&str], home: &Path) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_glyphdex-mcp"))
            .arg("--dex")
            .arg(dex)
            .args(extra)
            .env("HOME", home)
            .env_remove("GLYPHDEX_DEX")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            out,
            next: 1,
        }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], id);
        v
    }

    /// The text of a tool result and whether it was an error.
    fn tool(&mut self, name: &str, args: Value) -> (String, bool) {
        let v = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        let r = &v["result"];
        (
            r["content"][0]["text"].as_str().unwrap().to_string(),
            r["isError"].as_bool().unwrap(),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

#[test]
fn graph_tools_over_stdio_on_the_dex_copy() {
    let Some(scratch) = std::env::var_os("KIROCREW_SCRATCH") else {
        eprintln!("skipped: KIROCREW_SCRATCH is not set");
        return;
    };
    let dex = PathBuf::from(scratch).join("dex-copy");
    if !dex.is_dir() {
        eprintln!("skipped: {} is absent", dex.display());
        return;
    }
    let mut before = Vec::new();
    snapshot(&dex, &mut before);
    let home = tempfile::tempdir().unwrap();
    {
        let blocked = "02 Meeting Notes";
        let mut s = Server::start(
            &dex,
            &["--read-only", "--blocked-folder", blocked],
            home.path(),
        );
        let init = s.rpc("initialize", json!({"protocolVersion": "2025-06-18"}));
        assert_eq!(init["result"]["serverInfo"]["name"], "glyphdex");
        let list = s.rpc("tools/list", json!({}));
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), 16, "{names:?}");
        for n in [
            "graph_overview",
            "graph_neighbors",
            "graph_unlinked_mentions",
            "graph_similar",
            "graph_propose",
            "graph_mapping_plan",
            "graph_mapping_mark",
        ] {
            assert!(names.contains(&n), "{n}");
        }

        let (o, err) = s.tool("graph_overview", json!({}));
        assert!(!err, "{o}");
        assert!(
            o.starts_with("notes\t") && o.contains("top hubs by link degree"),
            "{o}"
        );
        assert!(!o.contains(blocked), "{o}");
        let hub = o
            .lines()
            .skip_while(|l| !l.starts_with("degree\tnote"))
            .nth(1)
            .and_then(|l| l.split('\t').nth(1))
            .expect("a hub")
            .to_string();

        let (n, err) = s.tool("graph_neighbors", json!({"note": hub, "depth": 2}));
        assert!(!err && !n.contains(blocked), "{n}");
        let (m, err) = s.tool("graph_unlinked_mentions", json!({"note": hub}));
        assert!(!err && !m.contains(blocked), "{m}");
        let (sim, err) = s.tool("graph_similar", json!({"note": hub, "k": 5}));
        assert!(!err && !sim.contains(blocked), "{sim}");
        let (plan, err) = s.tool(
            "graph_mapping_plan",
            json!({"max_jobs": 15, "budget_tokens": 5_000_000}),
        );
        assert!(!err, "{plan}");
        assert!(
            plan.contains("dry run") && plan.contains("total\t") && !plan.contains(blocked),
            "{plan}"
        );
        assert!(
            plan.lines().filter(|l| l.starts_with('J')).count() <= 15,
            "{plan}"
        );

        // The blocked folder is closed on the standard tools too.
        let (e, err) = s.tool("read_note", json!({"path": format!("{blocked}/anything")}));
        assert!(err && e.contains("private"), "{e}");
        let (l, err) = s.tool("list_notes", json!({"limit": 1000}));
        assert!(!err && !l.contains(blocked), "no blocked path listed");
        // Writes are refused read-only and the family has no link editor.
        let (e, err) = s.tool("graph_mapping_mark", json!({"paths": [hub]}));
        assert!(err && e.contains("read-only"), "{e}");
    }
    let mut after = Vec::new();
    snapshot(&dex, &mut after);
    assert!(before == after, "the dex copy changed");
}
