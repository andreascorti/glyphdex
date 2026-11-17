//! "Mark as verified": the pure part (OKF plan section 3).
//!
//! A verification is `{by: human:<id>, at: <instant>}` appended to the
//! `verified` list. It goes into the note's own frontmatter only when the
//! note already has OKF frontmatter (a `type` or `generated` key); any other
//! note keeps its bytes and gets the entry in its sidecar. Earlier entries are
//! never replaced and unknown keys are kept.

use std::io;
use std::ops::Range;

use glyphdex_core::Vault;
use glyphdex_core::note::Note;
use glyphdex_core::okf::{Sidecar, Stamp};
use serde_yaml_ng::{Mapping, Value};

/// The frontmatter mapping of `text` and where its YAML sits, when the note
/// has a valid frontmatter block.
fn frontmatter_map(text: &str) -> Option<(Mapping, Range<usize>)> {
    let note = Note::parse(text);
    let fm = note.frontmatter.as_ref().filter(|f| f.valid)?;
    match serde_yaml_ng::from_str::<Value>(&text[fm.yaml.clone()]).ok()? {
        Value::Mapping(m) => Some((m, fm.yaml.clone())),
        _ => None,
    }
}

/// True when the note already carries OKF frontmatter: a `type` or a
/// `generated` key in a valid frontmatter block.
pub fn has_okf_frontmatter(text: &str) -> bool {
    frontmatter_map(text)
        .is_some_and(|(m, _)| m.contains_key("type") || m.contains_key("generated"))
}

/// Byte range, within `yaml`, of the top level `verified` key and its value.
/// Trailing blank lines are left out so they stay where they are.
fn verified_span(yaml: &str) -> Option<Range<usize>> {
    let mut start = None;
    let mut end = 0;
    let mut pos = 0;
    for line in yaml.split_inclusive('\n') {
        let next = pos + line.len();
        let body = line.trim_end_matches(['\n', '\r']);
        match start {
            None => {
                if body
                    .strip_prefix("verified")
                    .is_some_and(|r| r.trim_start().starts_with(':'))
                {
                    start = Some(pos);
                    end = next;
                }
            }
            Some(_) => {
                // Still the value: indented, a block sequence item at column 0,
                // the closing bracket of a multi line flow value, or blank.
                let part = body.is_empty()
                    || body.starts_with([' ', '\t', '-', ']', '}'])
                    || body.trim().is_empty();
                if !part {
                    break;
                }
                if !body.trim().is_empty() {
                    end = next;
                }
            }
        }
        pos = next;
    }
    start.map(|s| s..end)
}

/// `text` with one verification appended in its own frontmatter. Only the
/// `verified` key changes; every other byte stays. Errors when the note has no
/// valid frontmatter or `verified` has a shape that is not a mapping or a list.
pub fn add_verification(text: &str, by: &str, at: &str) -> Result<String, String> {
    let (map, yaml_range) = frontmatter_map(text).ok_or("the note has no valid frontmatter")?;
    let yaml = &text[yaml_range.clone()];

    let mut entry = Mapping::new();
    entry.insert("by".into(), Value::String(by.to_string()));
    entry.insert("at".into(), Value::String(at.to_string()));
    let (mut list, before) = match map.get("verified") {
        None => (Vec::new(), 0),
        Some(Value::Sequence(s)) => (s.clone(), s.len()),
        Some(m @ Value::Mapping(_)) => (vec![m.clone()], 1),
        Some(_) => return Err("`verified` is neither a mapping nor a list".into()),
    };
    list.push(Value::Mapping(entry));
    let mut one = Mapping::new();
    one.insert("verified".into(), Value::Sequence(list));
    let mut block = serde_yaml_ng::to_string(&Value::Mapping(one)).map_err(|e| e.to_string())?;
    if yaml.contains("\r\n") {
        block = block.replace('\n', "\r\n");
    }

    let new_yaml = match verified_span(yaml) {
        Some(span) => format!("{}{}{}", &yaml[..span.start], block, &yaml[span.end..]),
        None => {
            let nl = if yaml.contains("\r\n") { "\r\n" } else { "\n" };
            let sep = if yaml.is_empty() || yaml.ends_with('\n') {
                ""
            } else {
                nl
            };
            format!("{yaml}{sep}{block}")
        }
    };
    let out = format!(
        "{}{}{}",
        &text[..yaml_range.start],
        new_yaml,
        &text[yaml_range.end..]
    );

    // Guard: only `verified` changed and it grew by exactly one entry.
    let (after, _) = frontmatter_map(&out).ok_or("the edit would break the frontmatter")?;
    let grew = matches!(after.get("verified"), Some(Value::Sequence(s)) if s.len() == before + 1);
    let others_same = map
        .iter()
        .filter(|(k, _)| k.as_str() != Some("verified"))
        .all(|(k, v)| after.get(k) == Some(v))
        && after.len() == map.len() + usize::from(!map.contains_key("verified"));
    if !grew || !others_same {
        return Err("the edit would change more than `verified`".into());
    }
    Ok(out)
}

/// Where a verification went.
#[derive(Debug, PartialEq, Eq)]
pub enum Placed {
    /// The note's own frontmatter: the caller writes this full text.
    Frontmatter(String),
    /// The sidecar, already saved. The note is untouched.
    Sidecar,
}

/// Records `by` / `at` for the note at `rel` whose current text is `text`.
/// The frontmatter case only computes the new text (the caller saves it
/// through the editing session); the sidecar case saves the sidecar.
pub fn mark_verified(
    vault: &Vault,
    rel: &str,
    text: &str,
    by: &str,
    at: &str,
) -> Result<Placed, String> {
    if has_okf_frontmatter(text) {
        return add_verification(text, by, at).map(Placed::Frontmatter);
    }
    let mut sc = Sidecar::load(vault, rel).map_err(|e| e.to_string())?;
    // Appended, never replaced: `Sidecar::set_verified` would drop an earlier
    // entry of the same verifier.
    sc.verified.push(Stamp {
        by: by.to_string(),
        at: Some(at.to_string()),
    });
    sc.record_event(at, by, "verified", "");
    sc.save(vault, rel).map_err(|e: io::Error| e.to_string())?;
    Ok(Placed::Sidecar)
}

/// The smallest single replacement turning `old` into `new`: the byte range
/// of `old` to replace and the text to put there. Used to make a whole note
/// change one undo step without moving the caret far.
pub fn minimal_edit<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let mut p = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !(old.is_char_boundary(p) && new.is_char_boundary(p)) {
        p -= 1;
    }
    let max = old.len().min(new.len()) - p;
    let mut s = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(max)
        .take_while(|(a, b)| a == b)
        .count();
    while !(old.is_char_boundary(old.len() - s) && new.is_char_boundary(new.len() - s)) {
        s -= 1;
    }
    (p..old.len() - s, &new[p..new.len() - s])
}

#[cfg(test)]
mod tests {
    use super::*;

    const BY: &str = "human:ana";
    const AT: &str = "2026-11-17T14:35:00+01:00";

    fn verified_of(text: &str) -> Vec<(String, String)> {
        let (m, _) = frontmatter_map(text).unwrap();
        match m.get("verified") {
            Some(Value::Sequence(s)) => s
                .iter()
                .map(|e| {
                    (
                        e["by"].as_str().unwrap().to_string(),
                        e["at"].as_str().unwrap().to_string(),
                    )
                })
                .collect(),
            other => panic!("not a list: {other:?}"),
        }
    }

    #[test]
    fn okf_frontmatter_means_a_type_or_generated_key() {
        assert!(has_okf_frontmatter("---\ntype: Note\n---\nbody\n"));
        assert!(has_okf_frontmatter(
            "---\ngenerated: {by: a/1, at: 2026-01-01T00:00:00Z}\n---\n"
        ));
        assert!(!has_okf_frontmatter("---\ntags: [a]\n---\nbody\n"));
        assert!(!has_okf_frontmatter("plain\n"));
        assert!(!has_okf_frontmatter("---\ntype: [unclosed\n---\n"));
    }

    #[test]
    fn a_note_with_okf_frontmatter_gets_the_entry_and_nothing_else_changes() {
        let src = "---\n# keep me\nzeta: 1\ntype: Note\nstatus: draft\nalpha:\n  x: [1, 2]\n---\n\n# Body\n\ntext\n";
        let out = add_verification(src, BY, AT).unwrap();
        assert_eq!(verified_of(&out), [(BY.to_string(), AT.to_string())]);
        // Every original byte is still there, in order, around the new key.
        assert!(out.starts_with(
            "---\n# keep me\nzeta: 1\ntype: Note\nstatus: draft\nalpha:\n  x: [1, 2]\n"
        ));
        assert!(out.ends_with("---\n\n# Body\n\ntext\n"));
        // Each call adds exactly one entry and never replaces an earlier one.
        let again = add_verification(&out, "human:bo", "2026-11-18T09:00:00+01:00").unwrap();
        let twice = add_verification(&again, BY, "2026-11-19T09:00:00+01:00").unwrap();
        let got = verified_of(&twice);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], (BY.to_string(), AT.to_string()));
        assert_eq!(got[1].0, "human:bo");
        assert_eq!(got[2].0, BY, "same verifier again: a new entry");
        assert!(twice.contains("# keep me") && twice.contains("alpha:\n  x: [1, 2]"));
    }

    #[test]
    fn a_bare_verified_mapping_becomes_a_list_and_unknown_keys_stay() {
        let src = "---\ntype: Note\nverified: { by: human:old, at: 2026-06-25T09:00:00Z, note: ok }\nzeta: keep\n---\nbody\n";
        let out = add_verification(src, BY, AT).unwrap();
        let (m, _) = frontmatter_map(&out).unwrap();
        let list = m["verified"].as_sequence().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["by"].as_str(), Some("human:old"));
        assert_eq!(
            list[0]["note"].as_str(),
            Some("ok"),
            "unknown key in entry kept"
        );
        assert_eq!(list[1]["by"].as_str(), Some(BY));
        assert_eq!(m["zeta"].as_str(), Some("keep"));
        assert!(out.ends_with("zeta: keep\n---\nbody\n"), "{out}");
    }

    #[test]
    fn a_block_list_in_the_middle_is_replaced_in_place() {
        let src = "---\ntype: Note\nverified:\n- by: human:old\n  at: 2026-06-25T09:00:00Z\n\nzeta: 1\n---\nb\n";
        let out = add_verification(src, BY, AT).unwrap();
        assert_eq!(verified_of(&out).len(), 2);
        assert!(
            out.contains("\n\nzeta: 1\n---\nb\n"),
            "blank line kept: {out}"
        );
    }

    #[test]
    fn crlf_notes_stay_crlf_and_odd_shapes_are_refused() {
        let src = "---\r\ntype: Note\r\n---\r\nbody\r\n";
        let out = add_verification(src, BY, AT).unwrap();
        assert!(!out.replace("\r\n", "").contains('\n'), "{out:?}");
        assert_eq!(verified_of(&out).len(), 1);
        assert!(add_verification("---\ntype: Note\nverified: true\n---\n", BY, AT).is_err());
        assert!(add_verification("no frontmatter\n", BY, AT).is_err());
    }

    #[test]
    fn a_plain_note_keeps_its_bytes_and_the_sidecar_gets_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        for (rel, text) in [
            ("Plain.md", "# Plain\n\nbody\n"),
            ("Tagged.md", "---\ntags: [a]\n---\nbody\n"),
        ] {
            v.write_atomic(rel, text).unwrap();
            let p = mark_verified(&v, rel, text, BY, AT).unwrap();
            assert_eq!(p, Placed::Sidecar);
            let p = mark_verified(&v, rel, text, BY, "2026-11-18T09:00:00+01:00").unwrap();
            assert_eq!(p, Placed::Sidecar);
            assert_eq!(v.read(rel).unwrap(), text, "note bytes untouched");
            let sc = Sidecar::load(&v, rel).unwrap();
            assert_eq!(sc.verified.len(), 2, "one entry per call, none replaced");
            assert_eq!(sc.events.iter().filter(|e| e.kind == "verified").count(), 2);
        }
    }

    #[test]
    fn an_okf_note_is_not_given_a_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let text = "---\ntype: Note\n---\nb\n";
        v.write_atomic("N.md", text).unwrap();
        let Placed::Frontmatter(new) = mark_verified(&v, "N.md", text, BY, AT).unwrap() else {
            panic!("expected frontmatter");
        };
        assert_eq!(verified_of(&new).len(), 1);
        assert!(!dir.path().join(".glyphdex/okf/N.md.json").exists());
    }

    #[test]
    fn minimal_edit_replaces_only_what_differs() {
        let cases = [
            ("abc", "abc"),
            ("abcdef", "abXdef"),
            ("", "new"),
            ("gone", ""),
            ("a\u{e9}b", "a\u{e8}b"),
            ("aaa", "aaaa"),
            (
                "---\nx: 1\n---\nbody\n",
                "---\nx: 1\nverified: []\n---\nbody\n",
            ),
        ];
        for (old, new) in cases {
            let (r, t) = minimal_edit(old, new);
            let mut applied = old.to_string();
            applied.replace_range(r, t);
            assert_eq!(applied, new, "{old:?} -> {new:?}");
        }
        let (r, t) = minimal_edit("abcdef", "abXdef");
        assert_eq!((r, t), (2..3, "X"));
    }
}
