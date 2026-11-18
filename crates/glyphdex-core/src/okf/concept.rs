//! Maps a dex note to an OKF concept, on demand and without touching the note.

use serde_yaml_ng::Value;

use super::frontmatter::OkfFrontmatter;
use super::sidecar::Sidecar;
use crate::note::{BlockKind, Note};

/// Ordered folder to type rules. The longest matching folder prefix wins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeRules(pub Vec<(String, String)>);

impl TypeRules {
    pub fn new(rules: Vec<(String, String)>) -> TypeRules {
        TypeRules(rules)
    }

    /// The type for a vault relative note path, if a rule matches. Prefixes
    /// match whole folder names (`A/B` matches `A/B/x.md`, not `A/Bc/x.md`).
    pub fn type_for(&self, rel: &str) -> Option<&str> {
        self.0
            .iter()
            .filter(|(prefix, _)| {
                let p = prefix.trim_matches('/');
                !p.is_empty() && rel.strip_prefix(p).is_some_and(|r| r.starts_with('/'))
            })
            .max_by_key(|(prefix, _)| prefix.trim_matches('/').len())
            .map(|(_, t)| t.as_str())
    }
}

/// A note seen as an OKF concept.
#[derive(Debug, Clone, PartialEq)]
pub struct OkfConcept {
    pub frontmatter: OkfFrontmatter,
    /// The note body (frontmatter removed). Wikilinks are NOT translated and
    /// `{canvas: id}` placeholders are kept: see [`super::links::translate_body`].
    pub body: String,
    /// Vault relative path, `/` separated.
    pub path: String,
}

impl OkfConcept {
    /// The concept as a bundle file: derived frontmatter then the body.
    pub fn render(&self) -> String {
        format!("{}{}", self.frontmatter.to_block(), self.body)
    }
}

const MAX_DESCRIPTION: usize = 200;

/// Derives the OKF view of `note` stored at `rel`. `rel` is needed for the
/// title (file stem) and the folder rules; it is an addition to the plan's
/// signature because a [`Note`] does not know its own path.
///
/// Values the note already carries win over the sidecar, which wins over
/// derived defaults.
pub fn concept_for(
    rel: &str,
    note: &Note,
    rules: &TypeRules,
    sidecar: Option<&Sidecar>,
) -> OkfConcept {
    let src = note.source();
    let mut fm = note
        .frontmatter
        .as_ref()
        .filter(|f| f.valid)
        .and_then(|f| OkfFrontmatter::from_yaml(&src[f.yaml.clone()]))
        .unwrap_or_default();

    if fm.type_.trim().is_empty() {
        fm.type_ = rules.type_for(rel).unwrap_or("Note").to_string();
    }
    fm.title = Some(stem(rel).to_string());

    let body_start = match note.blocks.first() {
        Some(b) if b.kind == BlockKind::Frontmatter => b.span.end,
        _ => 0,
    };
    let body = &src[body_start..];

    if fm
        .description
        .as_deref()
        .is_none_or(|d| d.trim().is_empty())
    {
        fm.description = first_paragraph(note);
    }

    let mut tags: Vec<String> = Vec::new();
    for t in &note.tags {
        if !tags.contains(&t.name) {
            tags.push(t.name.clone());
        }
    }
    fm.tags = tags;

    if let Some(sc) = sidecar {
        if fm.generated.is_none() {
            fm.generated = sc.generated.clone();
        }
        if fm.verified.is_empty() {
            fm.verified = sc.verified.clone();
        }
        if fm.sources.is_empty() {
            fm.sources = sc
                .sources
                .iter()
                .filter_map(|s| serde_yaml_ng::to_value(s).ok())
                .collect::<Vec<Value>>();
        }
        if fm.status.is_none() {
            fm.status = sc.status.clone();
        }
        if fm.stale_after.is_none() {
            fm.stale_after = sc.stale_after.clone();
        }
    }

    OkfConcept {
        frontmatter: fm,
        body: body.to_string(),
        path: rel.to_string(),
    }
}

fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// First non empty prose paragraph, markdown stripped, at most ~200 chars.
fn first_paragraph(note: &Note) -> Option<String> {
    for b in note.blocks.iter().filter(|b| b.kind == BlockKind::Markdown) {
        for para in note.block_text(b).split("\n\n") {
            let lines: Vec<&str> = para
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('|'))
                .filter(|l| !l.chars().all(|c| matches!(c, '-' | '*' | '_' | '=')))
                .collect();
            if lines.is_empty() {
                continue;
            }
            let text = strip_markdown(&lines.join(" "));
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                return Some(truncate(&text, MAX_DESCRIPTION));
            }
        }
    }
    None
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    let cut = match cut.rfind(char::is_whitespace) {
        Some(i) if i > max / 2 => &cut[..i],
        _ => &cut,
    };
    format!("{}…", cut.trim_end_matches([',', ';', ':', '.', ' ']))
}

/// Cheap inline markdown removal: wikilinks, links, images, emphasis, code
/// ticks, list and quote markers.
fn strip_markdown(s: &str) -> String {
    let mut s = s.trim_start();
    loop {
        let t = s
            .strip_prefix('>')
            .or_else(|| s.strip_prefix("- "))
            .or_else(|| s.strip_prefix("* "))
            .or_else(|| s.strip_prefix("+ "));
        match t {
            Some(r) => s = r.trim_start(),
            None => break,
        }
    }
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '[' && c.get(i + 1) == Some(&'[') {
            if let Some(end) = find(&c, i + 2, &[']', ']']) {
                let inner: String = c[i + 2..end].iter().collect();
                let shown = match inner.split_once('|') {
                    Some((_, alias)) => alias.to_string(),
                    None => inner.split('#').next().unwrap_or("").to_string(),
                };
                out.push_str(&shown);
                i = end + 2;
                continue;
            }
        } else if c[i] == '[' || (c[i] == '!' && c.get(i + 1) == Some(&'[')) {
            let open = if c[i] == '!' { i + 1 } else { i };
            if let Some(close) = find(&c, open + 1, &[']', '('])
                && let Some(end) = find(&c, close + 2, &[')'])
            {
                out.extend(&c[open + 1..close]);
                i = end + 1;
                continue;
            }
        }
        if !matches!(c[i], '*' | '`' | '~') {
            out.push(c[i]);
        }
        i += 1;
    }
    out
}

fn find(c: &[char], from: usize, pat: &[char]) -> Option<usize> {
    (from..c.len().saturating_sub(pat.len() - 1)).find(|&i| c[i..].starts_with(pat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn view(rel: &str, src: &str, rules: &TypeRules) -> OkfConcept {
        concept_for(rel, &Note::parse(src), rules, None)
    }

    #[test]
    fn longest_folder_prefix_wins_and_matches_whole_folders() {
        let r = TypeRules::new(vec![
            ("Archi".into(), "A".into()),
            ("Archi/Nevio/".into(), "N".into()),
        ]);
        assert_eq!(r.type_for("Archi/Nevio/x.md"), Some("N"));
        assert_eq!(r.type_for("Archi/y.md"), Some("A"));
        assert_eq!(r.type_for("Archive/y.md"), None);
        assert_eq!(r.type_for("x.md"), None);
    }

    #[test]
    fn type_comes_from_note_then_rule_then_default() {
        let rules = TypeRules::new(vec![("Meet".into(), "Meeting".into())]);
        assert_eq!(
            view("Meet/a.md", "hi\n", &rules).frontmatter.type_,
            "Meeting"
        );
        assert_eq!(view("Other/a.md", "hi\n", &rules).frontmatter.type_, "Note");
        let own = view("Meet/a.md", "---\ntype: Decision\n---\nhi\n", &rules);
        assert_eq!(own.frontmatter.type_, "Decision");
        let empty = view("Meet/a.md", "---\ntype: ''\n---\nhi\n", &rules);
        assert_eq!(empty.frontmatter.type_, "Meeting");
    }

    #[test]
    fn title_is_the_stem_and_body_excludes_frontmatter() {
        let c = view(
            "A/B/My note.md",
            "---\ntitle: Other\n---\nBody text\n",
            &TypeRules::default(),
        );
        assert_eq!(c.frontmatter.title.as_deref(), Some("My note"));
        assert_eq!(c.body, "Body text\n");
        assert_eq!(c.path, "A/B/My note.md");
    }

    #[test]
    fn description_is_existing_or_first_paragraph_stripped() {
        let src =
            "# Head\n\n**Bold** and [[Other|an alias]] with [link](http://x) `code`.\n\nSecond.\n";
        let c = view("n.md", src, &TypeRules::default());
        assert_eq!(
            c.frontmatter.description.as_deref(),
            Some("Bold and an alias with link code.")
        );
        let c = view(
            "n.md",
            "---\ndescription: Mine\n---\nBody\n",
            &TypeRules::default(),
        );
        assert_eq!(c.frontmatter.description.as_deref(), Some("Mine"));
        let c = view("n.md", "# Only a heading\n", &TypeRules::default());
        assert_eq!(c.frontmatter.description, None);
        let long = format!("{}\n", "word ".repeat(100));
        let d = view("n.md", &long, &TypeRules::default())
            .frontmatter
            .description
            .unwrap();
        assert!(
            d.chars().count() <= MAX_DESCRIPTION + 1 && d.ends_with('…'),
            "{d}"
        );
    }

    #[test]
    fn tags_provenance_and_unknown_keys_are_kept_and_canvases_dropped() {
        let src = "---\ntags: [a]\nstatus: draft\nverified: { by: human:x, at: 2026-01-01T00:00:00Z }\nfoo: bar\ncanvases:\n  c1: {k: 1}\n---\nText #b and #a\n\n{canvas: c1}\n";
        let c = view("n.md", src, &TypeRules::default());
        assert_eq!(c.frontmatter.tags, ["a", "b"]);
        assert_eq!(c.frontmatter.verified.len(), 1);
        let y = c.frontmatter.to_yaml();
        assert!(
            y.contains("foo: bar") && y.contains("status: draft") && !y.contains("canvases"),
            "{y}"
        );
        assert!(c.body.contains("{canvas: c1}"));
    }

    #[test]
    fn sidecar_fills_gaps_but_note_values_win() {
        let sc = Sidecar {
            status: Some("draft".into()),
            stale_after: Some("2030-01-01T00:00:00Z".into()),
            ..Sidecar::default()
        };
        let note = Note::parse("---\nstatus: stable\n---\nx\n");
        let c = concept_for("n.md", &note, &TypeRules::default(), Some(&sc));
        assert_eq!(c.frontmatter.status.as_deref(), Some("stable"));
        assert_eq!(
            c.frontmatter.stale_after.as_deref(),
            Some("2030-01-01T00:00:00Z")
        );
    }

    #[test]
    fn invalid_frontmatter_falls_back_without_panic() {
        let c = view(
            "n.md",
            "---\nkey: [unclosed\n---\nText\n",
            &TypeRules::default(),
        );
        assert_eq!(c.frontmatter.type_, "Note");
        assert_eq!(c.body, "Text\n");
        assert!(OkfFrontmatter::from_yaml(&c.frontmatter.to_yaml()).is_some());
    }
}
