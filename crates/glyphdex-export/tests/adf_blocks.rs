//! Per block type ADF tests. Every document is validated against the official
//! schema (`tests/fixtures/adf-full.json`).

mod common;

use glyphdex_core::Note;
use glyphdex_export::{Warning, adf::Adf};
use serde_json::{Value, json};

fn adf(md: &str) -> (Value, Vec<Warning>) {
    let built = Adf.build(&Note::parse(md), "n").unwrap();
    common::assert_valid(&built.document);
    (built.document, built.warnings)
}

fn content(md: &str) -> Vec<Value> {
    adf(md).0["content"].as_array().unwrap().clone()
}

fn codes(w: &[Warning]) -> Vec<&'static str> {
    w.iter().map(|w| w.code).collect()
}

#[test]
fn schema_rejects_garbage() {
    // Guards against a validator that accepts everything.
    assert!(
        common::validate(&json!({"version": 1, "type": "doc", "content": [{"type": "nope"}]}))
            .is_err()
    );
}

#[test]
fn empty_note_is_a_valid_document() {
    assert_eq!(content(""), vec![json!({"type": "paragraph"})]);
}

#[test]
fn headings_and_paragraph_marks() {
    let c = content(
        "## Title\n\nsome **bold**, *em*, ~~gone~~, `code` and [site](https://a.example \"t\").\n",
    );
    assert_eq!(c[0]["type"], "heading");
    assert_eq!(c[0]["attrs"]["level"], 2);
    let marks = |i: usize| c[1]["content"][i]["marks"][0]["type"].clone();
    assert_eq!(marks(1), "strong");
    assert_eq!(marks(3), "em");
    assert_eq!(marks(5), "strike");
    assert_eq!(marks(7), "code");
    let link = &c[1]["content"][9]["marks"][0];
    assert_eq!(link["type"], "link");
    assert_eq!(
        link["attrs"],
        json!({"href": "https://a.example", "title": "t"})
    );
}

#[test]
fn soft_breaks_become_spaces_and_hard_breaks_stay() {
    let c = content("one\ntwo  \nthree\n");
    assert_eq!(c[0]["content"][0]["text"], "one two");
    assert_eq!(c[0]["content"][1]["type"], "hardBreak");
}

#[test]
fn bullet_ordered_and_nested_lists() {
    let c = content("- a\n- b\n  - c\n\n3. x\n4. y\n");
    assert_eq!(c[0]["type"], "bulletList");
    assert_eq!(c[0]["content"][1]["content"][1]["type"], "bulletList");
    assert_eq!(c[1]["type"], "orderedList");
    assert_eq!(c[1]["attrs"]["order"], 3);
}

#[test]
fn tasks_group_into_one_list_with_state_and_stable_ids() {
    let md = "- [ ] open ⏫ 📅 2026-11-20\n\n- [x] done\n- [-] dropped\n- [/] doing\n";
    let c = content(md);
    assert_eq!(c.len(), 1, "blank line must not split the list");
    let list = &c[0];
    assert_eq!(list["type"], "taskList");
    let states: Vec<_> = list["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["attrs"]["state"].clone())
        .collect();
    assert_eq!(states, ["TODO", "DONE", "DONE", "TODO"]);
    assert_eq!(
        list["content"][0]["content"][0]["text"],
        "open (due 2026-11-20, priority high)"
    );
    assert_eq!(
        list["content"][2]["content"][0]["marks"][0]["type"],
        "strike"
    );
    let mut ids: Vec<_> = list["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["attrs"]["localId"].as_str().unwrap().to_string())
        .collect();
    ids.push(list["attrs"]["localId"].as_str().unwrap().to_string());
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n, "localIds must be unique");
    assert_eq!(content(md), c, "export is deterministic");
}

#[test]
fn task_states_without_adf_equivalent_warn() {
    let (_, w) = adf("- [-] a\n- [/] b\n");
    assert_eq!(codes(&w), ["task-state", "task-state"]);
}

#[test]
fn table_has_header_row_and_cells() {
    let c = content("| a | b |\n|---|---|\n| 1 | **2** |\n|  | x |\n");
    assert_eq!(c[0]["type"], "table");
    let rows = c[0]["content"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["content"][0]["type"], "tableHeader");
    assert_eq!(
        rows[1]["content"][1]["content"][0]["content"][0]["marks"][0]["type"],
        "strong"
    );
    assert_eq!(
        rows[2]["content"][0]["content"][0],
        json!({"type": "paragraph"})
    );
}

#[test]
fn code_block_keeps_language_and_text() {
    let c = content("```rust\nfn main() {}\n```\n\n```\nplain\n```\n");
    assert_eq!(c[0]["attrs"]["language"], "rust");
    assert_eq!(c[0]["content"][0]["text"], "fn main() {}");
    assert!(c[1].get("attrs").is_none());
}

#[test]
fn blockquote_and_rule() {
    let c = content("> quoted\n> # heading inside\n\n---\n");
    assert_eq!(c[0]["type"], "blockquote");
    assert_eq!(
        c[0]["content"][1]["content"][0]["marks"][0]["type"], "strong",
        "heading is flattened"
    );
    assert_eq!(c[1]["type"], "rule");
}

#[test]
fn callouts_become_panels() {
    for (kind, panel) in [
        ("note", "note"),
        ("INFO", "info"),
        ("tip", "tip"),
        ("warning", "warning"),
        ("danger", "error"),
        ("success", "success"),
    ] {
        let c = content(&format!("> [!{kind}] Heads up\n> body line\n> - item\n"));
        assert_eq!(c[0]["type"], "panel", "{kind}");
        assert_eq!(c[0]["attrs"]["panelType"], panel);
        assert_eq!(
            c[0]["content"][0]["content"][0],
            json!({"type": "text", "text": "Heads up", "marks": [{"type": "strong"}]})
        );
        assert_eq!(c[0]["content"][1]["content"][0]["text"], "body line");
        assert_eq!(c[0]["content"][2]["type"], "bulletList");
    }
}

#[test]
fn callout_without_title_or_with_fold_marker_and_unknown_type() {
    let c = content("> [!note]-\n> only body\n");
    assert_eq!(c[0]["content"][0]["content"][0]["text"], "only body");
    let (d, w) = adf("> [!weird] T\n");
    assert_eq!(d["content"][0]["attrs"]["panelType"], "note");
    assert_eq!(codes(&w), ["callout"]);
}

#[test]
fn wikilinks_are_plain_text_with_a_warning() {
    let (d, w) = adf("see [[Some Note]] and [[Other#Head|alias]]\n");
    assert_eq!(
        d["content"][0]["content"][0]["text"],
        "see Some Note and alias"
    );
    assert_eq!(codes(&w), ["wikilink", "wikilink"]);
    assert!(w[0].message.contains("[[Some Note]]"));
    assert_eq!(w[0].line, 1);
}

#[test]
fn embeds_mentions_html_and_relative_links_warn() {
    let (d, w) = adf(
        "![[Drawing.excalidraw]]\n\nping @alice, a@b.com and @angular/core\n\n[doc](notes/x.md) <b>x</b>\n",
    );
    assert_eq!(
        codes(&w),
        ["embed", "mention", "relative-link", "html", "html"]
    );
    assert_eq!(w[1].line, 3);
    assert_eq!(d["content"][0]["content"][0]["text"], "Drawing.excalidraw");
}

#[test]
fn images_external_become_media_local_become_text() {
    let (d, w) = adf("![alt](https://a.example/p.png)\n\n![x](img/p.png)\n");
    assert_eq!(d["content"][0]["type"], "mediaSingle");
    assert_eq!(d["content"][0]["content"][0]["attrs"]["type"], "external");
    assert_eq!(codes(&w), ["local-image"]);
    assert_eq!(d["content"][1]["content"][0]["text"], "[image: img/p.png]");
}

#[test]
fn frontmatter_is_not_exported_and_mermaid_falls_back_to_code() {
    let (d, w) = adf("---\ntitle: t\n---\n```mermaid\ngraph TD\n```\n");
    assert_eq!(d["content"].as_array().unwrap().len(), 1);
    assert_eq!(d["content"][0]["attrs"]["language"], "mermaid");
    assert_eq!(codes(&w), ["diagram-unrendered"]);
}

#[test]
fn nested_structures_the_schema_forbids_are_fitted() {
    // table in a list item, quote in a list item, list in a quote
    let md = "- item\n\n  > quoted\n\n  | a |\n  |---|\n  | b |\n\n> - x\n";
    let (d, w) = adf(md);
    assert_eq!(codes(&w), ["structure"]);
    assert_eq!(d["content"][1]["type"], "blockquote");
}

#[test]
fn code_inside_bold_keeps_only_the_code_mark() {
    // Found by the real-vault run: ADF rejects strong + code on one text node.
    let c = content("**OLAF `search`** and [`link`](https://a.example)\n");
    assert_eq!(c[0]["content"][1]["marks"], json!([{"type": "code"}]));
    let linked = &c[0]["content"][3]["marks"];
    assert_eq!(linked[0]["type"], "link");
    assert_eq!(linked[1]["type"], "code");
}
