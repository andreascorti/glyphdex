//! OKF provenance on notes written through the MCP tools: who generated a
//! note and from which sources. Plain text edits of the frontmatter, so a
//! human note keeps every other byte.
//!
//! shortcut: a line based editor, not a YAML parser. It handles the shapes
//! this module writes (flow `generated: { by, at }` or the block form);
//! upgrade to the core `okf::sidecar` YAML helpers when they land.

use serde_json::Value;

use crate::tools::note_path;

pub const UNKNOWN_AGENT: &str = "agent/unknown";

/// Validate the optional `agent` argument (an OKF producer id).
pub fn agent(args: &Value) -> Result<String, String> {
    let raw = match args.get("agent") {
        None | Some(Value::Null) => return Ok(UNKNOWN_AGENT.into()),
        Some(Value::String(s)) => s,
        Some(_) => return Err("`agent` must be a string".into()),
    };
    if raw.is_empty() {
        return Err("`agent` is empty: omit it or pass e.g. `kiro-crew/claude`".into());
    }
    if raw.chars().any(char::is_whitespace) {
        return Err("`agent` cannot contain whitespace".into());
    }
    if raw.chars().count() > 80 {
        return Err("`agent` is over 80 characters".into());
    }
    if raw.starts_with("human:") || raw.starts_with("process:") {
        return Err(
            "`agent` cannot start with `human:` or `process:`: those are not agents".into(),
        );
    }
    Ok(raw.clone())
}

pub fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// A YAML scalar: plain when plainly safe, else a JSON (hence YAML) string.
fn scalar(s: &str) -> String {
    let plain = !s.is_empty()
        && !s.starts_with(['-', ' '])
        && !s.ends_with(' ')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._/()+-".contains(c));
    if plain {
        s.to_string()
    } else {
        serde_json::to_string(s).expect("a string always serialises")
    }
}

fn generated_flow(by: &str, at: &str) -> String {
    format!("generated: {{ by: {}, at: {at} }}", scalar(by))
}

/// The OKF `sources` argument as ready-to-write YAML lines (`sources:` and
/// its items), or none when absent.
pub fn sources(args: &Value) -> Result<Vec<String>, String> {
    let list = match args.get("sources") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("`sources` must be a list".into()),
    };
    if list.len() > 50 {
        return Err("`sources` has more than 50 entries".into());
    }
    let mut out = vec!["sources:".to_string()];
    for (i, s) in list.iter().enumerate() {
        let (resource, title) = match s {
            Value::String(r) => (r.as_str(), None),
            Value::Object(o) => (
                o.get("resource")
                    .and_then(Value::as_str)
                    .ok_or("a source object needs a `resource` string")?,
                match o.get("title") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(t)) => Some(t.as_str()),
                    Some(_) => return Err("a source `title` must be a string".into()),
                },
            ),
            _ => return Err("each source is a string or {resource, title?}".into()),
        };
        let resource = source_resource(resource)?;
        out.push(format!("  - id: s{}", i + 1));
        out.push(format!("    resource: {}", scalar(&resource)));
        if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
            if t.chars().any(char::is_control) || t.chars().count() > 200 {
                return Err("a source `title` is one line of at most 200 characters".into());
            }
            out.push(format!(
                "    title: {}",
                serde_json::to_string(t).expect("a string always serialises")
            ));
        }
    }
    Ok(out)
}

/// A vault relative note path (written bundle absolute, `/Folder/Note.md`)
/// or an http(s) URL.
fn source_resource(raw: &str) -> Result<String, String> {
    let r = raw.trim();
    for scheme in ["http://", "https://"] {
        if let Some(rest) = r.strip_prefix(scheme) {
            if rest.is_empty() || r.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(format!("source `{raw}` is not a valid URL"));
            }
            return Ok(r.to_string());
        }
    }
    let rel = note_path(r).map_err(|e| format!("source resource: {e} (or an http(s) URL)"))?;
    Ok(format!("/{rel}"))
}

/// Byte range of the frontmatter lines (between the fences) when `text`
/// opens with one.
fn frontmatter(text: &str) -> Option<(usize, usize)> {
    let first = text.split_inclusive('\n').next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let start = first.len();
    let mut pos = start;
    for line in text[start..].split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((start, pos));
        }
        pos += line.len();
    }
    None
}

/// True when the note's frontmatter has a top level `generated` key.
pub fn has_generated(text: &str) -> bool {
    frontmatter(text).is_some_and(|(s, e)| has_key(&text[s..e], "generated"))
}

fn has_key(lines: &str, key: &str) -> bool {
    lines
        .lines()
        .any(|l| l.strip_prefix(key).is_some_and(|r| r.starts_with(':')))
}

/// The frontmatter for a new agent note: `type`, tags, `generated`,
/// `status`, `sources`. When `content` already opens with frontmatter, the
/// OKF keys it lacks are added around it. Returns the full note text.
pub fn new_note(
    content: &str,
    tags: &[String],
    agent: &str,
    at: &str,
    sources: &[String],
) -> String {
    let mut tag_lines = String::new();
    if !tags.is_empty() {
        tag_lines.push_str("tags:\n");
        for t in tags {
            tag_lines.push_str(&format!("  - {t}\n"));
        }
    }
    let (existing, body) = match frontmatter(content) {
        Some((s, e)) => {
            let close = content[e..]
                .split_inclusive('\n')
                .next()
                .map_or(0, str::len);
            (&content[s..e], &content[e + close..])
        }
        None => ("", content),
    };
    let mut fm = String::new();
    if !has_key(existing, "type") {
        fm.push_str("type: Note\n");
    }
    fm.push_str(existing);
    if !existing.is_empty() && !existing.ends_with('\n') {
        fm.push('\n');
    }
    fm.push_str(&tag_lines);
    if !has_key(existing, "generated") {
        fm.push_str(&generated_flow(agent, at));
        fm.push('\n');
    }
    if !has_key(existing, "status") {
        fm.push_str("status: draft\n");
    }
    if !has_key(existing, "sources") {
        for l in sources {
            fm.push_str(l);
            fm.push('\n');
        }
    }
    format!("---\n{fm}---\n{}\n", body.trim_end())
}

/// If the note's frontmatter already has a top level `generated` key, set
/// its `by` and `at`; otherwise return `text` unchanged.
pub fn refresh_generated(text: &str, agent: &str, at: &str) -> String {
    let Some((start, end)) = frontmatter(text) else {
        return text.to_string();
    };
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(&text[..start]);
    let lines: Vec<&str> = text[start..end].split_inclusive('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let Some(rest) = l.strip_prefix("generated:") else {
            out.push_str(l);
            i += 1;
            continue;
        };
        let nl = if l.ends_with("\r\n") {
            "\r\n"
        } else if l.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        if rest.trim_start().starts_with('{') {
            if !rest.contains('}') {
                // shortcut: a flow mapping spanning lines is left alone.
                return text.to_string();
            }
            out.push_str(&generated_flow(agent, at));
            out.push_str(nl);
            i += 1;
            continue;
        }
        // Block form: indented children follow.
        out.push_str(l);
        i += 1;
        let mut indent = "  ".to_string();
        let (mut by, mut at_seen) = (false, false);
        let mut child_nl = nl;
        while i < lines.len() && lines[i].starts_with([' ', '\t']) {
            let c = lines[i];
            let ind = &c[..c.len() - c.trim_start().len()];
            indent = ind.to_string();
            let t = c.trim_start();
            child_nl = if c.ends_with("\r\n") { "\r\n" } else { "\n" };
            if t.starts_with("by:") {
                out.push_str(&format!("{ind}by: {}{child_nl}", scalar(agent)));
                by = true;
            } else if t.starts_with("at:") {
                out.push_str(&format!("{ind}at: {at}{child_nl}"));
                at_seen = true;
            } else {
                out.push_str(c);
            }
            i += 1;
        }
        if !out.ends_with('\n') {
            out.push_str(child_nl);
        }
        if !by {
            out.push_str(&format!("{indent}by: {}{child_nl}", scalar(agent)));
        }
        if !at_seen {
            out.push_str(&format!("{indent}at: {at}{child_nl}"));
        }
    }
    out.push_str(&text[end..]);
    out
}
