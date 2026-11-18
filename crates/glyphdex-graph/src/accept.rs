//! Accepting a proposal: pure text transforms (they never write) and
//! [`apply_accept`], the only function here that touches a note. An accept
//! changes exactly the intended bytes: one mention range, or one line of the
//! `## Related` section. Everything else, frontmatter and line endings
//! included, stays byte for byte.

use std::io;
use std::ops::Range;

use glyphdex_core::links::resolve_link;
use glyphdex_core::{BlockKind, Note, Vault};

use crate::mentions::{Mention, occurrences_of};
use crate::proposals::{Kind, Proposal, ProposalStore, Status, normalize_ws, title_of};

#[derive(Debug)]
pub enum AcceptError {
    /// The text no longer matches what the proposal was made against.
    Stale(String),
    /// This kind has no accept action here (tag, entity).
    Unsupported(Kind),
    Io(io::Error),
}

impl std::fmt::Display for AcceptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcceptError::Stale(s) => write!(f, "stale proposal: {s}"),
            AcceptError::Unsupported(k) => write!(
                f,
                "accepting '{}' proposals is not supported here",
                k.as_str()
            ),
            AcceptError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for AcceptError {}

impl From<io::Error> for AcceptError {
    fn from(e: io::Error) -> Self {
        AcceptError::Io(e)
    }
}

#[derive(Debug)]
pub enum AcceptOutcome {
    /// The note was rewritten. `original` is the exact previous text: write it
    /// back to undo.
    Applied {
        original: String,
        updated: String,
        /// False when the note was written but recording the status failed.
        status_saved: bool,
    },
    /// The note already had the connection; status set to accepted, no write.
    NoChange,
    /// The proposal no longer applies; nothing was written, status unchanged.
    Stale(String),
}

/// Replaces exactly `m.range` by `[[Title]]`, or `[[Title|as written]]` when
/// the written form differs from the title (case, plural). In a table row the
/// alias bar is escaped (`\|`).
pub fn accept_mention(text: &str, m: &Mention) -> Result<String, AcceptError> {
    let Range { start, end } = m.range;
    let Some(written) = text.get(start..end) else {
        return Err(AcceptError::Stale(
            "the mention range is not in the note any more".into(),
        ));
    };
    let (w, t) = (written.to_lowercase(), m.title.to_lowercase());
    if w != t && w.strip_suffix('s') != Some(t.as_str()) {
        return Err(AcceptError::Stale(format!(
            "the text at the mention is '{written}', not '{}'",
            m.title
        )));
    }
    let line_start = text[..start].rfind('\n').map_or(0, |p| p + 1);
    let bar = if text[line_start..].trim_start().starts_with('|') {
        "\\|"
    } else {
        "|"
    };
    let link = if written == m.title {
        format!("[[{}]]", m.title)
    } else {
        format!("[[{}{bar}{written}]]", m.title)
    };
    let mut out = String::with_capacity(text.len() + link.len());
    out.push_str(&text[..start]);
    out.push_str(&link);
    out.push_str(&text[end..]);
    Ok(out)
}

fn link_target(inner: &str) -> &str {
    let t = inner.split(['|', '#']).next().unwrap_or(inner).trim();
    let t = t.strip_suffix(".md").unwrap_or(t);
    t.rsplit('/').next().unwrap_or(t)
}

/// Adds `- [[title]] reason` to the `## Related` section, creating the section
/// at the end of the note (after one blank line) when missing. A link already
/// in the section is not added twice: the text is returned unchanged.
pub fn accept_related(text: &str, title: &str, reason: Option<&str>) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let item = match reason.map(normalize_ws).filter(|r| !r.is_empty()) {
        Some(r) => format!("- [[{title}]] {r}"),
        None => format!("- [[{title}]]"),
    };
    let note = Note::parse(text);
    let prose = |off: usize| {
        note.blocks.iter().any(|b| {
            matches!(b.kind, BlockKind::Markdown | BlockKind::Task(_)) && b.span.contains(&off)
        })
    };
    // (start, text without terminator, end including terminator) of prose lines.
    let mut lines: Vec<(usize, &str, usize)> = Vec::new();
    let mut pos = 0;
    for l in text.split_inclusive('\n') {
        let body = l.trim_end_matches(['\n', '\r']);
        lines.push((pos, body, pos + l.len()));
        pos += l.len();
    }
    let heading = lines.iter().position(|&(s, b, _)| {
        prose(s) && {
            let rest = b.trim_end();
            rest.len() > 2
                && rest.starts_with("##")
                && !rest.starts_with("###")
                && rest[2..].starts_with([' ', '\t'])
                && rest[2..].trim().eq_ignore_ascii_case("related")
        }
    });
    let ends_nl = text.is_empty() || text.ends_with('\n');
    let Some(h) = heading else {
        let mut out = text.to_string();
        if !out.is_empty() {
            if !ends_nl {
                out.push_str(eol);
            }
            let last_blank = out.lines().next_back().is_none_or(|l| l.trim().is_empty());
            if !last_blank {
                out.push_str(eol);
            }
        }
        out.push_str("## Related");
        out.push_str(eol);
        out.push_str(&item);
        if ends_nl {
            out.push_str(eol);
        }
        return out;
    };
    let is_boundary = |s: usize, b: &str| {
        prose(s) && {
            let hashes = b.bytes().take_while(|&c| c == b'#').count();
            (1..=2).contains(&hashes) && b[hashes..].starts_with([' ', '\t'])
        }
    };
    let end = lines[h + 1..]
        .iter()
        .position(|&(s, b, _)| is_boundary(s, b))
        .map_or(lines.len(), |p| h + 1 + p);
    let want = title.to_lowercase();
    let present = lines[h + 1..end].iter().any(|&(_, b, _)| {
        let mut rest = b;
        while let Some(i) = rest.find("[[") {
            let Some(j) = rest[i + 2..].find("]]") else {
                break;
            };
            if link_target(&rest[i + 2..i + 2 + j]).to_lowercase() == want {
                return true;
            }
            rest = &rest[i + 2 + j + 2..];
        }
        false
    });
    if present {
        return text.to_string();
    }
    let last = (h..end)
        .rev()
        .find(|&i| i == h || !lines[i].1.trim().is_empty())
        .unwrap_or(h);
    let at = lines[last].2;
    let mut out = String::with_capacity(text.len() + item.len() + 2);
    if text[..at].ends_with('\n') {
        out.push_str(&text[..at]);
        out.push_str(&item);
        out.push_str(eol);
    } else {
        // The section ends the file and the file has no final newline.
        out.push_str(&text[..at]);
        out.push_str(eol);
        out.push_str(&item);
    }
    out.push_str(&text[at..]);
    out
}

/// Applies a pending proposal to its source note: re-reads the file, checks the
/// evidence is still there (otherwise reports it as stale and writes nothing),
/// writes atomically and records the status. Supports `Link` (inline link) and
/// `Related` (entry in `## Related`).
///
/// shortcut: no lock against an editor saving between our read and write; the
/// window is a few microseconds, upgrade to a version check when the app edits
/// through a shared session.
pub fn apply_accept(
    vault: &Vault,
    store: &ProposalStore,
    p: &Proposal,
) -> Result<AcceptOutcome, AcceptError> {
    if p.status != Status::Pending {
        return Ok(AcceptOutcome::Stale(format!(
            "the proposal is {:?}, not pending",
            p.status
        )));
    }
    if !matches!(p.kind, Kind::Link | Kind::Related) {
        return Err(AcceptError::Unsupported(p.kind));
    }
    let text = match vault.read(&p.source) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(AcceptOutcome::Stale(format!(
                "source note '{}' no longer exists",
                p.source
            )));
        }
        Err(e) => return Err(e.into()),
    };
    let ev = normalize_ws(&p.evidence);
    if ev.is_empty() || !normalize_ws(&text).contains(&ev) {
        return Ok(AcceptOutcome::Stale(
            "the evidence is no longer in the note".into(),
        ));
    }
    let files = vault.scan()?;
    if !files.iter().any(|f| f.rel == p.target) {
        return Ok(AcceptOutcome::Stale(format!(
            "target note '{}' no longer exists",
            p.target
        )));
    }
    let title = title_of(&p.target);
    let note = Note::parse(&text);
    let linked = note
        .links
        .iter()
        .any(|l| resolve_link(&files, &l.target).is_some_and(|i| files[i].rel == p.target));
    let updated = if linked {
        text.clone()
    } else if p.kind == Kind::Link {
        let hit = occurrences_of(&text, &p.target, title)
            .into_iter()
            .find(|m| {
                let e = normalize_ws(&m.evidence);
                e.contains(&ev) || ev.contains(&e)
            });
        let Some(mut m) = hit else {
            return Ok(AcceptOutcome::Stale(
                "the mention is no longer in the note".into(),
            ));
        };
        m.source = p.source.clone();
        accept_mention(&text, &m)?
    } else {
        accept_related(&text, title, p.reason.as_deref())
    };
    if updated == text {
        store.set_status(&p.id, Status::Accepted, None)?;
        return Ok(AcceptOutcome::NoChange);
    }
    vault.write_atomic(&p.source, &updated)?;
    let status_saved = store.set_status(&p.id, Status::Accepted, None).is_ok();
    Ok(AcceptOutcome::Applied {
        original: text,
        updated,
        status_saved,
    })
}
