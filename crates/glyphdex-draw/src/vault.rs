//! Loading drawings from disk: plain `.excalidraw` JSON and Obsidian
//! `.excalidraw.md` (LZ-String `compressed-json` or plain `json` fence).
//! Read-only: this module never writes.

use std::path::{Path, PathBuf};

use crate::schema::{self, Drawing};

#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    NoBlock,
    Decompress,
    Json(serde_json::Error),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::NoBlock => write!(f, "no compressed-json or json block"),
            Self::Decompress => write!(f, "LZ-String decompression failed"),
            Self::Json(e) => write!(f, "json: {e}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Extract the JSON text from an Obsidian Excalidraw markdown file.
pub fn json_from_markdown(md: &str) -> Result<String, LoadError> {
    for (fence, compressed) in [("```compressed-json", true), ("```json", false)] {
        if let Some(start) = md.find(fence) {
            let body = &md[start + fence.len()..];
            let end = body.find("```").ok_or(LoadError::NoBlock)?;
            let block = &body[..end];
            return if compressed {
                let packed: String = block.split_whitespace().collect();
                let utf16 = lz_str::decompress_from_base64(&packed).ok_or(LoadError::Decompress)?;
                String::from_utf16(&utf16).map_err(|_| LoadError::Decompress)
            } else {
                Ok(block.trim().to_string())
            };
        }
    }
    Err(LoadError::NoBlock)
}

/// Load one drawing file (`.excalidraw` or `.excalidraw.md`).
pub fn load(path: &Path) -> Result<Drawing, LoadError> {
    let text = std::fs::read_to_string(path).map_err(LoadError::Io)?;
    let json = if path.extension().is_some_and(|e| e == "md") {
        json_from_markdown(&text)?
    } else {
        text
    };
    schema::parse(&json).map_err(LoadError::Json)
}

/// All drawing files under `root` (`*.excalidraw` and `*.excalidraw.md`), sorted.
pub fn find_drawings(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Some(name) = p.file_name().and_then(|n| n.to_str())
                && (name.ends_with(".excalidraw") || name.ends_with(".excalidraw.md"))
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_json_fence_is_read() {
        let md = "# T\n```json\n{\"elements\":[]}\n```\n";
        assert_eq!(json_from_markdown(md).unwrap(), "{\"elements\":[]}");
    }

    #[test]
    fn compressed_fence_round_trips() {
        let json = r#"{"elements":[{"id":"a","type":"rectangle"}]}"#;
        let packed = lz_str::compress_to_base64(json);
        let md = format!("x\n```compressed-json\n{packed}\n```\n");
        assert_eq!(json_from_markdown(&md).unwrap(), json);
    }
}
