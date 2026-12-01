//! `glyphdex://open?vault=<abs path>&note=<vault path>` links: how other
//! processes (the menu bar helper) ask the app to show a vault, and
//! optionally one note in it. Without `note` the app shows Home.
//! `glyphdex://settings` opens Settings. `glyphdex://updates` shows the
//! update dialog when a version is on offer, else About.

/// A parsed `glyphdex://open` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    pub vault: Option<String>,
    pub note: Option<String>,
    /// Show Settings instead of a note or Home.
    pub settings: bool,
    /// Show the Needs review queue.
    pub review: bool,
    /// Show the update dialog (a version is on offer) or About.
    pub updates: bool,
}

/// The link that opens Settings.
pub const SETTINGS_LINK: &str = "glyphdex://settings";

/// The link that opens the Needs review queue.
pub const REVIEW_LINK: &str = "glyphdex://review";

/// The link that shows where updates stand.
pub const UPDATES_LINK: &str = "glyphdex://updates";

pub const SCHEME: &str = "glyphdex";

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The link that opens `vault` (and `note` in it, else Home).
pub fn link(vault: &str, note: Option<&str>) -> String {
    let mut s = format!("{SCHEME}://open?vault={}", encode(vault));
    if let Some(n) = note {
        s.push_str(&format!("&note={}", encode(n)));
    }
    s
}

/// Parse a `glyphdex://open?...` link; `None` for anything else.
pub fn parse(url: &str) -> Option<OpenRequest> {
    if url.trim_end_matches('/') == SETTINGS_LINK {
        return Some(OpenRequest {
            vault: None,
            note: None,
            settings: true,
            review: false,
            updates: false,
        });
    }
    if url.trim_end_matches('/') == REVIEW_LINK {
        return Some(OpenRequest {
            vault: None,
            note: None,
            settings: false,
            review: true,
            updates: false,
        });
    }
    if url.trim_end_matches('/') == UPDATES_LINK {
        return Some(OpenRequest {
            vault: None,
            note: None,
            settings: false,
            review: false,
            updates: true,
        });
    }
    let rest = url.strip_prefix(&format!("{SCHEME}://open"))?;
    let query = match rest {
        "" | "/" => "",
        r => r.strip_prefix("/?").or_else(|| r.strip_prefix('?'))?,
    };
    let mut req = OpenRequest {
        vault: None,
        note: None,
        settings: false,
        review: false,
        updates: false,
    };
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = decode(v)?;
        match k {
            "vault" if !v.is_empty() => req.vault = Some(v),
            "note" if !v.is_empty() => req.note = Some(v),
            _ => {}
        }
    }
    Some(req)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip_with_spaces_and_unicode() {
        let url = link(
            "/Users/a/my notes",
            Some("02 Meeting Notes/Réunion & plan.md"),
        );
        assert!(!url.contains(' ') && !url.contains("& "), "{url}");
        assert_eq!(
            parse(&url),
            Some(OpenRequest {
                vault: Some("/Users/a/my notes".into()),
                note: Some("02 Meeting Notes/Réunion & plan.md".into()),
                settings: false,
                review: false,
                updates: false,
            })
        );
        assert_eq!(parse(&link("/v", None)).unwrap().note, None);
    }

    #[test]
    fn other_urls_are_ignored() {
        assert_eq!(parse("https://example.com"), None);
        assert_eq!(parse("glyphdex://delete?note=x"), None);
        assert_eq!(parse("glyphdex://open?note=%zz"), None, "bad escape");
        assert_eq!(
            parse("glyphdex://open").unwrap(),
            OpenRequest {
                vault: None,
                note: None,
                settings: false,
                review: false,
                updates: false,
            }
        );
        assert!(parse("glyphdex://settings").unwrap().settings);
        assert!(parse("glyphdex://review").unwrap().review);
        let c = parse("glyphdex://updates").unwrap();
        assert!(c.updates && !c.settings && !c.review);
    }
}
