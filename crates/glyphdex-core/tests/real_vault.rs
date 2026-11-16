//! Real-data checks over a real Obsidian vault. Read-only on the vault.
//!
//! Run with: `cargo test -p glyphdex-core --test real_vault -- --ignored --nocapture`
//! The vault path comes from `GLYPHDEX_REAL_VAULT`, defaulting to the author's
//! vault; the index DB goes to `$KIROCREW_SCRATCH` (or the system temp dir).

use std::path::PathBuf;

use chrono::{NaiveDate, Weekday};
use glyphdex_core::{Index, Note, Vault};

fn vault_path() -> Option<PathBuf> {
    let p = std::env::var_os("GLYPHDEX_REAL_VAULT").map_or_else(
        || PathBuf::from("/Users/ascorti/workspaces/archi_doc/notes"),
        PathBuf::from,
    );
    p.is_dir().then_some(p)
}

/// Independent line-based counts, to compare with the parser's.
fn naive_counts(src: &str) -> (usize, usize, usize) {
    let mut boxes = 0;
    let mut due = 0;
    for l in src.lines() {
        let t = l.trim_start();
        let b = t.as_bytes();
        if b.len() > 4
            && matches!(b[0], b'-' | b'*')
            && b[1] == b' '
            && b[2] == b'['
            && b[4] == b']'
        {
            boxes += 1;
        }
        due += l.matches('📅').count();
    }
    (boxes, due, src.matches("[[").count())
}

#[test]
#[ignore = "needs the real vault; run explicitly"]
fn real_vault_round_trip_counts_and_queries() {
    let Some(path) = vault_path() else {
        eprintln!("real vault not found, skipping");
        return;
    };
    let vault = Vault::open(&path).unwrap();
    let files = vault.scan().unwrap();

    let (mut notes, mut unreadable) = (0, Vec::new());
    let (mut open, mut done, mut with_due, mut links, mut embeds, mut tags) = (0, 0, 0, 0, 0, 0);
    let (mut naive_boxes, mut naive_due, mut naive_links) = (0, 0, 0);
    let (mut notes_with_tasks, mut with_fm, mut bad_fm, mut canvases, mut diagrams, mut crlf) =
        (0, 0, 0, 0, 0, 0);
    for f in &files {
        let src = match vault.read(&f.rel) {
            Ok(s) => s,
            Err(e) => {
                unreadable.push((f.rel.clone(), e.to_string()));
                continue;
            }
        };
        notes += 1;
        let note = Note::parse(&src);
        // (a) byte-identical write-back for every note.
        assert_eq!(note.serialize(), src, "round trip differs: {}", f.rel);
        crlf += usize::from(src.contains("\r\n"));
        if let Some(fm) = &note.frontmatter {
            with_fm += 1;
            bad_fm += usize::from(!fm.valid);
            canvases += fm.canvases.len();
        }
        diagrams += note
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, glyphdex_core::BlockKind::Diagram(_)))
            .count();
        if !note.tasks.is_empty() {
            notes_with_tasks += 1;
        }
        for t in &note.tasks {
            if t.state.is_open() {
                open += 1;
            } else {
                done += 1;
            }
            with_due += usize::from(t.due.is_some());
        }
        embeds += note.links.iter().filter(|l| l.embed).count();
        links += note.links.len();
        tags += note.tags.len();
        let (b, d, l) = naive_counts(&src);
        naive_boxes += b;
        naive_due += d;
        naive_links += l;
    }
    println!("--- extraction (parser) ---");
    println!(
        "notes parsed        {notes} of {} scanned, unreadable: {unreadable:?}",
        files.len()
    );
    println!(
        "tasks               {} in {notes_with_tasks} notes (open {open}, done/cancelled {done})",
        open + done
    );
    println!("tasks with due      {with_due}");
    println!("wikilinks           {links} (embeds among them: {embeds})");
    println!("tags                {tags}");
    println!(
        "frontmatter         {with_fm} notes ({bad_fm} not valid YAML), canvases payloads {canvases}"
    );
    println!("mermaid/plantuml    {diagrams} blocks; notes with CRLF: {crlf}");
    println!("--- independent line scan (baseline style) ---");
    println!(
        "checkbox lines {naive_boxes}, due markers {naive_due}, '[[' occurrences {naive_links}"
    );

    // Index into the scratch dir, never the vault.
    let scratch =
        std::env::var_os("KIROCREW_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let db = scratch.join("glyphdex-real-vault-index.db");
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    let mut ix = Index::open(&db).unwrap();
    assert!(ix.fts5_available());
    let t0 = std::time::Instant::now();
    let stats = ix.sync(&vault).unwrap();
    println!("--- index ({} SQLite, FTS5 on) ---", ix.sqlite_version());
    println!("sync {:?}: {stats:?}", t0.elapsed());
    let c = ix.counts().unwrap();
    println!("{c:?}");
    assert_eq!(c.notes, notes);
    assert_eq!(
        (c.tasks_open + c.tasks_done, c.links, c.tags),
        (open + done, links, tags)
    );
    let again = ix.sync(&vault).unwrap();
    assert_eq!(
        (again.added, again.updated, again.removed, again.unchanged),
        (0, 0, 0, notes)
    );

    // Most linked-to note, with context.
    let mut best = (0, String::new());
    for f in &files {
        let n = ix.backlinks(&f.rel).unwrap().len();
        if n > best.0 {
            best = (n, f.rel.clone());
        }
    }
    let bl = ix.backlinks(&best.1).unwrap();
    println!(
        "--- backlinks: most linked note '{}' has {} ---",
        best.1,
        bl.len()
    );
    for b in bl.iter().take(3) {
        println!("  {}:{}  {}", b.source_path, b.line, b.context);
    }
    assert!(best.0 > 0);

    for q in ["design factory", "kiro mcp", "capability"] {
        let hits = ix.search(q, 3).unwrap();
        println!("--- search '{q}': {} top hits ---", hits.len());
        for h in &hits {
            println!(
                "  {:.2} {}  {}",
                h.rank,
                h.path,
                h.snippet.replace('\n', " ")
            );
        }
        assert!(!hits.is_empty(), "no hits for {q}");
    }

    let now = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
    for (name, first) in [("Sunday", Weekday::Sun), ("Monday", Weekday::Mon)] {
        let b = ix.task_buckets(now, first).unwrap();
        println!(
            "--- tasks as of {now}, week starts {name}: overdue {}, today {}, this week {}, backlog {}, done last week {} ---",
            b.overdue.len(),
            b.due_today.len(),
            b.this_week.len(),
            b.backlog.len(),
            b.done_last_week.len()
        );
    }
    // A date inside the data, so the done bucket is non-trivial.
    let probe = NaiveDate::from_ymd_opt(2025, 2, 26).unwrap();
    let b = ix.task_buckets(probe, Weekday::Sun).unwrap();
    println!(
        "--- tasks as of {probe} (Sunday start): overdue {}, today {}, this week {}, backlog {}, done last week {} ---",
        b.overdue.len(),
        b.due_today.len(),
        b.this_week.len(),
        b.backlog.len(),
        b.done_last_week.len()
    );
    // Only 16 tasks are open in this vault, so just the done bucket is data-rich.
    assert!(!b.done_last_week.is_empty());
}
