//! A small syntax highlighter for fenced code in the live editor.
//!
//! gpui-component's highlighter needs a tree-sitter grammar per language and
//! its async parse loop, which does not fit a per-line painted block, so this
//! is a hand-written tokenizer: comments, strings, numbers, keywords, types,
//! and for markup and data formats their keys and tags. It is deliberately
//! approximate (no scopes, no regex literals); a wrong colour never changes
//! the text.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    /// A key of JSON, YAML or CSS.
    Property,
    /// An HTML tag name.
    Tag,
    Attribute,
}

struct Lang {
    keywords: &'static [&'static str],
    /// Words that are types or constants.
    types: &'static [&'static str],
    line_comment: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    /// Capitalised identifiers are types.
    capitalised_types: bool,
    case_insensitive: bool,
}

const RUST: Lang = Lang {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
        "pub", "ref", "return", "self", "static", "struct", "super", "trait", "type", "unsafe",
        "use", "where", "while",
    ],
    types: &[
        "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8",
        "u16", "u32", "u64", "u128", "usize", "String", "Vec", "Option", "Result", "Self", "true",
        "false", "None", "Some", "Ok", "Err",
    ],
    line_comment: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: &['"'],
    capitalised_types: true,
    case_insensitive: false,
};

const JS: Lang = Lang {
    keywords: &[
        "abstract",
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "interface",
        "let",
        "new",
        "of",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "static",
        "switch",
        "this",
        "throw",
        "try",
        "type",
        "typeof",
        "var",
        "void",
        "while",
        "yield",
    ],
    types: &[
        "any",
        "boolean",
        "false",
        "never",
        "null",
        "number",
        "string",
        "true",
        "undefined",
        "unknown",
        "void",
        "Array",
        "Promise",
        "Record",
    ],
    line_comment: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: &['"', '\'', '`'],
    capitalised_types: true,
    case_insensitive: false,
};

const PYTHON: Lang = Lang {
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
        "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is",
        "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with",
        "yield",
    ],
    types: &[
        "True", "False", "None", "self", "int", "str", "float", "bool", "list", "dict",
    ],
    line_comment: &["#"],
    block_comment: None,
    quotes: &['"', '\''],
    capitalised_types: true,
    case_insensitive: false,
};

const BASH: Lang = Lang {
    keywords: &[
        "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if",
        "in", "local", "return", "select", "then", "until", "while", "source", "alias", "unset",
    ],
    types: &[
        "true", "false", "echo", "cd", "ls", "cat", "grep", "git", "npm", "cargo", "sudo",
    ],
    line_comment: &["#"],
    block_comment: None,
    quotes: &['"', '\''],
    capitalised_types: false,
    case_insensitive: false,
};

const SQL: Lang = Lang {
    keywords: &[
        "add", "alter", "and", "as", "asc", "between", "by", "case", "create", "delete", "desc",
        "distinct", "drop", "else", "end", "exists", "from", "group", "having", "in", "index",
        "inner", "insert", "into", "is", "join", "left", "like", "limit", "not", "null", "on",
        "or", "order", "outer", "primary", "right", "select", "set", "table", "then", "union",
        "update", "values", "view", "when", "where", "with",
    ],
    types: &[
        "int",
        "integer",
        "text",
        "varchar",
        "boolean",
        "date",
        "timestamp",
        "real",
        "true",
        "false",
        "count",
        "sum",
        "avg",
        "min",
        "max",
    ],
    line_comment: &["--"],
    block_comment: Some(("/*", "*/")),
    quotes: &['\'', '"'],
    capitalised_types: false,
    case_insensitive: true,
};

const PLAIN_DATA: Lang = Lang {
    keywords: &[],
    types: &["true", "false", "null", "yes", "no"],
    line_comment: &[],
    block_comment: None,
    quotes: &['"'],
    capitalised_types: false,
    case_insensitive: false,
};

const YAML: Lang = Lang {
    keywords: &[],
    types: &["true", "false", "null", "yes", "no", "on", "off"],
    line_comment: &["#"],
    block_comment: None,
    quotes: &['"', '\''],
    capitalised_types: false,
    case_insensitive: false,
};

const CSS: Lang = Lang {
    keywords: &["important", "from", "to"],
    types: &[],
    line_comment: &[],
    block_comment: Some(("/*", "*/")),
    quotes: &['"', '\''],
    capitalised_types: false,
    case_insensitive: true,
};

fn lang_for(name: &str) -> Option<(&'static Lang, Kind)> {
    Some(match name {
        "rust" | "rs" => (&RUST, Kind::Code),
        "ts" | "tsx" | "typescript" | "js" | "jsx" | "javascript" | "mjs" | "cjs" => {
            (&JS, Kind::Code)
        }
        "python" | "py" => (&PYTHON, Kind::Code),
        "bash" | "sh" | "shell" | "zsh" | "console" => (&BASH, Kind::Code),
        "sql" | "postgresql" | "mysql" | "sqlite" => (&SQL, Kind::Code),
        "json" | "jsonc" | "json5" => (&PLAIN_DATA, Kind::Json),
        "yaml" | "yml" | "toml" => (&YAML, Kind::Yaml),
        "css" | "scss" | "less" => (&CSS, Kind::Css),
        "html" | "xml" | "svg" | "vue" => (&PLAIN_DATA, Kind::Html),
        "md" | "markdown" => (&PLAIN_DATA, Kind::Markdown),
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Code,
    Json,
    Yaml,
    Css,
    Html,
    Markdown,
}

/// Whether `lang` (a fence info word) has highlighting.
pub fn supported(lang: &str) -> bool {
    lang_for(&lang.to_lowercase()).is_some()
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '-'
}

/// The tokens of `code`, in order, non-overlapping, as byte ranges.
pub fn tokens(lang: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    let Some((l, kind)) = lang_for(&lang.to_lowercase()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match kind {
        Kind::Html => html(code, &mut out),
        Kind::Markdown => markdown(code, &mut out),
        _ => scan(code, l, kind, &mut out),
    }
    out
}

fn scan(code: &str, l: &Lang, kind: Kind, out: &mut Vec<(Range<usize>, Token)>) {
    let b = code.as_bytes();
    let mut i = 0;
    // Start of the current line (for YAML / CSS keys).
    while i < code.len() {
        let rest = &code[i..];
        let c = rest.chars().next().unwrap_or(' ');
        if l.line_comment.iter().any(|p| rest.starts_with(*p)) && !(i > 0 && b[i - 1] == b'$') {
            let end = rest.find('\n').map_or(code.len(), |e| i + e);
            out.push((i..end, Token::Comment));
            i = end;
        } else if let Some((open, close)) = l.block_comment.filter(|(o, _)| rest.starts_with(*o)) {
            let end = rest[open.len()..]
                .find(close)
                .map_or(code.len(), |e| i + open.len() + e + close.len());
            out.push((i..end, Token::Comment));
            i = end;
        } else if l.quotes.contains(&c) {
            let mut j = i + c.len_utf8();
            let multi = c == '`';
            while j < code.len() {
                let d = code[j..].chars().next().unwrap_or(' ');
                if d == '\\' {
                    j += 1 + code[j + 1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                j += d.len_utf8();
                if d == c || (d == '\n' && !multi) {
                    break;
                }
            }
            let j = j.min(code.len());
            // A JSON / YAML key: a string followed by a colon.
            let key = matches!(kind, Kind::Json | Kind::Yaml)
                && code[j..].trim_start_matches([' ', '\t']).starts_with(':');
            out.push((i..j, if key { Token::Property } else { Token::String }));
            i = j;
        } else if c.is_ascii_digit()
            || (c == '-' && b.get(i + 1).is_some_and(u8::is_ascii_digit) && prev_is_sep(code, i))
        {
            let mut j = i + 1;
            while j < code.len() {
                let d = b[j];
                if d.is_ascii_alphanumeric() || d == b'.' || d == b'_' {
                    j += 1;
                } else {
                    break;
                }
            }
            if prev_is_sep(code, i) {
                out.push((i..j, Token::Number));
            }
            i = j;
        } else if is_ident_start(c) {
            let mut j = i;
            while j < code.len() {
                let d = code[j..].chars().next().unwrap_or(' ');
                if is_ident(d) {
                    j += d.len_utf8();
                } else {
                    break;
                }
            }
            let word = &code[i..j];
            let w = if l.case_insensitive {
                word.to_lowercase()
            } else {
                word.to_string()
            };
            let after = code[j..].trim_start_matches([' ', '\t']);
            if matches!(kind, Kind::Yaml | Kind::Css)
                && after.starts_with(':')
                && !after.starts_with("::")
            {
                // `key:` in YAML; `prop:` in CSS (a selector with `:hover` has
                // no space after the colon on the same line, which is close
                // enough: only inside a block counts).
                if kind == Kind::Yaml || css_in_block(code, i) {
                    out.push((i..j, Token::Property));
                }
            } else if l.keywords.contains(&w.as_str()) {
                out.push((i..j, Token::Keyword));
            } else if l.types.contains(&word)
                || l.types.contains(&w.as_str())
                || (l.capitalised_types && word.chars().next().is_some_and(char::is_uppercase))
            {
                out.push((i..j, Token::Type));
            }
            i = j;
        } else {
            i += c.len_utf8();
        }
    }
}

/// The previous character does not continue an identifier or number.
fn prev_is_sep(code: &str, i: usize) -> bool {
    code[..i]
        .chars()
        .next_back()
        .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
}

fn css_in_block(code: &str, i: usize) -> bool {
    let before = &code[..i];
    before.rfind('{') > before.rfind('}')
}

fn html(code: &str, out: &mut Vec<(Range<usize>, Token)>) {
    let mut i = 0;
    while let Some(p) = code[i..].find('<') {
        let s = i + p;
        if code[s..].starts_with("<!--") {
            let e = code[s..].find("-->").map_or(code.len(), |e| s + e + 3);
            out.push((s..e, Token::Comment));
            i = e;
            continue;
        }
        let Some(close) = code[s..].find('>') else {
            break;
        };
        let e = s + close + 1;
        let inner_start = s + 1 + usize::from(code[s + 1..].starts_with(['/', '!', '?']));
        let name_end = code[inner_start..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .map_or(e - 1, |n| inner_start + n);
        out.push((inner_start..name_end, Token::Tag));
        // Attributes and their values.
        let mut j = name_end;
        while j < e - 1 {
            let rest = &code[j..e - 1];
            let c = rest.chars().next().unwrap_or(' ');
            if c == '"' || c == '\'' {
                let end = rest[1..].find(c).map_or(e - 1, |x| j + 1 + x + 1);
                out.push((j..end, Token::String));
                j = end;
            } else if is_ident_start(c) {
                let n = rest
                    .find(|x: char| !is_ident(x) && x != ':' && x != '@' && x != '.')
                    .unwrap_or(rest.len());
                out.push((j..j + n, Token::Attribute));
                j += n;
                // An unquoted value is plain text.
                if code[j..e - 1].starts_with('=') && !code[j + 1..e - 1].starts_with(['"', '\'']) {
                    j += 1;
                    j += code[j..e - 1]
                        .find(char::is_whitespace)
                        .unwrap_or(e - 1 - j);
                }
            } else {
                j += c.len_utf8();
            }
        }
        i = e;
    }
}

fn markdown(code: &str, out: &mut Vec<(Range<usize>, Token)>) {
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let t = line.trim_end_matches(['\n', '\r']);
        if t.starts_with('#') {
            out.push((at..at + t.len(), Token::Keyword));
        } else {
            let mut i = 0;
            while let Some(p) = t[i..].find('`') {
                let s = i + p;
                let Some(q) = t[s + 1..].find('`') else {
                    break;
                };
                out.push((at + s..at + s + q + 2, Token::String));
                i = s + q + 2;
            }
        }
        at += line.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(lang: &str, code: &str) -> Vec<(std::string::String, Token)> {
        tokens(lang, code)
            .into_iter()
            .map(|(r, t)| (code[r].to_string(), t))
            .collect()
    }

    use Token::*;

    #[test]
    fn rust_snippet() {
        assert_eq!(
            show("rust", "fn main() { let x: u32 = 42; // hi\n}"),
            vec![
                ("fn".into(), Keyword),
                ("let".into(), Keyword),
                ("u32".into(), Type),
                ("42".into(), Number),
                ("// hi".into(), Comment),
            ]
        );
    }

    #[test]
    fn typescript_strings_and_template_literals() {
        assert_eq!(
            show("ts", "const a: string = \"x\\\"y\"; let t = `a\nb`;"),
            vec![
                ("const".into(), Keyword),
                ("string".into(), Type),
                ("\"x\\\"y\"".into(), String),
                ("let".into(), Keyword),
                ("`a\nb`".into(), String),
            ]
        );
    }

    #[test]
    fn json_keys_differ_from_values() {
        assert_eq!(
            show("json", "{\"a\": \"b\", \"n\": -1.5, \"ok\": true}"),
            vec![
                ("\"a\"".into(), Property),
                ("\"b\"".into(), String),
                ("\"n\"".into(), Property),
                ("-1.5".into(), Number),
                ("\"ok\"".into(), Property),
                ("true".into(), Type),
            ]
        );
    }

    #[test]
    fn yaml_keys_comments_and_values() {
        assert_eq!(
            show("yaml", "name: x # c\nlist:\n  - 'a'\nok: true"),
            vec![
                ("name".into(), Property),
                ("# c".into(), Comment),
                ("list".into(), Property),
                ("'a'".into(), String),
                ("ok".into(), Property),
                ("true".into(), Type),
            ]
        );
    }

    #[test]
    fn python_bash_sql() {
        assert_eq!(
            show("python", "def f(x):\n    return None  # n"),
            vec![
                ("def".into(), Keyword),
                ("return".into(), Keyword),
                ("None".into(), Type),
                ("# n".into(), Comment),
            ]
        );
        assert_eq!(
            show("bash", "if [ -f a ]; then echo \"hi\"; fi # x"),
            vec![
                ("if".into(), Keyword),
                ("then".into(), Keyword),
                ("echo".into(), Type),
                ("\"hi\"".into(), String),
                ("fi".into(), Keyword),
                ("# x".into(), Comment),
            ]
        );
        assert_eq!(
            show("sql", "SELECT a FROM t WHERE x = 1 -- c"),
            vec![
                ("SELECT".into(), Keyword),
                ("FROM".into(), Keyword),
                ("WHERE".into(), Keyword),
                ("1".into(), Number),
                ("-- c".into(), Comment),
            ]
        );
    }

    #[test]
    fn css_and_html_and_markdown() {
        assert_eq!(
            show("css", "a:hover { color: #fff; margin: 0 }"),
            vec![
                ("color".into(), Property),
                ("margin".into(), Property),
                ("0".into(), Number),
            ]
        );
        assert_eq!(
            show("html", "<div class=\"a\" id=b><!-- c --></div>"),
            vec![
                ("div".into(), Tag),
                ("class".into(), Attribute),
                ("\"a\"".into(), String),
                ("id".into(), Attribute),
                ("<!-- c -->".into(), Comment),
                ("div".into(), Tag),
            ]
        );
        assert_eq!(
            show("md", "# Title\ntext `code` more"),
            vec![("# Title".into(), Keyword), ("`code`".into(), String)]
        );
    }

    #[test]
    fn unknown_languages_and_odd_input_are_safe() {
        assert!(tokens("brainfuck", "+++").is_empty());
        assert!(!supported("cobol") && supported("RS"));
        // Unterminated strings and comments run to the end, on char boundaries.
        for lang in [
            "rust", "ts", "json", "yaml", "css", "html", "md", "sql", "bash", "python",
        ] {
            for code in [
                "\"abc",
                "/* open",
                "é\"ü",
                "<a href=\"x",
                "`",
                "{",
                "é #é",
                "1e10é",
            ] {
                for (r, _) in tokens(lang, code) {
                    assert!(code.is_char_boundary(r.start) && code.is_char_boundary(r.end));
                    assert!(r.end <= code.len());
                }
            }
        }
    }

    #[test]
    fn tokens_are_ordered_and_disjoint() {
        let code = "fn a() { \"s\" /* c */ 12 } // z\nlet B = 1;";
        let t = tokens("rust", code);
        for w in t.windows(2) {
            assert!(w[0].0.end <= w[1].0.start, "{w:?}");
        }
    }
}
