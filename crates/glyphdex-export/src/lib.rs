//! glyphdex-export: export is a transform over the note model.
//!
//! A [`Backend`] walks a note's blocks and rewrites each into a target format.
//! Two backends share one diagram image step ([`diagram`]):
//!
//! - `svgmd::SvgMarkdown`: standard markdown plus one SVG per canvas (ADR 0003).
//! - `adf::Adf`: Atlassian Document Format JSON plus PNGs and a manifest (ADR 0006).
//!
//! No UI dependency.

pub mod adf;
pub mod diagram;
pub mod html;
pub mod okf;
pub mod svgmd;

use std::path::Path;

/// One file produced by an export, named relative to the output directory.
#[derive(Debug, Clone, PartialEq)]
pub struct OutFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Something the backend could not carry over faithfully. The text is always
/// emitted as a plain equivalent, never faked (EX5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// 1-based source line of the block (or task) that caused it.
    pub line: usize,
    /// Stable machine code, for example `wikilink` or `html`.
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Export {
    pub files: Vec<OutFile>,
    pub warnings: Vec<Warning>,
}

impl Export {
    pub fn file(&self, name: &str) -> Option<&OutFile> {
        self.files.iter().find(|f| f.name == name)
    }

    /// Writes every file into `dir` (created if missing). Never reads or
    /// modifies the source note.
    pub fn write_to(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        for f in &self.files {
            std::fs::write(dir.join(&f.name), &f.bytes)?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum ExportError {
    /// A canvas payload is not a valid Excalidraw scene.
    BadCanvas { id: String, reason: String },
    /// SVG to PNG rasterisation failed.
    Raster(String),
    /// Removing the `canvases:` payload left an invalid frontmatter.
    Frontmatter(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadCanvas { id, reason } => write!(f, "canvas {id}: {reason}"),
            Self::Raster(r) => write!(f, "rasterise: {r}"),
            Self::Frontmatter(r) => write!(f, "frontmatter: {r}"),
        }
    }
}

impl std::error::Error for ExportError {}

/// An export backend. `stem` is the output file stem (the note's file name
/// without extension); every file the backend writes starts with it.
pub trait Backend {
    fn export(&self, note: &glyphdex_core::Note, stem: &str) -> Result<Export, ExportError>;
}
