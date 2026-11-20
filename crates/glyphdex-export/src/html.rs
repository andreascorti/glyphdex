//! HTML for pasting into the Confluence editor ("Copy for Confluence").
//!
//! The Confluence web editor turns pasted HTML into native headings, lists,
//! tables, code blocks and links, and normally uploads pasted images as page
//! attachments. ADF cannot be pasted (it only goes in through the REST API),
//! so this backend reuses the ADF conversion and renders its node tree as HTML.
//! Diagrams become `<img>` tags with the PNG embedded as a `data:` URL, so one
//! paste carries everything. Mermaid blocks stay code blocks whose language is
//! `mermaid` (there is no renderer), which keeps them editable with the
//! Confluence Mermaid macro.

use serde_json::Value;

use crate::{ExportError, Warning, adf::Adf};
use glyphdex_core::Note;

#[derive(Debug)]
pub struct HtmlExport {
    pub html: String,
    pub warnings: Vec<Warning>,
}

pub fn build(note: &Note, stem: &str) -> Result<HtmlExport, ExportError> {
    let built = Adf.build(note, stem)?;
    let mut r = Render {
        out: String::new(),
        images: built
            .images
            .iter()
            .map(|i| (i.media_id.clone(), i.png.bytes.clone()))
            .collect(),
    };
    r.children(&built.document);
    Ok(HtmlExport {
        html: format!("<meta charset=\"utf-8\">{}", r.out),
        warnings: built.warnings,
    })
}

struct Render {
    out: String,
    images: Vec<(String, Vec<u8>)>,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn kind(n: &Value) -> &str {
    n["type"].as_str().unwrap_or("")
}

impl Render {
    fn children(&mut self, n: &Value) {
        for c in n["content"].as_array().into_iter().flatten() {
            self.node(c);
        }
    }

    fn wrap(&mut self, tag: &str, n: &Value) {
        self.out.push_str(&format!("<{tag}>"));
        self.children(n);
        self.out.push_str(&format!("</{tag}>"));
    }

    fn node(&mut self, n: &Value) {
        match kind(n) {
            "paragraph" => self.wrap("p", n),
            "heading" => {
                let level = n["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6);
                self.wrap(&format!("h{level}"), n);
            }
            "bulletList" => self.wrap("ul", n),
            "orderedList" => self.wrap("ol", n),
            "listItem" => self.wrap("li", n),
            "blockquote" => self.wrap("blockquote", n),
            "rule" => self.out.push_str("<hr>"),
            "hardBreak" => self.out.push_str("<br>"),
            "table" => self.wrap("table", n),
            "tableRow" => self.wrap("tr", n),
            "tableHeader" => self.wrap("th", n),
            "tableCell" => self.wrap("td", n),
            "codeBlock" => {
                let lang = n["attrs"]["language"].as_str().unwrap_or("");
                let class = if lang.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"language-{}\"", esc(lang))
                };
                self.out.push_str(&format!("<pre><code{class}>"));
                for c in n["content"].as_array().into_iter().flatten() {
                    self.out.push_str(&esc(c["text"].as_str().unwrap_or("")));
                }
                self.out.push_str("</code></pre>");
            }
            "panel" => {
                let label = match n["attrs"]["panelType"].as_str().unwrap_or("info") {
                    "note" => "Note",
                    "tip" => "Tip",
                    "warning" => "Warning",
                    "error" => "Error",
                    "success" => "Success",
                    _ => "Info",
                };
                self.out
                    .push_str(&format!("<blockquote><p><strong>{label}</strong></p>"));
                self.children(n);
                self.out.push_str("</blockquote>");
            }
            // Pasted task lists do not survive; a checkbox glyph does.
            "taskList" => {
                self.out.push_str("<ul>");
                for item in n["content"].as_array().into_iter().flatten() {
                    let done = item["attrs"]["state"] == "DONE";
                    self.out.push_str(if done {
                        "<li>\u{2611} "
                    } else {
                        "<li>\u{2610} "
                    });
                    self.children(item);
                    self.out.push_str("</li>");
                }
                self.out.push_str("</ul>");
            }
            "mediaSingle" => {
                for m in n["content"].as_array().into_iter().flatten() {
                    self.media(m);
                }
            }
            "text" => self.text(n),
            _ => self.children(n),
        }
    }

    fn media(&mut self, m: &Value) {
        let id = m["attrs"]["id"].as_str().unwrap_or("");
        let Some((_, png)) = self.images.iter().find(|(i, _)| i == id) else {
            return;
        };
        let (w, h) = (&m["attrs"]["width"], &m["attrs"]["height"]);
        self.out.push_str(&format!(
            "<p><img alt=\"{}\" width=\"{w}\" height=\"{h}\" src=\"data:image/png;base64,{}\"></p>",
            esc(m["attrs"]["alt"].as_str().unwrap_or("")),
            base64(png)
        ));
    }

    fn text(&mut self, n: &Value) {
        let mut open = String::new();
        let mut close = String::new();
        for m in n["marks"].as_array().into_iter().flatten() {
            let (o, c) = match m["type"].as_str().unwrap_or("") {
                "strong" => ("<strong>".to_string(), "</strong>"),
                "em" => ("<em>".to_string(), "</em>"),
                "strike" => ("<s>".to_string(), "</s>"),
                "code" => ("<code>".to_string(), "</code>"),
                "link" => (
                    format!(
                        "<a href=\"{}\">",
                        esc(m["attrs"]["href"].as_str().unwrap_or(""))
                    ),
                    "</a>",
                ),
                _ => continue,
            };
            open.push_str(&o);
            close.insert_str(0, c);
        }
        self.out.push_str(&open);
        self.out.push_str(&esc(n["text"].as_str().unwrap_or("")));
        self.out.push_str(&close);
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(md: &str) -> String {
        build(&Note::parse(md), "n").unwrap().html
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

    #[test]
    fn prose_becomes_native_html() {
        let h = html("# T\n\nsome **bold** and `code` [x](https://e.com)\n\n- a\n- b\n");
        assert!(h.contains("<h1>T</h1>"), "{h}");
        assert!(h.contains("<strong>bold</strong>"), "{h}");
        assert!(h.contains("<code>code</code>"), "{h}");
        assert!(h.contains("<a href=\"https://e.com\">x</a>"), "{h}");
        assert!(
            h.contains("<ul><li><p>a</p></li>") || h.contains("<ul><li>a</li>"),
            "{h}"
        );
    }

    #[test]
    fn mermaid_stays_a_code_block_with_its_language() {
        let h = html("```mermaid\ngraph TD\n  A-->B\n```\n");
        assert!(
            h.contains("<pre><code class=\"language-mermaid\">graph TD\n  A--&gt;B"),
            "{h}"
        );
    }

    #[test]
    fn text_is_escaped() {
        assert!(html("a < b & c\n").contains("a &lt; b &amp; c"));
    }

    #[test]
    fn canvas_becomes_an_embedded_png() {
        let note = "---\ncanvases:\n  d: {\"type\":\"excalidraw\",\"version\":2,\"elements\":[{\"id\":\"r\",\"type\":\"rectangle\",\"x\":0,\"y\":0,\"width\":40,\"height\":20}],\"appState\":{}}\n---\n{canvas: d}\n";
        let h = html(note);
        assert!(h.contains("<img alt=\"canvas:d\""), "{h}");
        // base64 of the PNG signature
        assert!(h.contains("src=\"data:image/png;base64,iVBORw0KGgo"), "{h}");
    }

    #[test]
    fn tasks_get_checkbox_glyphs() {
        let h = html("- [ ] open\n- [x] done\n");
        assert!(h.contains("\u{2610} ") && h.contains("\u{2611} "), "{h}");
    }
}
