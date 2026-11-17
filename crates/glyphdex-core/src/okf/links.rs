//! Wikilinks to bundle absolute markdown links (OKF section 6.1).

use super::super::links::{encode, resolve_link};
use crate::{note::Note, vault::NoteFile};

/// An asset the caller must handle (copy, render, relink).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetRef {
    /// `![[img.png|300]]`: left untouched in the output text; the caller
    /// replaces the embed (target as written in the source).
    Image {
        target: String,
        alias: Option<String>,
    },
    /// A `{canvas: id}` placeholder line, left untouched in the output.
    Drawing(String),
}

/// Builds the resolver for [`translate_body`] on top of the app's own link
/// resolution (`links::resolve_link`): the returned path is the vault relative
/// path of the resolved note.
pub fn resolver_for(files: &[NoteFile]) -> impl Fn(&str) -> Option<String> + '_ {
    move |target| resolve_link(files, target).map(|i| files[i].rel.clone())
}

fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// GitHub style heading slug: lowercase, spaces to `-`, punctuation dropped.
pub fn heading_slug(h: &str) -> String {
    h.trim()
        .chars()
        .filter_map(|c| match c {
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c.to_lowercase().to_string()),
            c if c.is_whitespace() => Some("-".to_string()),
            _ => None,
        })
        .collect()
}

fn escape_label(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

fn is_asset(target: &str) -> bool {
    let name = target.rsplit('/').next().unwrap_or(target);
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        !ext.eq_ignore_ascii_case("md")
            && !ext.is_empty()
            && ext.len() <= 5
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

/// Translates `[[Note]]`, `[[Folder/Note#Heading|alias]]` and note embeds to
/// `[label](/Folder/Note.md#heading-slug)`. `resolver` maps a target to the
/// vault relative path of its note; unresolved links become plain text.
/// Nothing is translated inside fenced code, inline code or `{canvas: id}`
/// lines. Image embeds and canvas placeholders stay in the text and are
/// returned as [`AssetRef`]s. `from_note` is the path of the note owning the
/// body, used for `[[#Heading]]` self links.
pub fn translate_body(
    body: &str,
    from_note: &str,
    resolver: &dyn Fn(&str) -> Option<String>,
) -> (String, Vec<AssetRef>) {
    // The leading newline keeps a body that starts with `---` from being read
    // as frontmatter; spans are shifted by one.
    let note = Note::parse(&format!("\n{body}"));
    let mut assets: Vec<AssetRef> = Vec::new();
    let mut add = |a: AssetRef| {
        if !assets.contains(&a) {
            assets.push(a);
        }
    };
    for b in &note.blocks {
        if let crate::note::BlockKind::Canvas { id } = &b.kind {
            add(AssetRef::Drawing(id.clone()));
        }
    }

    let mut links: Vec<_> = note.links.iter().collect();
    links.sort_by_key(|l| l.span.start);
    let mut out = String::with_capacity(body.len() + 64);
    let mut cursor = 0;
    for l in links {
        let (mut s, e) = (l.span.start - 1, l.span.end - 1);
        if l.embed {
            if s == 0 || body.as_bytes()[s - 1] != b'!' {
                continue;
            }
            s -= 1;
        }
        if s < cursor || !body.is_char_boundary(s) || !body.is_char_boundary(e) {
            continue;
        }
        if l.embed && is_asset(&l.target) {
            add(AssetRef::Image {
                target: l.target.clone(),
                alias: l.alias.clone(),
            });
            continue;
        }
        out.push_str(&body[cursor..s]);
        cursor = e;
        let heading = l.heading.as_deref().filter(|h| !h.is_empty());
        let (path, title) = if l.target.is_empty() {
            (Some(from_note.to_string()), None)
        } else {
            let p = resolver(&l.target);
            let t = p.as_deref().map(|p| stem(p).to_string());
            (p, t)
        };
        let Some(path) = path else {
            // Unresolved: plain text.
            out.push_str(l.alias.as_deref().unwrap_or(&l.target));
            continue;
        };
        let label = l
            .alias
            .clone()
            .filter(|a| !a.is_empty())
            .or(title)
            .or_else(|| heading.map(str::to_string))
            .unwrap_or_default();
        let mut url = format!("/{}", encode(path.trim_start_matches('/')));
        if !url.ends_with(".md") {
            url.push_str(".md");
        }
        if let Some(h) = heading {
            url.push('#');
            url.push_str(&heading_slug(h));
        }
        out.push_str(&format!("[{}]({url})", escape_label(&label)));
    }
    out.push_str(&body[cursor..]);
    (out, assets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn files() -> Vec<NoteFile> {
        [
            "Alpha.md",
            "Area/Plan.md",
            "Other/Plan.md",
            "Area/Deep dive.md",
        ]
        .iter()
        .map(|r| NoteFile {
            rel: (*r).into(),
            mtime_ns: 0,
            size: 0,
        })
        .collect()
    }

    fn tr(body: &str) -> (String, Vec<AssetRef>) {
        let f = files();
        translate_body(body, "Alpha.md", &resolver_for(&f))
    }

    #[test]
    fn plain_alias_heading_and_path_variants() {
        assert_eq!(tr("[[Alpha]]").0, "[Alpha](/Alpha.md)");
        assert_eq!(tr("[[alpha|the first]]").0, "[the first](/Alpha.md)");
        assert_eq!(
            tr("[[Other/Plan#Big Picture!|alias]]").0,
            "[alias](/Other/Plan.md#big-picture)"
        );
        assert_eq!(tr("[[Deep dive]]").0, "[Deep dive](/Area/Deep%20dive.md)");
        assert_eq!(
            tr("[[#My Heading]]").0,
            "[My Heading](/Alpha.md#my-heading)"
        );
    }

    #[test]
    fn duplicate_titles_follow_the_resolver() {
        // resolve_link: shallowest then alphabetical, so Area/Plan wins.
        assert_eq!(tr("[[Plan]]").0, "[Plan](/Area/Plan.md)");
    }

    #[test]
    fn unresolved_links_become_plain_text() {
        assert_eq!(
            tr("see [[Nope]] and [[Nope|shown]].").0,
            "see Nope and shown."
        );
    }

    #[test]
    fn code_is_protected_and_canvas_lines_are_reported() {
        let body = "`[[Alpha]]` then [[Alpha]]\n```\n[[Alpha]]\n```\n{canvas: c1}\n![[a.png|300]] ![[Alpha]] ![[a.png]]\n";
        let (out, assets) = tr(body);
        assert_eq!(
            out,
            "`[[Alpha]]` then [Alpha](/Alpha.md)\n```\n[[Alpha]]\n```\n{canvas: c1}\n![[a.png|300]] [Alpha](/Alpha.md) ![[a.png]]\n"
        );
        assert_eq!(
            assets,
            vec![
                AssetRef::Drawing("c1".into()),
                AssetRef::Image {
                    target: "a.png".into(),
                    alias: Some("300".into())
                },
                AssetRef::Image {
                    target: "a.png".into(),
                    alias: None
                },
            ]
        );
    }

    #[test]
    fn body_starting_with_a_rule_and_label_escapes() {
        let (out, _) = tr("---\n[[Alpha]]\n---\n[[Alpha|a (b)]]\n");
        assert_eq!(out, "---\n[Alpha](/Alpha.md)\n---\n[a (b)](/Alpha.md)\n");
        assert_eq!(escape_label("a[b]"), "a\\[b\\]");
    }

    #[test]
    fn text_without_links_is_unchanged() {
        let s = "héllo [x](y) #tag\n\n";
        assert_eq!(tr(s), (s.to_string(), vec![]));
    }
}
