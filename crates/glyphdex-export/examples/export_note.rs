//! Try the export backends: `export_note <note.md> <out-dir> --format svg-md|adf`.
//! Reads the note, writes only into the output directory. Not a product CLI.

use std::path::PathBuf;

use glyphdex_core::Note;
use glyphdex_export::{Backend, adf::Adf, svgmd::SvgMarkdown};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let format = args
        .iter()
        .position(|a| a == "--format")
        .and_then(|i| args.get(i + 1))
        .map_or("svg-md", String::as_str);
    let pos: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--format"))
        .map(|(_, a)| a)
        .collect();
    let [note_path, out_dir] = pos[..] else {
        eprintln!("usage: export_note <note.md> <out-dir> --format svg-md|adf");
        std::process::exit(2);
    };
    let note_path = PathBuf::from(note_path);
    let src = std::fs::read_to_string(&note_path).expect("read note");
    let stem = note_path.file_stem().expect("file name").to_string_lossy();
    let note = Note::parse(&src);
    let result = match format {
        "svg-md" => SvgMarkdown.export(&note, &stem),
        "adf" => Adf.export(&note, &stem),
        other => {
            eprintln!("unknown format {other}");
            std::process::exit(2);
        }
    };
    let export = result.unwrap_or_else(|e| {
        eprintln!("export failed: {e}");
        std::process::exit(1);
    });
    export
        .write_to(&PathBuf::from(out_dir))
        .expect("write output");
    for f in &export.files {
        println!("wrote {}/{} ({} bytes)", out_dir, f.name, f.bytes.len());
    }
    for w in &export.warnings {
        println!("warning line {} [{}]: {}", w.line, w.code, w.message);
    }
}
