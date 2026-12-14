//! Bakes the locale catalogs into the app.
//!
//! `locales/*.toml` are the source, as in the reference; this reads the subset of TOML they use
//! (`[meta]` and `[ui]` sections, `key = "text"` rows and `key = { one = "…", other = "…" }`
//! plurals) and writes a Rust catalog per file into `OUT_DIR`. `engine/i18n.rs` includes the
//! English one, so a key the reference has is a key Spool has without a hand copy that can drift.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;

/// One catalog row.
enum Entry {
    Plain(String),
    Plural {
        one: Option<String>,
        few: Option<String>,
        many: Option<String>,
        other: String,
    },
}

fn main() {
    let locales = Path::new("locales");
    println!("cargo:rerun-if-changed=locales/en.toml");
    let source = fs::read_to_string(locales.join("en.toml")).expect("locales/en.toml reads");
    let (name, rows) = parse(&source);
    let mut out = String::new();
    out.push_str("/// The English catalog's name, from `locales/en.toml`.\n");
    out.push_str(&format!(
        "pub static EN_NAME: &str = {};\n\n",
        literal(&name)
    ));
    out.push_str("/// The English catalog, from `locales/en.toml`.\n");
    out.push_str("static EN_UI: &[(&str, Text)] = &[\n");
    for (key, entry) in &rows {
        match entry {
            Entry::Plain(text) => {
                out.push_str(&format!(
                    "    ({}, Text::Plain({})),\n",
                    literal(key),
                    literal(text)
                ));
            }
            Entry::Plural {
                one,
                few,
                many,
                other,
            } => {
                let field = |value: &Option<String>| match value {
                    Some(text) => format!("Some({})", literal(text)),
                    None => "None".to_owned(),
                };
                out.push_str(&format!(
                    "    ({}, Text::Plural(&Forms {{ one: {}, few: {}, many: {}, other: {} }})),\n",
                    literal(key),
                    field(one),
                    field(few),
                    field(many),
                    literal(other)
                ));
            }
        }
    }
    out.push_str("];\n");
    let dir = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&dir).join("en_catalog.rs"), out).expect("the generated catalog writes");
}

/// A Rust string literal for `text`.
fn literal(text: &str) -> String {
    format!("{text:?}")
}

/// The `[meta]` name and the `[ui]` rows, sorted by key as the runtime's lookup expects.
fn parse(source: &str) -> (String, BTreeMap<String, Entry>) {
    let mut name = String::new();
    let mut section = String::new();
    let mut rows = BTreeMap::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = header.to_owned();
            continue;
        }
        let Some((key, rest)) = quoted(line) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim();
        match section.as_str() {
            "meta" => {
                if key == "name" {
                    name = string(value).expect("the name is a string");
                }
            }
            "ui" => {
                let entry = if value.starts_with('{') {
                    table(value)
                } else {
                    Entry::Plain(string(value).expect("a row is a string or a plural table"))
                };
                rows.insert(key, entry);
            }
            _ => {}
        }
    }
    (name, rows)
}

/// A leading quoted string and the rest of `text` after it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let text = text.strip_prefix('"')?;
    let (value, rest) = string_body(text)?;
    Some((value, rest))
}

/// The body of a quoted string (after its opening quote) and the rest after its closing quote.
fn string_body(text: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((out, &text[index + 1..])),
            '\\' => {
                let (_, escape) = chars.next()?;
                out.push(match escape {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    '\\' => '\\',
                    '"' => '"',
                    other => other,
                });
            }
            c => out.push(c),
        }
    }
    None
}

/// A quoted string at the start of `text`.
fn string(text: &str) -> Option<String> {
    let text = text.strip_prefix('"')?;
    string_body(text).map(|(value, _)| value)
}

/// An inline plural table: `{ one = "…", other = "…" }`.
fn table(text: &str) -> Entry {
    let inner = text
        .strip_prefix('{')
        .and_then(|t| t.strip_suffix('}'))
        .unwrap_or(text);
    let mut one = None;
    let mut few = None;
    let mut many = None;
    let mut other = String::new();
    let mut rest = inner;
    loop {
        rest = rest.trim_start_matches([',', ' ']);
        if rest.is_empty() {
            break;
        }
        let Some(equal) = rest.find('=') else { break };
        let field = rest[..equal].trim();
        let value = rest[equal + 1..].trim_start();
        let Some(text) = string(value) else { break };
        // The rest after this string: find where it ended.
        let consumed = value.len() - string_rest_len(value);
        rest = &value[consumed..];
        match field {
            "one" => one = Some(text),
            "few" => few = Some(text),
            "many" => many = Some(text),
            _ => other = text,
        }
    }
    Entry::Plural {
        one,
        few,
        many,
        other,
    }
}

/// How much of `text` is left after its leading quoted string.
fn string_rest_len(text: &str) -> usize {
    let Some(body) = text.strip_prefix('"') else {
        return 0;
    };
    match string_body(body) {
        Some((_, rest)) => rest.len(),
        None => 0,
    }
}
