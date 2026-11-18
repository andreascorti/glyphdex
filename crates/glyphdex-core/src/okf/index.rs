//! `index.md` (OKF section 8) and `log.md` (section 9) rendering.

/// One line of an `index.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// Section heading; entries without one go under the folder name.
    pub section: Option<String>,
    pub title: String,
    /// Link target: bundle absolute (`/Folder/Note.md`) or relative; a
    /// subdirectory ends with `/`.
    pub url: String,
    pub description: Option<String>,
}

/// One line of a `log.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// ISO 8601 date, `YYYY-MM-DD`.
    pub date: String,
    /// Leading bold word: `Update`, `Creation`, `Deprecation`, ...
    pub kind: String,
    /// Prose; may contain markdown links.
    pub text: String,
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escape_title(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// Renders an `index.md`: no frontmatter, except `okf_version` when `root`.
/// Sections appear in first seen order; entries keep the given order. An
/// empty `entries` yields a heading only (still well formed).
pub fn render_index(folder: &str, entries: &[IndexEntry], root: bool) -> String {
    let mut out = String::new();
    if root {
        out.push_str(&format!(
            "---\nokf_version: \"{}\"\n---\n\n",
            super::OKF_VERSION
        ));
    }
    let default = if folder.is_empty() { "Index" } else { folder };
    let mut sections: Vec<(&str, Vec<&IndexEntry>)> = Vec::new();
    for e in entries {
        let name = e.section.as_deref().unwrap_or(default);
        match sections.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => v.push(e),
            None => sections.push((name, vec![e])),
        }
    }
    if sections.is_empty() {
        sections.push((default, Vec::new()));
    }
    for (i, (name, list)) in sections.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!("# {}\n\n", one_line(name)));
        for e in list {
            out.push_str(&format!(
                "* [{}]({})",
                escape_title(&one_line(&e.title)),
                e.url.replace(' ', "%20")
            ));
            if let Some(d) = e
                .description
                .as_deref()
                .map(one_line)
                .filter(|d| !d.is_empty())
            {
                out.push_str(&format!(" - {d}"));
            }
            out.push('\n');
        }
    }
    out
}

/// Renders a `log.md`: date headings newest first (ISO dates), entries of one
/// day in the order given.
pub fn render_log(entries: &[LogEntry]) -> String {
    let mut dates: Vec<&str> = entries.iter().map(|e| e.date.as_str()).collect();
    dates.sort_unstable_by(|a, b| b.cmp(a));
    dates.dedup();
    let mut out = String::from("# Directory Update Log\n");
    for d in dates {
        out.push_str(&format!("\n## {d}\n"));
        for e in entries.iter().filter(|e| e.date == d) {
            out.push_str(&format!(
                "* **{}**: {}\n",
                one_line(&e.kind),
                one_line(&e.text)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn e(section: Option<&str>, title: &str, url: &str, d: Option<&str>) -> IndexEntry {
        IndexEntry {
            section: section.map(str::to_string),
            title: title.into(),
            url: url.into(),
            description: d.map(str::to_string),
        }
    }

    #[test]
    fn index_groups_in_first_seen_order() {
        let out = render_index(
            "Area",
            &[
                e(
                    Some("Decision"),
                    "A [x]",
                    "/Area/A b.md",
                    Some("first\nline"),
                ),
                e(None, "B", "/Area/B.md", None),
                e(Some("Decision"), "C", "/Area/C.md", Some("")),
                e(Some("Folders"), "Sub", "Sub/", Some("d")),
            ],
            false,
        );
        assert_eq!(
            out,
            "# Decision\n\n* [A \\[x\\]](/Area/A%20b.md) - first line\n* [C](/Area/C.md)\n\n# Area\n\n* [B](/Area/B.md)\n\n# Folders\n\n* [Sub](Sub/) - d\n"
        );
    }

    #[test]
    fn root_index_carries_only_the_version_and_empty_index_is_well_formed() {
        let out = render_index("", &[], true);
        assert_eq!(out, "---\nokf_version: \"0.2\"\n---\n\n# Index\n\n");
        assert!(!render_index("x", &[], false).starts_with("---"));
    }

    #[test]
    fn log_is_date_grouped_newest_first() {
        let l = |d: &str, k: &str, t: &str| LogEntry {
            date: d.into(),
            kind: k.into(),
            text: t.into(),
        };
        let out = render_log(&[
            l("2026-05-15", "Initialization", "Created."),
            l("2026-05-22", "Update", "Added [X](/x.md)."),
            l("2026-05-22", "Creation", "Made it."),
        ]);
        assert_eq!(
            out,
            "# Directory Update Log\n\n## 2026-05-22\n* **Update**: Added [X](/x.md).\n* **Creation**: Made it.\n\n## 2026-05-15\n* **Initialization**: Created.\n"
        );
    }
}
