//! Integration on the dex copy (`$KIROCREW_SCRATCH/dex-copy`). Skipped with a
//! message when it is absent. Never writes into it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use glyphdex_core::links::resolve_link;
use glyphdex_core::{Note, Vault};
use glyphdex_graph::mentions::{MentionOptions, find_unlinked_mentions};
use glyphdex_graph::similar::Similarity;

fn dex_copy() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var("KIROCREW_SCRATCH").ok()?).join("dex-copy");
    if p.is_dir() {
        Some(p)
    } else {
        eprintln!("skipped: no dex copy at {}", p.display());
        None
    }
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.insert(p.clone(), fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

#[test]
fn mentions_and_similarity_run_on_the_dex_without_touching_it() {
    let Some(root) = dex_copy() else { return };
    let before = snapshot(&root);
    let v = Vault::open(&root).unwrap();
    let t = Instant::now();
    let mentions = find_unlinked_mentions(&v, &MentionOptions::default());
    let t_mentions = t.elapsed();
    let sim = Similarity::build(&v);
    let files = v.scan().unwrap();
    let t_build = t.elapsed();
    for f in &files {
        let _ = sim.related(&f.rel, 10);
    }
    eprintln!(
        "{} notes, {} mentions, mentions {:?}, similarity build {:?}, total {:?}",
        files.len(),
        mentions.len(),
        t_mentions,
        t_build - t_mentions,
        t.elapsed()
    );
    for m in &mentions {
        let text = v.read(&m.source).unwrap();
        assert!(
            text[m.range.clone()]
                .to_lowercase()
                .starts_with(&m.title.to_lowercase())
        );
        assert!(text.contains(&m.evidence));
        assert!(m.evidence.len() <= 420);
    }
    assert_eq!(
        snapshot(&root),
        before,
        "the dex copy must stay byte identical"
    );
}

#[test]
fn similarity_ranks_written_links_far_above_chance() {
    let Some(root) = dex_copy() else { return };
    let v = Vault::open(&root).unwrap();
    let files = v.scan().unwrap();
    let sim = Similarity::build(&v);
    let n = files.len();
    let (mut pairs, mut hits10, mut hits20) = (0usize, 0usize, 0usize);
    let mut notes_with_links = 0;
    for f in &files {
        let note = Note::parse(&v.read(&f.rel).unwrap());
        let mut targets: Vec<usize> = note
            .links
            .iter()
            .filter_map(|l| resolve_link(&files, &l.target))
            .filter(|&i| files[i].rel != f.rel)
            .collect();
        targets.sort_unstable();
        targets.dedup();
        if targets.is_empty() {
            continue;
        }
        notes_with_links += 1;
        let top: Vec<String> = sim
            .related(&f.rel, 20)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        for t in targets {
            pairs += 1;
            let pos = top.iter().position(|p| *p == files[t].rel);
            hits10 += usize::from(pos.is_some_and(|p| p < 10));
            hits20 += usize::from(pos.is_some());
        }
    }
    let rate = hits10 as f64 / pairs as f64;
    let chance = 10.0 / (n as f64 - 1.0);
    eprintln!(
        "SIMILARITY: {notes_with_links} notes with links, {pairs} linked pairs, top10 hit rate {:.1}% (chance {:.1}%, {:.1}x), top20 {:.1}%",
        rate * 100.0,
        chance * 100.0,
        rate / chance,
        hits20 as f64 / pairs as f64 * 100.0
    );
    assert!(pairs >= 20, "too few linked pairs to evaluate");
    assert!(
        rate > 5.0 * chance,
        "hit rate {rate} is not clearly above chance {chance}"
    );
}

/// Prints 40 evenly spaced mentions for a human to judge precision.
/// `cargo test -p glyphdex-graph --test suggest_dex -- --ignored --nocapture`
#[test]
#[ignore]
fn print_mention_samples() {
    let Some(root) = dex_copy() else { return };
    let v = Vault::open(&root).unwrap();
    let m = find_unlinked_mentions(&v, &MentionOptions::default());
    println!("TOTAL MENTIONS: {}", m.len());
    let mut per: BTreeMap<&str, usize> = BTreeMap::new();
    for x in &m {
        *per.entry(x.title.as_str()).or_default() += 1;
    }
    let mut per: Vec<_> = per.into_iter().collect();
    per.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    println!("MOST SUGGESTED TITLES: {:?}", &per[..per.len().min(25)]);
    let step = (m.len() as f64 / 40.0).max(1.0);
    for k in 0..40.min(m.len()) {
        let m = &m[(k as f64 * step) as usize];
        println!(
            "#{k:02} [{}] -> [[{}]]\n    {}",
            m.source,
            m.title,
            m.evidence.replace('\n', " ")
        );
    }
}
