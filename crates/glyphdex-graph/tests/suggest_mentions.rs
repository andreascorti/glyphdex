mod suggest_common;

use glyphdex_graph::mentions::{MentionOptions, find_unlinked_mentions};
use suggest_common::vault;

fn run(notes: &[(&str, &str)]) -> Vec<(String, String)> {
    let (_d, v) = vault(notes);
    find_unlinked_mentions(&v, &MentionOptions::default())
        .into_iter()
        .map(|m| (m.source, m.target))
        .collect()
}

fn pair(s: &str, t: &str) -> (String, String) {
    (s.to_string(), t.to_string())
}

#[test]
fn finds_a_plain_mention_with_range_and_sentence() {
    let (_d, v) = vault(&[
        ("Cockpit.md", "The cockpit."),
        (
            "a.md",
            "Intro line.\nWe ship the Cockpit next week. Then rest.\n",
        ),
    ]);
    let m = find_unlinked_mentions(&v, &MentionOptions::default());
    assert_eq!(m.len(), 1);
    let text = v.read("a.md").unwrap();
    assert_eq!(&text[m[0].range.clone()], "Cockpit");
    assert_eq!(m[0].evidence, "We ship the Cockpit next week.");
    assert!(text.contains(&m[0].evidence));
    assert_eq!(
        (
            m[0].source.as_str(),
            m[0].target.as_str(),
            m[0].title.as_str()
        ),
        ("a.md", "Cockpit.md", "Cockpit")
    );
}

#[test]
fn case_insensitive_with_word_boundaries() {
    let got = run(&[
        ("Cockpit.md", "x"),
        ("a.md", "the COCKPIT is here"),
        ("b.md", "the cockpitry and precockpit and cockpit_x"),
        ("c.md", "two cockpits ship"),
    ]);
    assert_eq!(
        got,
        vec![pair("a.md", "Cockpit.md"), pair("c.md", "Cockpit.md")]
    );
}

#[test]
fn skips_code_inline_code_links_urls_frontmatter() {
    let got = run(&[
        ("Cockpit.md", "x"),
        ("code.md", "```\nCockpit here\n```\n"),
        ("inline.md", "use `Cockpit` only"),
        ("wiki.md", "see [[Cockpit]] and ![[Cockpit]]"),
        ("mdlink.md", "see [Cockpit](https://x.y/z) now"),
        ("url.md", "see https://example.com/Cockpit/page now"),
        ("fm.md", "---\ntitle: Cockpit\n---\nnothing here\n"),
        ("html.md", "<a href=\"Cockpit\">x</a>"),
        ("ok.md", "- a bullet about Cockpit\n"),
    ]);
    assert_eq!(got, vec![pair("ok.md", "Cockpit.md")]);
}

#[test]
fn linked_notes_are_not_suggested_but_other_titles_are() {
    let got = run(&[
        ("Cockpit.md", "x"),
        ("Nevio.md", "x"),
        ("a.md", "Cockpit then [[Cockpit]] and Nevio"),
    ]);
    assert_eq!(got, vec![pair("a.md", "Nevio.md")]);
}

#[test]
fn only_the_first_occurrence_per_pair() {
    let (_d, v) = vault(&[("Cockpit.md", "x"), ("a.md", "Cockpit and Cockpit again")]);
    let m = find_unlinked_mentions(&v, &MentionOptions::default());
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].range, 0..7);
}

#[test]
fn noise_rules() {
    let got = run(&[
        ("1234.md", "x"),
        ("abc.md", "x"),
        ("Notes.md", "x"),
        ("Meeting.md", "x"),
        ("a.md", "1234 abc notes meeting"),
    ]);
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn no_self_mentions_and_ambiguous_titles_are_skipped() {
    let got = run(&[
        ("Cockpit.md", "Cockpit talks about itself"),
        ("x/Dup.md", "x"),
        ("y/Dup.md", "x"),
        ("a.md", "Dup and Cockpit"),
    ]);
    assert_eq!(got, vec![pair("a.md", "Cockpit.md")]);
}

#[test]
fn longest_title_wins_when_matches_overlap() {
    let got = run(&[
        ("Atlas.md", "x"),
        ("Atlas Core.md", "x"),
        ("a.md", "We use Atlas Core daily"),
        ("b.md", "We use Atlas daily"),
    ]);
    assert_eq!(
        got,
        vec![pair("a.md", "Atlas Core.md"), pair("b.md", "Atlas.md")]
    );
}

#[test]
fn unicode_titles() {
    let (_d, v) = vault(&[
        ("Café Société.md", "x"),
        ("設計図面.md", "x"),
        ("a.md", "On a parlé de CAFÉ SOCIÉTÉ hier.\n設計図面を見た。"),
        ("b.md", "pré-café sociétés"),
    ]);
    let m = find_unlinked_mentions(&v, &MentionOptions::default());
    let text = v.read("a.md").unwrap();
    let got: Vec<_> = m
        .iter()
        .map(|m| (m.source.as_str(), &text[m.range.clone()]))
        .collect();
    assert!(got.contains(&("a.md", "CAFÉ SOCIÉTÉ")), "{got:?}");
    assert!(got.contains(&("a.md", "設計図面")), "{got:?}");
    // A plural s after the title still matches.
    assert!(m.iter().any(|m| m.source == "b.md"));
}

#[test]
fn titles_found_in_too_many_notes_are_dropped() {
    let mut notes: Vec<(String, String)> = (0..30)
        .map(|i| {
            (
                format!("n{i}.md"),
                "we talk about Cockpit and Nevio".to_string(),
            )
        })
        .collect();
    notes.push(("Cockpit.md".into(), "x".into()));
    notes.push(("Nevio.md".into(), "x".into()));
    // Nevio appears in 31 notes of 32, Rare only in one.
    notes.push(("Rare.md".into(), "x".into()));
    notes.push(("z.md".into(), "mentions Rare once".into()));
    let refs: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let got = run(&refs);
    assert_eq!(got, vec![pair("z.md", "Rare.md")]);
}

#[test]
fn deterministic() {
    let notes = [
        ("Cockpit.md", "x"),
        ("Nevio.md", "x"),
        ("a.md", "Nevio Cockpit"),
        ("b.md", "Cockpit"),
    ];
    assert_eq!(run(&notes), run(&notes));
}
