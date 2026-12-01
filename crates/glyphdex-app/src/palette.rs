//! What the Cmd+K palette lists for a query (pure, tested):
//! - empty query: recently changed notes, then the commands;
//! - `>words`: commands only, fuzzy-matched;
//! - otherwise: notes whose title fuzzy-matches (typo- and order-tolerant,
//!   folders count as part of the title), then full-text hits from the
//!   search index not already listed, then matching commands.

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher};

/// Results per group.
pub const MAX_TITLES: usize = 8;
pub const MAX_CONTENT: usize = 8;
pub const MAX_COMMANDS: usize = 5;
pub const MAX_RECENT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewNote,
    NewFolder,
    InsertDrawing,
    Home,
    Settings,
    ChooseDex,
    ImportObsidian,
    ExportMarkdown,
    ExportConfluence,
    CopyForConfluence,
    ExportOkf,
    ToggleEdit,
    MarkVerified,
    NeedsReview,
    ReviewSuggestions,
    FindSuggestions,
    Insights,
    OpenGraph,
    MoveNote,
    ArchiveNote,
    FindInNote,
    FindReplace,
    RunSetup,
    TakeTour,
    About,
}

impl Command {
    pub const ALL: [Command; 25] = [
    ToggleFormatToolbar,
    InsertLink,
}

impl Command {
    pub const ALL: [Command; 26] = [
        Command::NewNote,
        Command::NewFolder,
        Command::InsertDrawing,
        Command::Home,
        Command::ToggleEdit,
        Command::ExportMarkdown,
        Command::ExportConfluence,
        Command::CopyForConfluence,
        Command::ExportOkf,
        Command::Settings,
        Command::ChooseDex,
        Command::ImportObsidian,
        Command::MarkVerified,
        Command::NeedsReview,
        Command::ReviewSuggestions,
        Command::FindSuggestions,
        Command::Insights,
        Command::OpenGraph,
        Command::MoveNote,
        Command::ArchiveNote,
        Command::FindInNote,
        Command::FindReplace,
        Command::RunSetup,
        Command::TakeTour,
        Command::About,
        Command::ToggleFormatToolbar,
        Command::InsertLink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Command::NewNote => "New note",
            Command::NewFolder => "New folder",
            Command::InsertDrawing => "Insert drawing",
            Command::Home => "Go to Home",
            Command::Settings => "Settings",
            Command::ChooseDex => "Choose dex\u{2026}",
            Command::ImportObsidian => "Create dex from an Obsidian vault\u{2026}",
            Command::ExportMarkdown => "Export note as Markdown + SVG\u{2026}",
            Command::ExportConfluence => "Export note for Confluence\u{2026}",
            Command::CopyForConfluence => "Copy note for Confluence",
            Command::ExportOkf => "Export OKF bundle",
            Command::ToggleEdit => "Toggle read / edit",
            Command::MarkVerified => "Mark as verified",
            Command::NeedsReview => "Needs review",
            Command::ReviewSuggestions => "Review suggestions",
            Command::FindSuggestions => "Find suggestions",
            Command::Insights => "Insights",
            Command::OpenGraph => "Open graph",
            Command::MoveNote => "Move note to folder\u{2026}",
            Command::ArchiveNote => "Archive or restore note",
            Command::FindInNote => "Find in note",
            Command::FindReplace => "Find and replace in note",
            Command::RunSetup => "Run setup again\u{2026}",
            Command::TakeTour => "Take the tour",
            Command::About => "About Glyphdex",
            Command::ToggleFormatToolbar => "Show or hide the formatting toolbar",
            Command::InsertLink => "Insert link",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Command::NewNote => "\u{2318}N",
            Command::NewFolder => "\u{21e7}\u{2318}N",
            Command::InsertDrawing => "\u{21e7}\u{2318}D",
            Command::Home => "\u{21e7}\u{2318}H",
            Command::Settings => "\u{2318},",
            Command::ChooseDex => "\u{21e7}\u{2318}O",
            Command::ExportMarkdown => "\u{21e7}\u{2318}E",
            Command::ToggleEdit => "\u{2318}E",
            Command::FindInNote => "\u{2318}F",
            Command::FindReplace => "\u{2325}\u{2318}F",
            Command::InsertLink => "\u{21e7}\u{2318}K",
            Command::ImportObsidian
            | Command::ExportConfluence
            | Command::CopyForConfluence
            | Command::ExportOkf
            | Command::MarkVerified
            | Command::NeedsReview
            | Command::ReviewSuggestions
            | Command::FindSuggestions
            | Command::Insights
            | Command::OpenGraph
            | Command::MoveNote
            | Command::ArchiveNote
            | Command::RunSetup
            | Command::TakeTour
            | Command::About => "",
            | Command::ToggleFormatToolbar
            | Command::TakeTour => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A note by title (recent or fuzzy-matched): vault path.
    Note {
        rel: String,
    },
    /// A full-text match: vault path and the match excerpt, hits in `[ ]`.
    Content {
        rel: String,
        snippet: String,
    },
    Command(Command),
    /// A destination folder of the "Move to" picker (`""` is the dex root).
    Folder {
        path: String,
    },
}

impl Item {
    pub fn group(&self) -> &'static str {
        match self {
            Item::Note { .. } => "Notes",
            Item::Content { .. } => "In note text",
            Item::Command(_) => "Commands",
            Item::Folder { .. } => "Folders",
        }
    }
}

/// Title and folder of a vault path (`Area/Sub/Plan.md` -> `Plan`, `Area / Sub`).
pub fn title_and_folder(rel: &str) -> (&str, String) {
    let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    (
        name.strip_suffix(".md").unwrap_or(name),
        folder.replace('/', " / "),
    )
}

fn pattern(q: &str) -> Pattern {
    Pattern::parse(q, CaseMatching::Smart, Normalization::Smart)
}

fn commands(q: &str, matcher: &mut Matcher, max: usize) -> Vec<Item> {
    let labels: Vec<&str> = Command::ALL.iter().map(|c| c.label()).collect();
    pattern(q)
        .match_list(labels, matcher)
        .into_iter()
        .take(max)
        .filter_map(|(l, _)| Command::ALL.iter().find(|c| c.label() == l).copied())
        .map(Item::Command)
        .collect()
}

/// The palette list. `notes` is every vault path, most recently changed
/// first; `content` the full-text hits for `query` (path, snippet), best first.
pub fn results(query: &str, notes: &[String], content: &[(String, String)]) -> Vec<Item> {
    let mut matcher = Matcher::new(Config::DEFAULT);
    let q = query.trim();
    if q.is_empty() {
        let mut out: Vec<Item> = notes
            .iter()
            .take(MAX_RECENT)
            .map(|rel| Item::Note { rel: rel.clone() })
            .collect();
        out.extend(Command::ALL.iter().map(|c| Item::Command(*c)));
        return out;
    }
    if let Some(cmd) = q.strip_prefix('>') {
        return commands(cmd.trim(), &mut matcher, Command::ALL.len());
    }
    // Titles first: the file name weighs most, so match it alone, then the
    // full path as a fallback (so `arch nevio` finds `Nevio/Architecture`).
    let p = pattern(q);
    let mut path_matcher = Matcher::new({
        let mut c = Config::DEFAULT;
        c.set_match_paths();
        c
    });
    let mut scored: Vec<(&String, u32)> = notes
        .iter()
        .filter_map(|rel| {
            let (title, _) = title_and_folder(rel);
            let mut buf = Vec::new();
            let by_title = p
                .score(nucleo_matcher::Utf32Str::new(title, &mut buf), &mut matcher)
                .map(|s| s + 1000);
            let path = rel.strip_suffix(".md").unwrap_or(rel);
            let by_path = p.score(
                nucleo_matcher::Utf32Str::new(path, &mut buf),
                &mut path_matcher,
            );
            by_title.or(by_path).map(|s| (rel, s))
        })
        .collect();
    // Stable for equal scores: keep the recent-first input order.
    scored.sort_by_key(|(_, s)| std::cmp::Reverse(*s));
    let mut out: Vec<Item> = scored
        .iter()
        .take(MAX_TITLES)
        .map(|(rel, _)| Item::Note {
            rel: (*rel).clone(),
        })
        .collect();
    let listed: std::collections::HashSet<String> = out
        .iter()
        .filter_map(|i| match i {
            Item::Note { rel } => Some(rel.clone()),
            _ => None,
        })
        .collect();
    out.extend(
        content
            .iter()
            .filter(|(rel, _)| !listed.contains(rel))
            .take(MAX_CONTENT)
            .map(|(rel, snippet)| Item::Content {
                rel: rel.clone(),
                snippet: snippet.clone(),
            }),
    );
    out.extend(commands(q, &mut matcher, MAX_COMMANDS));
    out
}

/// How many folders the "Move to" picker lists at most.
pub const MAX_FOLDERS: usize = 60;

/// The folders of the "Move to" picker. `folders` are vault paths in tree
/// order (`""` is the dex root, always offered first when it matches);
/// `exclude` is where the note already is. Fuzzy on the whole path, so
/// `ui life` finds `00 Archi notes/001 UI Lifecycle`.
pub fn folder_results(query: &str, folders: &[String], exclude: &str) -> Vec<Item> {
    let q = query.trim();
    let pool = || folders.iter().filter(|f| f.as_str() != exclude);
    if q.is_empty() {
        return pool()
            .take(MAX_FOLDERS)
            .map(|f| Item::Folder { path: f.clone() })
            .collect();
    }
    let p = pattern(q);
    let mut m = Matcher::new({
        let mut c = Config::DEFAULT;
        c.set_match_paths();
        c
    });
    let mut scored: Vec<(&String, u32)> = pool()
        .filter_map(|f| {
            // The root has no name to match; call it what the list shows.
            let text = if f.is_empty() { "Dex root" } else { f.as_str() };
            let mut buf = Vec::new();
            let leaf = text.rsplit('/').next().unwrap_or(text);
            let by_leaf = p
                .score(nucleo_matcher::Utf32Str::new(leaf, &mut buf), &mut m)
                .map(|s| s + 1000);
            let by_path = p.score(nucleo_matcher::Utf32Str::new(text, &mut buf), &mut m);
            by_leaf.or(by_path).map(|s| (f, s))
        })
        .collect();
    scored.sort_by_key(|(_, s)| std::cmp::Reverse(*s));
    scored
        .into_iter()
        .take(MAX_FOLDERS)
        .map(|(f, _)| Item::Folder { path: f.clone() })
        .collect()
}

/// A snippet with its `[hit]` markers removed, and the byte ranges of the
/// hits in the cleaned text (for bold highlighting).
pub fn snippet_highlights(snippet: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut text = String::with_capacity(snippet.len());
    let mut ranges = Vec::new();
    let mut open = None;
    for c in snippet.chars() {
        match c {
            '[' if open.is_none() => open = Some(text.len()),
            ']' if open.is_some() => {
                let start = open.take().unwrap_or(0);
                if start < text.len() {
                    ranges.push(start..text.len());
                }
            }
            c => text.push(c),
        }
    }
    (text.replace('\n', " "), ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn notes() -> Vec<String> {
        [
            "00 Archi notes/004 Nevio/001 Cockpit.md",
            "02 Meeting Notes/Interview prototype - Marine.md",
            "Generic tasks.md",
            "AI in Design Factory.md",
            "00 Archi notes/Architecture review.md",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    fn rels(items: &[Item]) -> Vec<String> {
        items
            .iter()
            .filter_map(|i| match i {
                Item::Note { rel } | Item::Content { rel, .. } => Some(rel.clone()),
                Item::Command(_) | Item::Folder { .. } => None,
            })
            .collect()
    }

    #[test]
    fn empty_query_lists_recent_notes_then_commands() {
        let r = results("", &notes(), &[]);
        assert_eq!(rels(&r).len(), 5);
        assert!(matches!(r.last(), Some(Item::Command(_))));
    }

    #[test]
    fn titles_match_fuzzily_and_beat_paths() {
        let r = results("cokpit", &notes(), &[]);
        assert_eq!(
            rels(&r)[0],
            "00 Archi notes/004 Nevio/001 Cockpit.md",
            "a typo still finds it"
        );
        let r = results("archi review", &notes(), &[]);
        assert_eq!(rels(&r)[0], "00 Archi notes/Architecture review.md");
        let r = results("nevio cock", &notes(), &[]);
        assert!(
            rels(&r).contains(&"00 Archi notes/004 Nevio/001 Cockpit.md".to_string()),
            "folder words count"
        );
    }

    #[test]
    fn content_hits_follow_and_are_not_repeated() {
        let content = vec![
            (
                "Generic tasks.md".to_string(),
                "send the [cockpit] review".to_string(),
            ),
            (
                "00 Archi notes/004 Nevio/001 Cockpit.md".to_string(),
                "the [cockpit]".to_string(),
            ),
        ];
        let r = results("cockpit", &notes(), &content);
        assert!(matches!(&r[0], Item::Note { rel } if rel.ends_with("Cockpit.md")));
        let content_items: Vec<&Item> = r
            .iter()
            .filter(|i| matches!(i, Item::Content { .. }))
            .collect();
        assert_eq!(
            content_items.len(),
            1,
            "the title match is not listed twice"
        );
    }

    #[test]
    fn a_greater_than_sign_lists_commands_only() {
        let r = results(">set", &notes(), &[]);
        assert_eq!(r.first(), Some(&Item::Command(Command::Settings)));
        assert!(r.iter().all(|i| matches!(i, Item::Command(_))));
        assert!(results("new note", &notes(), &[]).contains(&Item::Command(Command::NewNote)));
    }

    #[test]
    fn snippets_lose_their_markers_and_keep_hit_ranges() {
        let (t, r) = snippet_highlights("the [cockpit] and [SSO]\nflow");
        assert_eq!(t, "the cockpit and SSO flow");
        assert_eq!(
            r.iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(),
            ["cockpit", "SSO"]
        );
    }

    #[test]
    fn about_command_is_found() {
        assert!(results("> about", &[], &[]).contains(&Item::Command(Command::About)));
        assert!(
            !Command::ALL
                .iter()
                .any(|c| c.label() == "Check for updates")
        );
    }
}
