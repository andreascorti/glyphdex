//! Confluence ADF backend (ADR 0006, decisions EX2 to EX5).
//!
//! Prose goes through a markdown parser and is rewritten node by node into
//! Atlassian Document Format. Diagrams become `mediaSingle` nodes that point at
//! a PNG written beside the document.
//!
//! ADF media cannot carry bytes: Confluence references an uploaded attachment
//! by id. The `media.attrs.id` written here is therefore a PLACEHOLDER, listed
//! in `manifest.json`. After uploading each PNG to the page, replace every
//! placeholder id with the attachment's media id (and set `collection`).
//!
//! Constructs ADF cannot carry without Confluence-side ids (wikilinks, embeds,
//! @-mentions, relative links, raw HTML) are emitted as plain text and listed in
//! the returned warnings. They are never faked (EX5).

use std::cell::Cell;
use std::iter::Peekable;
use std::rc::Rc;

use glyphdex_core::{BlockKind, Note, Task, TaskState};
use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

use crate::{Backend, Export, ExportError, OutFile, Warning, diagram};

pub struct Adf;

/// A diagram rendered to PNG, referenced from the document by `media_id`.
#[derive(Debug, Clone)]
pub struct AdfImage {
    pub file: String,
    /// Placeholder written into the ADF; replace after uploading `file`.
    pub media_id: String,
    /// `canvas:<id>` or the like.
    pub source: String,
    pub png: diagram::Png,
}

#[derive(Debug)]
pub struct AdfExport {
    pub document: Value,
    pub images: Vec<AdfImage>,
    pub warnings: Vec<Warning>,
}

impl Adf {
    pub fn build(&self, note: &Note, stem: &str) -> Result<AdfExport, ExportError> {
        let mut c = Conv::default();
        let mut content: Vec<Value> = Vec::new();
        let mut tasks: Vec<Value> = Vec::new();
        let mut images: Vec<AdfImage> = Vec::new();
        for b in &note.blocks {
            let raw = note.block_text(b);
            if let BlockKind::Task(i) = &b.kind {
                if raw.trim_start().starts_with('>') {
                    c.base_line = b.line;
                    c.warn(
                        "task-in-quote",
                        "task inside a quote or callout is hoisted to a top-level task list",
                    );
                }
                tasks.push(c.task_item(&note.tasks[*i]));
                continue;
            }
            // Tasks separated only by blank lines stay one list.
            if matches!(b.kind, BlockKind::Markdown) && raw.trim().is_empty() {
                continue;
            }
            if !tasks.is_empty() {
                content.push(c.task_list(std::mem::take(&mut tasks)));
            }
            c.base_line = b.line;
            match &b.kind {
                BlockKind::Frontmatter | BlockKind::Task(_) => {}
                BlockKind::Markdown | BlockKind::Code { .. } => {
                    content.extend(c.markdown(raw, b.line));
                }
                BlockKind::Diagram(_) => {
                    c.warn(
                        "diagram-unrendered",
                        "mermaid/plantuml has no renderer yet; exported as a code block",
                    );
                    content.extend(c.markdown(raw, b.line));
                }
                BlockKind::Canvas { id } => {
                    match canvas_image(note, stem, id) {
                        Ok(img) => {
                            content.push(media_single(&img));
                            images.push(img);
                        }
                        Err(why) => {
                            c.warn("canvas-unrendered", &format!("{{canvas: {id}}}: {why}"));
                            content.push(paragraph(vec![text(raw.trim(), &[])]));
                        }
                    };
                }
            }
        }
        if !tasks.is_empty() {
            content.push(c.task_list(tasks));
        }
        if content.is_empty() {
            content.push(json!({"type": "paragraph"}));
        }
        let mut document = json!({"version": 1, "type": "doc", "content": content});
        resolve_softbreaks(&mut document);
        Ok(AdfExport {
            document,
            images,
            warnings: c.warnings,
        })
    }
}

impl Backend for Adf {
    fn export(&self, note: &Note, stem: &str) -> Result<Export, ExportError> {
        let built = self.build(note, stem)?;
        let manifest = json!({
            "document": format!("{stem}.adf.json"),
            "instructions": "Every mediaId is a placeholder. Upload each PNG as an attachment of the target Confluence page, then replace each mediaId in the ADF with the id of the uploaded attachment (and set media.attrs.collection to the page's collection) before pasting or pushing.",
            "images": built.images.iter().map(|i| json!({
                "file": i.file,
                "mediaId": i.media_id,
                "source": i.source,
                "width": i.png.display_width,
                "height": i.png.display_height,
            })).collect::<Vec<_>>(),
            "warnings": built.warnings.iter().map(|w| json!({
                "line": w.line, "code": w.code, "message": w.message,
            })).collect::<Vec<_>>(),
        });
        let pretty = |v: &Value| format!("{}\n", serde_json::to_string_pretty(v).unwrap());
        let mut files = vec![
            OutFile {
                name: format!("{stem}.adf.json"),
                bytes: pretty(&built.document).into_bytes(),
            },
            OutFile {
                name: "manifest.json".into(),
                bytes: pretty(&manifest).into_bytes(),
            },
        ];
        files.extend(built.images.into_iter().map(|i| OutFile {
            name: i.file,
            bytes: i.png.bytes,
        }));
        Ok(Export {
            files,
            warnings: built.warnings,
        })
    }
}

fn canvas_image(note: &Note, stem: &str, id: &str) -> Result<AdfImage, String> {
    let payload = note
        .frontmatter
        .iter()
        .flat_map(|f| &f.canvases)
        .find(|c| c.id == id)
        .ok_or("no payload under `canvases:`")?;
    let svg = diagram::canvas_svg(id, &payload.value).map_err(|e| e.to_string())?;
    let png = diagram::svg_to_png(&svg).map_err(|e| e.to_string())?;
    let file = format!("{stem}-{id}.png");
    Ok(AdfImage {
        media_id: format!("GLYPHDEX-PLACEHOLDER-{file}"),
        source: format!("canvas:{id}"),
        file,
        png,
    })
}

fn media_single(img: &AdfImage) -> Value {
    json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [{
    "type": "media",
    "attrs": {
        "type": "file",
        "id": img.media_id,
        "collection": "",
        "alt": img.source,
        "width": img.png.display_width,
        "height": img.png.display_height,
    }}]})
}

// ---- node helpers ----

fn text(s: &str, marks: &[Value]) -> Value {
    if marks.is_empty() {
        json!({"type": "text", "text": s})
    } else {
        json!({"type": "text", "text": s, "marks": marks})
    }
}

fn paragraph(content: Vec<Value>) -> Value {
    if content.is_empty() {
        json!({"type": "paragraph"})
    } else {
        json!({"type": "paragraph", "content": content})
    }
}

fn kind(n: &Value) -> &str {
    n["type"].as_str().unwrap_or("")
}

/// Appends text, merging into the previous text node when the marks match.
fn push_text(nodes: &mut Vec<Value>, s: &str, marks: &[Value]) {
    if s.is_empty() {
        return;
    }
    if let Some(last) = nodes.last_mut()
        && kind(last) == "text"
        && last["marks"].as_array().map_or(&[][..], |m| m.as_slice()) == marks
    {
        let merged = format!("{}{s}", last["text"].as_str().unwrap_or(""));
        last["text"] = Value::String(merged);
        return;
    }
    nodes.push(text(s, marks));
}

fn add_mark(nodes: &mut [Value], mark: Value) {
    for n in nodes.iter_mut().filter(|n| kind(n) == "text") {
        let marks = n["marks"].as_array().cloned().unwrap_or_default();
        if !marks.iter().any(|m| m["type"] == "code") {
            let mut marks = marks;
            marks.push(mark.clone());
            n["marks"] = Value::Array(marks);
        }
    }
}

fn plain(n: &Value) -> String {
    if let Some(t) = n["text"].as_str() {
        return t.to_string();
    }
    n["content"].as_array().map_or_else(String::new, |c| {
        c.iter().map(plain).collect::<Vec<_>>().join(" ")
    })
}

/// Replaces the `softbreak` placeholder (kept until callouts are detected)
/// with a space.
fn resolve_softbreaks(v: &mut Value) {
    let Some(arr) = v.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    for c in arr.iter_mut() {
        resolve_softbreaks(c);
    }
    let old = std::mem::take(arr);
    for n in old {
        if kind(&n) == "softbreak" {
            push_text(arr, " ", &[]);
        } else if kind(&n) == "text" {
            let marks = n["marks"].as_array().cloned().unwrap_or_default();
            push_text(arr, n["text"].as_str().unwrap_or(""), &marks);
        } else {
            arr.push(n);
        }
    }
}

fn local_id(n: usize) -> String {
    let fnv = |seed: u64| {
        let mut h = 0xcbf29ce484222325u64 ^ seed;
        for b in format!("glyphdex-adf-{n}").bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
        h
    };
    let (a, b) = (fnv(1), fnv(2));
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        (b >> 52) & 0xfff,
        b & 0xffff_ffff_ffff
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Ctx {
    Doc,
    Panel,
    Quote,
    Item,
    Cell,
}

fn allowed(ctx: Ctx, t: &str) -> bool {
    match ctx {
        Ctx::Doc => true,
        Ctx::Panel => matches!(
            t,
            "paragraph"
                | "heading"
                | "bulletList"
                | "orderedList"
                | "codeBlock"
                | "mediaSingle"
                | "rule"
                | "taskList"
        ),
        Ctx::Quote => matches!(
            t,
            "paragraph" | "orderedList" | "bulletList" | "codeBlock" | "mediaSingle"
        ),
        Ctx::Item => matches!(
            t,
            "paragraph" | "bulletList" | "orderedList" | "taskList" | "mediaSingle" | "codeBlock"
        ),
        Ctx::Cell => t != "table",
    }
}

fn panel_type(callout: &str) -> Option<&'static str> {
    Some(match callout {
        "note" | "example" | "quote" | "cite" => "note",
        "info" | "abstract" | "summary" | "tldr" | "todo" | "question" | "faq" | "help" => "info",
        "tip" | "hint" | "important" => "tip",
        "warning" | "caution" | "attention" => "warning",
        "danger" | "error" | "bug" | "failure" | "fail" | "missing" => "error",
        "success" | "check" | "done" => "success",
        _ => return None,
    })
}

type Ev<'a> = Peekable<Box<dyn Iterator<Item = Event<'a>> + 'a>>;

#[derive(Default)]
struct Run {
    nodes: Vec<Value>,
    /// Block nodes an inline run produced (images), placed after its paragraph.
    blocks: Vec<Value>,
}

#[derive(Default)]
struct Conv {
    warnings: Vec<Warning>,
    base_line: usize,
    text: String,
    cur: Rc<Cell<usize>>,
    ids: usize,
}

impl Conv {
    fn warn(&mut self, code: &'static str, message: &str) {
        let upto = self.cur.get().min(self.text.len());
        let extra = self.text.get(..upto).map_or(0, |s| s.matches('\n').count());
        self.warnings.push(Warning {
            line: self.base_line + extra,
            code,
            message: message.to_string(),
        });
    }

    fn next_id(&mut self) -> String {
        self.ids += 1;
        local_id(self.ids)
    }

    /// Parses a markdown block and returns its ADF nodes.
    fn markdown(&mut self, md: &str, line: usize) -> Vec<Value> {
        self.base_line = line;
        self.text = md.to_string();
        self.cur.set(0);
        let cur = self.cur.clone();
        let opts =
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_WIKILINKS;
        let src = self.text.clone();
        let it: Box<dyn Iterator<Item = Event>> = Box::new(
            Parser::new_ext(&src, opts)
                .into_offset_iter()
                .map(move |(e, r)| {
                    cur.set(r.start);
                    e
                }),
        );
        let mut it: Ev = it.peekable();
        let mut out = Vec::new();
        while it.peek().is_some() {
            out.extend(self.blocks(&mut it));
            it.next_if(|e| matches!(e, Event::End(_)));
        }
        self.fit(out, Ctx::Doc)
    }

    fn task_item(&mut self, t: &Task) -> Value {
        let mut inline = self.inline_of(&t.description, t.line);
        let mut meta = Vec::new();
        for (label, d) in [
            ("due", t.due),
            ("scheduled", t.scheduled),
            ("start", t.start),
        ] {
            if let Some(d) = d {
                meta.push(format!("{label} {d}"));
            }
        }
        if let Some(p) = t.priority {
            meta.push(format!("priority {p:?}").to_lowercase());
        }
        if let Some(r) = &t.recurrence {
            meta.push(format!("repeats {r}"));
        }
        let state = match t.state {
            TaskState::Done => "DONE",
            TaskState::Cancelled => {
                self.base_line = t.line;
                self.warn("task-state", "cancelled task exported as DONE with strike");
                add_mark(&mut inline, json!({"type": "strike"}));
                "DONE"
            }
            TaskState::InProgress | TaskState::Other(_) => {
                self.base_line = t.line;
                self.warn(
                    "task-state",
                    "in-progress or custom task state exported as TODO",
                );
                "TODO"
            }
            TaskState::Todo => "TODO",
        };
        if !meta.is_empty() {
            push_text(&mut inline, &format!(" ({})", meta.join(", ")), &[]);
        }
        let mut item = json!({"type": "taskItem",
            "attrs": {"localId": self.next_id(), "state": state}});
        if !inline.is_empty() {
            item["content"] = Value::Array(inline);
        }
        item
    }

    fn task_list(&mut self, items: Vec<Value>) -> Value {
        json!({"type": "taskList", "attrs": {"localId": self.next_id()}, "content": items})
    }

    /// Inline nodes of a one-line markdown fragment (a task description).
    fn inline_of(&mut self, md: &str, line: usize) -> Vec<Value> {
        let nodes = self.markdown(md, line);
        match nodes.into_iter().next() {
            Some(p) if kind(&p) == "paragraph" => {
                p["content"].as_array().cloned().unwrap_or_default()
            }
            Some(other) => vec![text(&plain(&other), &[])],
            None => Vec::new(),
        }
    }

    // ---- block level ----

    /// Consumes block events until the enclosing End (not consumed) or the end.
    fn blocks(&mut self, it: &mut Ev) -> Vec<Value> {
        let mut out = Vec::new();
        loop {
            match it.peek() {
                None | Some(Event::End(_)) => break,
                Some(Event::Start(tag)) => {
                    let tag = tag.clone();
                    self.block_start(it, tag, &mut out);
                }
                Some(Event::Rule) => {
                    it.next();
                    out.push(json!({"type": "rule"}));
                }
                Some(Event::Html(_)) => {
                    if let Some(Event::Html(h)) = it.next() {
                        self.warn("html", "raw HTML emitted as plain text");
                        out.push(paragraph(vec![text(h.trim_end(), &[])]));
                    }
                }
                Some(
                    Event::Text(_)
                    | Event::Code(_)
                    | Event::SoftBreak
                    | Event::HardBreak
                    | Event::InlineHtml(_)
                    | Event::FootnoteReference(_),
                ) => {
                    let run = self.inline_run(it, &[]);
                    out.push(paragraph(run.nodes));
                    out.extend(run.blocks);
                }
                Some(_) => {
                    it.next();
                }
            }
        }
        out
    }

    fn block_start(&mut self, it: &mut Ev, tag: Tag, out: &mut Vec<Value>) {
        match tag {
            Tag::Paragraph | Tag::Heading { .. } => {
                it.next();
                let run = self.inline_run(it, &[]);
                it.next();
                if let Tag::Heading { level, .. } = tag {
                    out.push(json!({"type": "heading", "attrs": {"level": level as u8},
                        "content": run.nodes}));
                } else if !run.nodes.is_empty() {
                    out.push(paragraph(run.nodes));
                }
                out.extend(run.blocks);
            }
            Tag::BlockQuote(_) => {
                it.next();
                let inner = self.blocks(it);
                it.next();
                out.push(self.quote(inner));
            }
            Tag::CodeBlock(k) => {
                it.next();
                let mut code = String::new();
                while let Some(Event::Text(t)) = it.next_if(|e| matches!(e, Event::Text(_))) {
                    code.push_str(&t);
                }
                it.next();
                let mut node = json!({"type": "codeBlock"});
                if let CodeBlockKind::Fenced(info) = k
                    && let Some(lang) = info.split_whitespace().next()
                {
                    node["attrs"] = json!({"language": lang});
                }
                let code = code.strip_suffix('\n').unwrap_or(&code);
                if !code.is_empty() {
                    node["content"] = json!([text(code, &[])]);
                }
                out.push(node);
            }
            Tag::List(first) => {
                it.next();
                let mut items = Vec::new();
                while let Some(ev) = it.peek() {
                    match ev {
                        Event::Start(Tag::Item) => {
                            it.next();
                            let inner = self.blocks(it);
                            it.next();
                            let mut c = self.fit(inner, Ctx::Item);
                            if c.is_empty() {
                                c.push(json!({"type": "paragraph"}));
                            }
                            items.push(json!({"type": "listItem", "content": c}));
                        }
                        Event::End(_) => break,
                        _ => {
                            it.next();
                        }
                    }
                }
                it.next();
                if items.is_empty() {
                    return;
                }
                out.push(match first {
                    Some(n) => json!({"type": "orderedList", "attrs": {"order": n},
                        "content": items}),
                    None => json!({"type": "bulletList", "content": items}),
                });
            }
            Tag::Table(_) => {
                it.next();
                let mut rows = Vec::new();
                while let Some(ev) = it.peek() {
                    match ev {
                        Event::Start(Tag::TableHead) => {
                            it.next();
                            let cells = self.cells(it, "tableHeader");
                            it.next();
                            rows.push(json!({"type": "tableRow", "content": cells}));
                        }
                        Event::Start(Tag::TableRow) => {
                            it.next();
                            let cells = self.cells(it, "tableCell");
                            it.next();
                            rows.push(json!({"type": "tableRow", "content": cells}));
                        }
                        Event::End(_) => break,
                        _ => {
                            it.next();
                        }
                    }
                }
                it.next();
                if !rows.is_empty() {
                    out.push(json!({"type": "table",
                        "attrs": {"isNumberColumnEnabled": false, "layout": "default"},
                        "content": rows}));
                }
            }
            Tag::HtmlBlock => {
                it.next();
                let mut html = String::new();
                while let Some(Event::Html(h)) = it.next_if(|e| matches!(e, Event::Html(_))) {
                    html.push_str(&h);
                }
                it.next();
                self.warn("html", "raw HTML emitted as plain text");
                if !html.trim().is_empty() {
                    out.push(paragraph(vec![text(html.trim_end(), &[])]));
                }
            }
            Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Link { .. }
            | Tag::Image { .. } => {
                let run = self.inline_run(it, &[]);
                out.push(paragraph(run.nodes));
                out.extend(run.blocks);
            }
            _ => {
                // Footnote definitions and anything else: keep the content.
                it.next();
                let inner = self.blocks(it);
                it.next();
                out.extend(inner);
            }
        }
    }

    fn cells(&mut self, it: &mut Ev, cell_type: &str) -> Vec<Value> {
        let mut cells = Vec::new();
        while let Some(ev) = it.peek() {
            match ev {
                Event::Start(Tag::TableCell) => {
                    it.next();
                    let run = self.inline_run(it, &[]);
                    it.next();
                    let mut content = vec![paragraph(run.nodes)];
                    content.extend(run.blocks);
                    let content = self.fit(content, Ctx::Cell);
                    cells.push(json!({"type": cell_type, "content": content}));
                }
                Event::End(_) => break,
                _ => {
                    it.next();
                }
            }
        }
        cells
    }

    /// `> [!type] Title` becomes a panel; any other quote a blockquote.
    fn quote(&mut self, mut inner: Vec<Value>) -> Value {
        let head = inner
            .first()
            .filter(|p| kind(p) == "paragraph")
            .and_then(|p| {
                let first = p["content"].get(0)?;
                let t = first["text"].as_str()?;
                let rest = t.strip_prefix("[!")?;
                let close = rest.find(']')?;
                let name = &rest[..close];
                (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-'))
                    .then(|| (name.to_lowercase(), rest[close + 1..].to_string()))
            });
        let Some((name, after)) = head else {
            let c = self.fit(inner, Ctx::Quote);
            let c = if c.is_empty() {
                vec![json!({"type": "paragraph"})]
            } else {
                c
            };
            return json!({"type": "blockquote", "content": c});
        };
        let ptype = panel_type(&name).unwrap_or_else(|| {
            self.warn(
                "callout",
                &format!("unknown callout type `{name}` exported as a note panel"),
            );
            "note"
        });
        let after = after
            .trim_start_matches(['+', '-'])
            .trim_start()
            .to_string();
        let mut nodes: Vec<Value> = inner[0]["content"].as_array().cloned().unwrap_or_default();
        nodes.remove(0);
        if !after.is_empty() {
            let marks = first_marks(&inner[0]);
            nodes.insert(0, text(&after, &marks));
        }
        let split = nodes.iter().position(|n| kind(n) == "softbreak");
        let (mut title, body) = match split {
            Some(i) => {
                let body = nodes.split_off(i + 1);
                nodes.pop();
                (nodes, body)
            }
            None => (nodes, Vec::new()),
        };
        let mut content = Vec::new();
        if !title.is_empty() {
            add_mark(&mut title, json!({"type": "strong"}));
            content.push(paragraph(title));
        }
        if !body.is_empty() {
            content.push(paragraph(body));
        }
        inner.remove(0);
        content.extend(inner);
        let mut content = self.fit(content, Ctx::Panel);
        if content.is_empty() {
            content.push(json!({"type": "paragraph"}));
        }
        json!({"type": "panel", "attrs": {"panelType": ptype}, "content": content})
    }

    /// Rewrites children a container cannot hold into ones it can.
    fn fit(&mut self, nodes: Vec<Value>, ctx: Ctx) -> Vec<Value> {
        let mut out = Vec::new();
        for n in nodes {
            let t = kind(&n).to_string();
            if allowed(ctx, &t) {
                out.push(n);
                continue;
            }
            match t.as_str() {
                "heading" => {
                    let mut c = n["content"].as_array().cloned().unwrap_or_default();
                    add_mark(&mut c, json!({"type": "strong"}));
                    out.push(paragraph(c));
                }
                "blockquote" | "panel" => {
                    let c = n["content"].as_array().cloned().unwrap_or_default();
                    out.extend(self.fit(c, ctx));
                }
                _ => {
                    self.warn(
                        "structure",
                        &format!("{t} is not allowed here in ADF; emitted as plain text"),
                    );
                    out.push(paragraph(vec![text(&plain(&n), &[])]));
                }
            }
        }
        out
    }

    // ---- inline level ----

    /// Consumes inline events until a block-level event or an End (not consumed).
    fn inline_run(&mut self, it: &mut Ev, marks: &[Value]) -> Run {
        let mut run = Run::default();
        loop {
            match it.peek() {
                None | Some(Event::End(_) | Event::Rule | Event::Html(_)) => break,
                Some(Event::Start(t)) if !is_inline_tag(t) => break,
                _ => {}
            }
            let Some(ev) = it.next() else { break };
            match ev {
                Event::Text(s) => {
                    self.mentions(&s, marks);
                    push_text(&mut run.nodes, &s, marks);
                }
                Event::Code(s) => {
                    // ADF allows only link marks beside `code`; bold or italic
                    // around inline code is dropped.
                    let mut m: Vec<Value> = marks
                        .iter()
                        .filter(|m| m["type"] == "link")
                        .cloned()
                        .collect();
                    m.push(json!({"type": "code"}));
                    run.nodes.push(text(&s, &m));
                }
                Event::SoftBreak => run.nodes.push(json!({"type": "softbreak"})),
                Event::HardBreak => run.nodes.push(json!({"type": "hardBreak"})),
                Event::InlineHtml(h) => {
                    self.warn("html", "raw HTML emitted as plain text");
                    push_text(&mut run.nodes, &h, marks);
                }
                Event::FootnoteReference(f) => push_text(&mut run.nodes, &format!("[^{f}]"), marks),
                Event::Start(tag) => self.inline_tag(it, tag, marks, &mut run),
                _ => {}
            }
        }
        run
    }

    fn inline_tag(&mut self, it: &mut Ev, tag: Tag, marks: &[Value], run: &mut Run) {
        let with = |m: &[Value], mark: Value| {
            let mut v = m.to_vec();
            v.push(mark);
            v
        };
        match tag {
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough => {
                let name = match tag {
                    Tag::Emphasis => "em",
                    Tag::Strong => "strong",
                    _ => "strike",
                };
                let sub = self.inline_run(it, &with(marks, json!({"type": name})));
                it.next();
                merge(run, sub);
            }
            Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            } => {
                if matches!(link_type, LinkType::WikiLink { .. }) {
                    let sub = self.inline_run(it, marks);
                    it.next();
                    self.warn(
                        "wikilink",
                        &format!("[[{dest_url}]] has no Confluence page id; emitted as plain text"),
                    );
                    merge(run, sub);
                    return;
                }
                let href = if link_type == LinkType::Email {
                    format!("mailto:{dest_url}")
                } else {
                    dest_url.to_string()
                };
                if !href.starts_with('#') && !href.contains(':') {
                    self.warn(
                        "relative-link",
                        &format!("relative link `{href}` will not resolve in Confluence"),
                    );
                }
                let mut attrs = json!({"href": href});
                if !title.is_empty() {
                    attrs["title"] = json!(title.to_string());
                }
                let sub =
                    self.inline_run(it, &with(marks, json!({"type": "link", "attrs": attrs})));
                it.next();
                merge(run, sub);
            }
            Tag::Image {
                link_type,
                dest_url,
                ..
            } => {
                let alt = collect_plain(it);
                if matches!(link_type, LinkType::WikiLink { .. }) {
                    self.warn(
                        "embed",
                        &format!("embed ![[{dest_url}]] is not exported; emitted as plain text"),
                    );
                    push_text(&mut run.nodes, &dest_url, marks);
                } else if dest_url.starts_with("http://") || dest_url.starts_with("https://") {
                    run.blocks
                        .push(json!({"type": "mediaSingle", "attrs": {"layout": "center"},
                        "content": [{"type": "media", "attrs": {
                            "type": "external", "url": dest_url.to_string(), "alt": alt}}]}));
                } else {
                    self.warn(
                        "local-image",
                        &format!("local image `{dest_url}` cannot be referenced from ADF; emitted as plain text"),
                    );
                    push_text(&mut run.nodes, &format!("[image: {dest_url}]"), marks);
                }
            }
            _ => {}
        }
    }

    /// Flags tokens that look like @-mentions; they stay plain text (EX5).
    fn mentions(&mut self, s: &str, marks: &[Value]) {
        if marks.iter().any(|m| m["type"] == "link") {
            return;
        }
        for tok in s.split_whitespace() {
            let tok = tok.trim_end_matches([',', '.', ';', ':', '!', '?', ')']);
            if tok.len() > 1
                && tok.starts_with('@')
                && tok[1..]
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
            {
                self.warn(
                    "mention",
                    &format!("{tok} left as plain text; ADF mentions need an Atlassian account id"),
                );
            }
        }
    }
}

fn first_marks(p: &Value) -> Vec<Value> {
    p["content"][0]["marks"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn is_inline_tag(t: &Tag) -> bool {
    matches!(
        t,
        Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
    )
}

fn merge(run: &mut Run, sub: Run) {
    for n in sub.nodes {
        if kind(&n) == "text" {
            let marks = n["marks"].as_array().cloned().unwrap_or_default();
            push_text(&mut run.nodes, n["text"].as_str().unwrap_or(""), &marks);
        } else {
            run.nodes.push(n);
        }
    }
    run.blocks.extend(sub.blocks);
}

/// Plain text up to and including the End of the current tag.
fn collect_plain(it: &mut Ev) -> String {
    let (mut s, mut depth) = (String::new(), 0usize);
    for ev in it.by_ref() {
        match ev {
            Event::Text(t) | Event::Code(t) => s.push_str(&t),
            Event::Start(_) => depth += 1,
            Event::End(TagEnd::Image) if depth == 0 => break,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    s
}
