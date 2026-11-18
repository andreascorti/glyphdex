//! `glyphdex --clean <dex> [--apply]`: apply the safe part of the suggestions
//! to a dex without opening a window. Without `--apply` nothing is written.
//!
//! Safe means: unlinked mentions and related notes above a confidence floor,
//! each applied through the same code as the Suggestions page (`apply_accept`,
//! one place changed, atomic write), and each result checked against the
//! original: a mention may only gain `[[` `]]` around its own text, a related
//! link may only append. A note that fails the check is put back as it was.
//! The rest stays pending in the proposal store for review in the app.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use glyphdex_core::{Note, Vault};
use glyphdex_graph::accept::{AcceptOutcome, apply_accept};
use glyphdex_graph::proposals::{Filter, Kind, ProposalDraft, ProposalStore, Status};

use crate::suggestions::{
    RELATED_MIN_SCORE, RELATED_PER_NOTE, mention_drafts, related_drafts, store_drafts,
};

pub const DEFAULT_MIN_LINK: f32 = 0.7;
/// Related notes are off by default: on this dex short notes sharing boilerplate
/// (an Excalidraw warning, an image embed) scored as high as real neighbours,
/// so they are reviewed one by one in the app. `--min-related 0.8` turns them on.
pub const DEFAULT_MIN_RELATED: f32 = 2.0;

#[derive(Debug, Clone)]
pub struct Options {
    pub apply: bool,
    /// Only reject the pending suggestions below `suggestions::NOISE_BELOW`.
    pub reject_low: bool,
    pub min_link: f32,
    pub min_related: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            apply: false,
            reject_low: false,
            min_link: DEFAULT_MIN_LINK,
            min_related: DEFAULT_MIN_RELATED,
        }
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub links_found: usize,
    pub related_found: usize,
    pub links_selected: usize,
    pub related_selected: usize,
    pub links_applied: usize,
    pub related_applied: usize,
    pub notes_changed: usize,
    pub skipped_stale: usize,
    pub reverted: Vec<String>,
    /// One line per change: note, kind, what.
    pub lines: Vec<String>,
}

impl Report {
    pub fn summary(&self, apply: bool) -> String {
        let mut s = format!(
            "found {} mentions and {} related notes; selected {} and {}\n",
            self.links_found, self.related_found, self.links_selected, self.related_selected
        );
        if apply {
            let _ = writeln!(
                s,
                "applied {} links and {} related entries in {} notes; {} stale, {} reverted by the check",
                self.links_applied,
                self.related_applied,
                self.notes_changed,
                self.skipped_stale,
                self.reverted.len()
            );
        } else {
            s.push_str("dry run: nothing was written\n");
        }
        s
    }
}

/// Whether `updated` is `original` plus one allowed edit. `Err` says why not.
pub fn check_edit(original: &str, updated: &str) -> Result<(), String> {
    if original == updated {
        return Ok(());
    }
    let (o, u) = (original.as_bytes(), updated.as_bytes());
    let mut p = o.iter().zip(u).take_while(|(a, b)| a == b).count();
    while !(original.is_char_boundary(p) && updated.is_char_boundary(p)) {
        p -= 1;
    }
    let max = o.len().min(u.len()) - p;
    let mut s = o
        .iter()
        .rev()
        .zip(u.iter().rev())
        .take(max)
        .take_while(|(a, b)| a == b)
        .count();
    while !(original.is_char_boundary(o.len() - s) && updated.is_char_boundary(u.len() - s)) {
        s -= 1;
    }
    let (o_mid, u_mid) = (&original[p..o.len() - s], &updated[p..u.len() - s]);
    // A mention became a link: `[[o_mid]]` or `[[Title|o_mid]]`.
    let wrapped = u_mid.strip_prefix("[[").and_then(|x| x.strip_suffix("]]"));
    if let Some(inner) = wrapped
        && !o_mid.is_empty()
        && (inner == o_mid
            || inner
                .rsplit_once('|')
                .is_some_and(|(_, alias)| alias == o_mid))
    {
        // Not inside other link syntax: `[text [[x]] more]`, `[t](url [[x]])`.
        let line_start = updated[..p].rfind('\n').map_or(0, |i| i + 1);
        let before = &updated[line_start..p];
        let after_end = u.len() - s;
        let line_end = updated[after_end..]
            .find('\n')
            .map_or(updated.len(), |i| after_end + i);
        let after = &updated[after_end..line_end];
        let depth = before.matches('[').count() as i64 - before.matches(']').count() as i64;
        let open_url = before
            .rfind("](")
            .is_some_and(|i| !before[i..].contains(')'));
        if depth != 0
            || open_url
            || before.ends_with('[')
            || after.starts_with(']')
            || after.starts_with('(')
            || before.matches('`').count() % 2 == 1
        {
            return Err("the mention sits inside other link or code syntax".into());
        }
        return Ok(());
    }
    // Text was only added (the Related section): nothing of the original is
    // replaced, and the added part holds only link lines and a heading.
    if o_mid.trim().is_empty() {
        let added_ok = u_mid
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .all(|l| l == "## Related" || l.starts_with("- [["));
        if added_ok {
            return Ok(());
        }
        return Err("added text is not a Related entry".into());
    }
    Err("the edit changes more than one link".into())
}

fn selected(d: &ProposalDraft, o: &Options) -> bool {
    match d.kind {
        Kind::Link => d.confidence >= o.min_link,
        Kind::Related => d.confidence >= o.min_related,
        _ => false,
    }
}

pub fn run(dex: &Path, o: &Options) -> std::io::Result<Report> {
    let vault = Vault::open(dex)?;
    if o.reject_low {
        let mut r = Report::default();
        let store = ProposalStore::open(dex)?;
        let ids = crate::suggestions::noise(&store.load()?.proposals);
        r.lines.push(format!(
            "{} pending suggestions scored below {}",
            ids.len(),
            crate::suggestions::NOISE_BELOW
        ));
        if o.apply {
            store.set_status_many(&ids, Status::Rejected, None)?;
            r.lines.push(format!("rejected {}", ids.len()));
        } else {
            r.lines.push("dry run: nothing was written".into());
        }
        return Ok(r);
    }
    let mut drafts = mention_drafts(&vault);
    let related = related_drafts(&vault, &drafts, RELATED_PER_NOTE, RELATED_MIN_SCORE);
    let mut r = Report {
        links_found: drafts.len(),
        related_found: related.len(),
        ..Report::default()
    };
    drafts.extend(related);
    let chosen: Vec<&ProposalDraft> = drafts.iter().filter(|d| selected(d, o)).collect();
    r.links_selected = chosen.iter().filter(|d| d.kind == Kind::Link).count();
    r.related_selected = chosen.iter().filter(|d| d.kind == Kind::Related).count();
    if !o.apply {
        for d in &chosen {
            r.lines.push(format!(
                "{:?} {} -> {} ({:.2}): {}",
                d.kind,
                d.source,
                d.target,
                d.confidence,
                d.evidence.replace('\n', " ")
            ));
        }
        return Ok(r);
    }
    // Everything goes in the store, so the rest can be reviewed in the app.
    let store = ProposalStore::open(dex)?;
    let ids: std::collections::HashSet<(Kind, String, String)> = chosen
        .iter()
        .map(|d| (d.kind, d.source.clone(), d.target.clone()))
        .collect();
    store_drafts(&store, drafts.clone())?;
    let pending = store.list(&Filter {
        status: Some(Status::Pending),
        include_low_confidence: true,
        ..Filter::default()
    })?;
    let mut per_note: BTreeMap<String, usize> = BTreeMap::new();
    for p in pending
        .into_iter()
        .filter(|p| ids.contains(&(p.kind, p.source.clone(), p.target.clone())))
    {
        match apply_accept(&vault, &store, &p) {
            Ok(AcceptOutcome::Applied {
                original, updated, ..
            }) => {
                if let Err(why) = check_edit(&original, &updated).and_then(|()| {
                    // The note must still parse and serialise as it is.
                    (Note::parse(&updated).serialize() == updated)
                        .then_some(())
                        .ok_or_else(|| "the note no longer round trips".to_string())
                }) {
                    vault.write_atomic(&p.source, &original)?;
                    let _ = store.set_status(&p.id, Status::Pending, None);
                    r.reverted.push(format!("{}: {why}", p.source));
                    continue;
                }
                *per_note.entry(p.source.clone()).or_default() += 1;
                if p.kind == Kind::Link {
                    r.links_applied += 1;
                } else {
                    r.related_applied += 1;
                }
                r.lines.push(format!(
                    "{:?} {} -> {}: {}",
                    p.kind,
                    p.source,
                    p.target,
                    p.evidence.replace('\n', " ")
                ));
            }
            Ok(AcceptOutcome::NoChange) => {}
            Ok(AcceptOutcome::Stale(_)) => r.skipped_stale += 1,
            Err(e) => r.reverted.push(format!("{}: {e}", p.source)),
        }
    }
    r.notes_changed = per_note.len();
    Ok(r)
}

/// Command line: `--clean <dex> [--apply] [--min-link 0.7] [--min-related 0.8]`.
pub fn main(args: &[std::ffi::OsString]) -> i32 {
    let mut dex = None;
    let mut o = Options::default();
    let mut it = args.iter().skip(2);
    while let Some(a) = it.next() {
        match a.to_string_lossy().as_ref() {
            "--apply" => o.apply = true,
            "--reject-low" => o.reject_low = true,
            "--min-link" | "--min-related" => {
                let Some(v) = it.next().and_then(|v| v.to_str()?.parse::<f32>().ok()) else {
                    eprintln!("glyphdex: {} needs a number", a.to_string_lossy());
                    return 2;
                };
                if a == "--min-link" {
                    o.min_link = v;
                } else {
                    o.min_related = v;
                }
            }
            _ => dex = Some(std::path::PathBuf::from(a)),
        }
    }
    let Some(dex) = dex else {
        eprintln!(
            "usage: glyphdex --clean <dex> [--apply] [--reject-low] [--min-link {DEFAULT_MIN_LINK}] [--min-related {DEFAULT_MIN_RELATED}]"
        );
        return 2;
    };
    match run(&dex, &o) {
        Ok(r) => {
            for l in &r.lines {
                println!("{l}");
            }
            for l in &r.reverted {
                println!("reverted: {l}");
            }
            if !o.reject_low {
                print!("{}", r.summary(o.apply));
            }
            0
        }
        Err(e) => {
            eprintln!("glyphdex: clean failed: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_mention_may_only_gain_brackets() {
        let a = "We use Cockpit daily.\n";
        assert!(check_edit(a, "We use [[Cockpit]] daily.\n").is_ok());
        assert!(check_edit(a, "We use [[Cockpit|cockpit]] daily.\n").is_err());
        let b = "We use cockpit daily.\n";
        assert!(check_edit(b, "We use [[Cockpit|cockpit]] daily.\n").is_ok());
        assert!(check_edit(a, "We use [[Other]] daily.\n").is_err());
        assert!(check_edit(a, "We use [[Cockpit]] often.\n").is_err());
        assert!(check_edit(a, a).is_ok());
        // Not inside other brackets, a link text, a url or inline code.
        let c = "- [x] [ai-skills df] go\n";
        assert!(check_edit(c, "- [x] [[[ai-skills]] df] go\n").is_err());
        let d = "see [LangChain](https://x.org) now\n";
        assert!(check_edit(d, "see [[[LangChain]]](https://x.org) now\n").is_err());
        let e = "run `Cockpit start` now\n";
        assert!(check_edit(e, "run `[[Cockpit]] start` now\n").is_err());
        let f = "[[3]](https://x.org/LangChain) end\n";
        assert!(check_edit(f, "[[3]](https://x.org/[[LangChain]]) end\n").is_err());
    }

    #[test]
    fn related_may_only_append_link_lines() {
        let a = "# T\n\ntext\n";
        assert!(check_edit(a, "# T\n\ntext\n\n## Related\n- [[X]]\n").is_ok());
        assert!(check_edit(a, "# T\n\ntext\n\n## Related\n- [[X]] why\n").is_ok());
        assert!(check_edit(a, "# T\n\ntext\n\n## Related\nrandom\n").is_err());
        let b = "# T\n\n## Related\n- [[A]]\n";
        assert!(check_edit(b, "# T\n\n## Related\n- [[A]]\n- [[B]]\n").is_ok());
        // Nothing of the original is dropped.
        assert!(check_edit(b, "# T\n\n## Related\n- [[B]]\n").is_err());
    }

    #[test]
    fn a_dry_run_writes_nothing_and_apply_changes_only_what_is_allowed() {
        let dir = std::env::temp_dir().join(format!("glyphdex-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let notes = [
            (
                "Cockpit Dashboard.md",
                "The cockpit dashboard shows status.\n",
            ),
            (
                "Release.md",
                "---\ntype: Note\n---\nWe check the Cockpit Dashboard before each release.\n\n```\nCockpit Dashboard in code stays\n```\n",
            ),
        ];
        for (n, t) in notes {
            std::fs::write(dir.join(n), t).unwrap();
        }
        let before: Vec<_> = notes
            .iter()
            .map(|(n, _)| std::fs::read(dir.join(n)).unwrap())
            .collect();
        let o = Options {
            min_link: 0.0,
            ..Options::default()
        };
        let r = run(&dir, &o).unwrap();
        assert_eq!(r.links_selected, 1, "{:?}", r.lines);
        for ((n, _), b) in notes.iter().zip(&before) {
            assert_eq!(&std::fs::read(dir.join(n)).unwrap(), b, "dry run");
        }
        assert!(!dir.join(".glyphdex").exists(), "dry run writes no store");
        let r = run(&dir, &Options { apply: true, ..o }).unwrap();
        assert_eq!(
            (r.links_applied, r.notes_changed),
            (1, 1),
            "{:?}",
            r.reverted
        );
        let rel = std::fs::read_to_string(dir.join("Release.md")).unwrap();
        assert!(rel.contains("check the [[Cockpit Dashboard]] before"));
        assert!(rel.contains("```\nCockpit Dashboard in code stays\n```"));
        assert!(rel.starts_with("---\ntype: Note\n---\n"));
        // A second run has nothing left to do.
        let again = run(
            &dir,
            &Options {
                apply: true,
                min_link: 0.0,
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(again.links_applied, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
