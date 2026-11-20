//! Export the open note from the app, through the `glyphdex-export` backends.
//!
//! Each export goes into its own folder inside the destination the user
//! picked (`<note> (markdown)` or `<note> (confluence)`), so repeated exports
//! replace their own files instead of scattering them. The destination may
//! not be inside the vault: exports are copies for elsewhere, and writing them
//! into the vault would add files (and notes) the user did not write.

use std::path::{Path, PathBuf};

use glyphdex_core::Note;
use glyphdex_export::{Backend, Warning, adf::Adf, svgmd::SvgMarkdown};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Standard markdown, one SVG per drawing (ADR 0003).
    Markdown,
    /// Confluence ADF JSON, one PNG per drawing and an upload manifest (ADR 0006).
    Confluence,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::Markdown => "Markdown + SVG",
            Format::Confluence => "Confluence (ADF)",
        }
    }

    fn folder_suffix(self) -> &'static str {
        match self {
            Format::Markdown => "markdown",
            Format::Confluence => "confluence",
        }
    }
}

/// What an export wrote.
#[derive(Debug)]
pub struct Done {
    pub dir: PathBuf,
    pub files: usize,
    pub warnings: Vec<Warning>,
}

impl Done {
    /// One line for the status bar.
    pub fn summary(&self, format: Format) -> String {
        let mut s = format!(
            "Exported as {} to {} ({} file{})",
            format.label(),
            self.dir.display(),
            self.files,
            if self.files == 1 { "" } else { "s" }
        );
        if !self.warnings.is_empty() {
            let n = self.warnings.len();
            s.push_str(&format!(
                ", {n} warning{}: {}",
                if n == 1 { "" } else { "s" },
                self.warnings[0].message
            ));
            if n > 1 {
                s.push_str(", \u{2026}");
            }
        }
        s
    }
}

/// HTML for pasting into the Confluence editor, plus what could not be carried.
pub fn confluence_html(text: &str, stem: &str) -> Result<(String, Vec<Warning>), String> {
    glyphdex_export::html::build(&Note::parse(text), stem)
        .map(|h| (h.html, h.warnings))
        .map_err(|e| format!("Copy failed: {e}"))
}

/// Status line after a copy.
pub fn copy_summary(warnings: &[Warning]) -> String {
    let mut s = String::from("Copied for Confluence: paste with Cmd+V in the editor");
    if let Some(w) = warnings.first() {
        let n = warnings.len();
        s.push_str(&format!(
            ", {n} warning{}: {}",
            if n == 1 { "" } else { "s" },
            w.message
        ));
    }
    s
}

/// Put `html` on the system clipboard as `public.html`, which is what the
/// Confluence editor reads when pasting rich content. GPUI's clipboard only
/// carries plain text and images, so on macOS this goes through `osascript`
/// (script on stdin, so a large inline PNG never meets the argument limit).
#[cfg(target_os = "macos")]
pub fn copy_html(html: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let hex: String = html.bytes().map(|b| format!("{b:02x}")).collect();
    let script = format!("set the clipboard to \u{ab}data HTML{hex}\u{bb}\n");
    let mut child = Command::new("osascript")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run osascript: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("osascript has no stdin")?
        .write_all(script.as_bytes())
        .map_err(|e| format!("Could not write to osascript: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("osascript failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not copy: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn copy_html(_html: &str) -> Result<(), String> {
    Err("Copy for Confluence needs macOS for now".into())
}

/// One line for the status bar after an OKF bundle export.
pub fn okf_summary(r: &glyphdex_export::okf::OkfReport) -> String {
    let mut s = format!(
        "Exported OKF bundle to {} ({} notes, {} assets, {} unresolved links, {} violations",
        r.dir.display(),
        r.notes,
        r.assets,
        r.unresolved_links,
        r.violations.len()
    );
    if let Some(v) = r.violations.first() {
        s.push_str(&format!(": {} {}", v.path, v.message));
    }
    s.push(')');
    s
}

/// True when `dest` is `vault` or inside it (symlinks resolved).
fn inside(dest: &Path, vault: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(dest).starts_with(canon(vault))
}

/// Export note `text` (file stem `stem`) as `format` into a folder inside
/// `dest`. Never reads or writes anything in `vault`.
pub fn export_note(
    text: &str,
    stem: &str,
    format: Format,
    dest: &Path,
    vault: Option<&Path>,
) -> Result<Done, String> {
    if vault.is_some_and(|v| inside(dest, v)) {
        return Err("Choose a folder outside the dex: exports are copies for elsewhere".into());
    }
    let note = Note::parse(text);
    let export = match format {
        Format::Markdown => SvgMarkdown.export(&note, stem),
        Format::Confluence => Adf.export(&note, stem),
    }
    .map_err(|e| format!("Export failed: {e}"))?;
    let dir = dest.join(format!("{stem} ({})", format.folder_suffix()));
    remove_previous(&dir, stem).map_err(|e| format!("Could not clear {}: {e}", dir.display()))?;
    export
        .write_to(&dir)
        .map_err(|e| format!("Could not write {}: {e}", dir.display()))?;
    Ok(Done {
        dir,
        files: export.files.len(),
        warnings: export.warnings,
    })
}

/// Remove what an earlier export of `stem` wrote into `dir` (files named
/// after the note, and the ADF upload manifest), so a drawing deleted since
/// leaves no stale SVG behind. Anything else in the folder is left alone.
fn remove_previous(dir: &Path, stem: &str) -> std::io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = name.starts_with(&format!("{stem}.")) || name.starts_with(&format!("{stem}-"));
        if entry.file_type()?.is_file() && (ours || name == "manifest.json") {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const NOTE: &str = "---\ncanvases:\n  d: {\"type\":\"excalidraw\",\"version\":2,\"elements\":[{\"id\":\"r\",\"type\":\"rectangle\",\"x\":0,\"y\":0,\"width\":40,\"height\":20}],\"appState\":{}}\n---\n# Plan\n\nText.\n\n{canvas: d}\n";

    #[test]
    fn markdown_export_writes_the_note_and_its_svg_in_its_own_folder() {
        let out = tempfile::tempdir().unwrap();
        let done = export_note(NOTE, "Plan", Format::Markdown, out.path(), None).unwrap();
        assert_eq!(done.dir, out.path().join("Plan (markdown)"));
        let md = std::fs::read_to_string(done.dir.join("Plan.md")).unwrap();
        assert!(md.contains("# Plan") && !md.contains("canvases:"), "{md}");
        let svgs = std::fs::read_dir(&done.dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "svg")
            })
            .count();
        assert_eq!(svgs, 1);
        assert_eq!(done.files, 2);
        assert!(done.summary(Format::Markdown).contains("2 files"));
    }

    #[test]
    fn confluence_export_writes_adf_json() {
        let out = tempfile::tempdir().unwrap();
        let done = export_note(NOTE, "Plan", Format::Confluence, out.path(), None).unwrap();
        let names: Vec<String> = std::fs::read_dir(&done.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|n| n.ends_with(".json")), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with(".png")), "{names:?}");
    }

    #[test]
    fn refuses_a_destination_inside_the_vault() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("sub")).unwrap();
        for dest in [vault.path().to_path_buf(), vault.path().join("sub")] {
            let err = export_note(NOTE, "Plan", Format::Markdown, &dest, Some(vault.path()));
            assert!(err.is_err(), "{dest:?}");
        }
        assert_eq!(
            std::fs::read_dir(vault.path()).unwrap().count(),
            1,
            "nothing written"
        );
        let elsewhere = tempfile::tempdir().unwrap();
        assert!(
            export_note(
                NOTE,
                "Plan",
                Format::Markdown,
                elsewhere.path(),
                Some(vault.path())
            )
            .is_ok()
        );
    }

    #[test]
    fn exporting_again_replaces_its_own_files_only() {
        let out = tempfile::tempdir().unwrap();
        let first = export_note(NOTE, "Plan", Format::Markdown, out.path(), None).unwrap();
        std::fs::write(first.dir.join("my notes.txt"), "keep").unwrap();
        // The drawing is gone in v2: its SVG must not linger.
        let again =
            export_note("# Plan\n\nv2\n", "Plan", Format::Markdown, out.path(), None).unwrap();
        let md = std::fs::read_to_string(again.dir.join("Plan.md")).unwrap();
        assert!(md.contains("v2"));
        let mut names: Vec<String> = std::fs::read_dir(&again.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["Plan.md", "my notes.txt"]);
        assert_eq!(
            std::fs::read_dir(out.path()).unwrap().count(),
            1,
            "one folder"
        );
    }
}
