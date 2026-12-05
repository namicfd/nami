//! The forms in Cargo files that no label lifts (ADR-20261202-1021, points 2 and 6).
//!
//! In each Cargo file the walk lists, a `Cargo.toml`, `.cargo/config.toml` or legacy
//! `.cargo/config`, the check reports a `cfg(...)` in a table name, key or value that names
//! `miri`, and a `miri` in a `rustflags` entry (`--cfg miri`, `--cfg=miri`). In a manifest it
//! resolves every `path` (of a target, a dependency of any kind in any table, inline or in the
//! long form, a `[patch]` or `[replace]` entry, the dylint libraries), `[package] build`,
//! `[package] workspace` and each `[workspace] members` entry against the manifest's directory,
//! and reports one that is absolute, leaves the tree or lies under an excluded directory; and a
//! target `path` or `[package] build` that is not a `.rs` file.
//!
//! TOML is read here without a parser, which would be a new dependency (ADR-0001): a logical
//! line is a table header or a key with its value, which runs on while a bracket or brace is
//! open, and strings are read with their escapes. A multi-line string (`"""`) is not read as
//! one. Other routes through Cargo, such as a member glob, source replacement or a `paths`
//! override, are a known limit that the code owner's review of every manifest covers
//! (ADR-20261202-1021, point 8).

use std::iter::Peekable;
use std::mem;
use std::str::Chars;

use super::walk::{is_excluded, is_manifest, is_rust, resolved};
use super::{Finding, Lift};

/// Upper bound on the characters of one Cargo file (`TIGER_STYLE.md`, Put a limit on
/// everything).
const CHARACTERS_MAX: usize = 10_000_000;

/// The tables of Cargo's targets, whose `path` must name a `.rs` file.
const TARGET_TABLES: [&str; 5] = ["lib", "bin", "test", "bench", "example"];

/// The keys whose value is a set of compiler flags.
const FLAG_KEYS: [&str; 3] = ["rustflags", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"];

/// One logical line of a Cargo file.
#[derive(Debug, PartialEq, Eq)]
struct Line {
    /// The line it starts on, from 1.
    number: u32,
    /// Its text, comments left out, with the lines of an open bracket or brace joined.
    text: String,
}

/// A token of a TOML value.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A string, with its escapes read.
    Text(String),
    /// A bare word: a key, a number or a boolean.
    Word(String),
    /// Any other character: `=`, `,`, a bracket or a brace.
    Mark(char),
}

/// The findings in the Cargo file at `path`, relative to the root, whose text is `text`.
pub(crate) fn cargo_findings(path: &str, text: &str) -> Vec<Finding> {
    if text.len() > CHARACTERS_MAX {
        let message = format!(
            "a Cargo file longer than {CHARACTERS_MAX} characters, which the check does not read; \
             no label lifts this (ADR-20261202-1021, point 6)"
        );
        return vec![Finding::new(path, 1, message, Lift::Never)];
    }
    let mut found = Vec::new();
    let mut table = String::new();
    for line in logical_lines(text) {
        let finding = |message: String| Finding::new(path, line.number, message, Lift::Never);
        if predicate_names_miri(&line.text) {
            found.push(finding(
                "a Cargo `cfg(...)` names Miri; no predicate outside the one allowed Miri skip \
                 may, and no label lifts this (ADR-20261202-1021, point 2)"
                    .to_owned(),
            ));
        }
        let trimmed = line.text.trim();
        if trimmed.starts_with('[') {
            table = unquoted_name(trimmed.trim_matches(['[', ']']));
            continue;
        }
        let Some((key, value)) = split_key(trimmed) else {
            continue;
        };
        let tokens = value_tokens(value);
        let last = key.rsplit('.').next().unwrap_or(&key);
        if FLAG_KEYS.contains(&last) && has_word(value, "miri") {
            found.push(finding(
                "a `rustflags` entry names Miri; no label lifts this (ADR-20261202-1021, point 2)"
                    .to_owned(),
            ));
        }
        if is_manifest(path) {
            let full = if table.is_empty() { key.clone() } else { format!("{table}.{key}") };
            found.extend(path_findings(path, &table, &full, &tokens).into_iter().map(finding));
        }
    }
    assert!(found.iter().all(|finding| finding.lift == Lift::Never), "no label lifts these");
    found
}

/// The problems with the paths that the manifest at `path` writes in the key `full`, of the
/// table `table`, whose value is `tokens`.
fn path_findings(path: &str, table: &str, full: &str, tokens: &[Token]) -> Vec<String> {
    let mut paths: Vec<(String, bool)> = Vec::new();
    let names_path = full.rsplit('.').next() == Some("path");
    let is_target = TARGET_TABLES.contains(&table) && names_path;
    for (key, value) in pairs(tokens) {
        if key == "path" {
            paths.push((value, false));
        }
    }
    let direct = tokens.iter().find_map(|token| match token {
        Token::Text(text) => Some(text.clone()),
        Token::Word(_) | Token::Mark(_) => None,
    });
    match (full, direct) {
        ("package.build", Some(value)) => paths.push((value, true)),
        ("package.workspace", Some(value)) => paths.push((value, false)),
        (_, Some(value)) if names_path => paths.push((value, is_target)),
        _ => {}
    }
    if full == "workspace.members" {
        paths.extend(strings(tokens).into_iter().map(|member| (member, false)));
    }
    let mut found = Vec::new();
    for (value, must_be_rust) in paths {
        let target = resolved(path, &value);
        if target.as_deref().is_none_or(is_excluded) {
            found.push(format!(
                "the Cargo path `{value}` is absolute, leaves the tree this check walks or lies \
                 under a directory it skips (`target/`, `lints/target/`, `.git/`, `.bazel/`); \
                 no label lifts this (ADR-20261202-1021, point 6)"
            ));
        }
        if must_be_rust && !is_rust(&value) {
            found.push(format!(
                "the Cargo target or build script `{value}` is not a `.rs` file, so Cargo would \
                 compile code this check does not read; no label lifts this (ADR-20261202-1021, \
                 point 6)"
            ));
        }
    }
    found
}

/// The logical lines of `text`: comments left out, and the lines of an open bracket or brace
/// joined into the line that opened it.
fn logical_lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut start: u32 = 1;
    let mut number: u32 = 1;
    let mut depth: u32 = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut in_comment = false;
    for character in text.chars() {
        if character == '\n' {
            in_comment = false;
            number += 1;
            if depth == 0 && quote.is_none() {
                lines.push(Line { number: start, text: mem::take(&mut current) });
                start = number;
            } else {
                current.push(' ');
            }
            continue;
        }
        if in_comment {
            continue;
        }
        match (quote, character) {
            (Some('"'), '\\') if !escaped => escaped = true,
            (Some(open), _) if character == open && !escaped => quote = None,
            (Some(_), _) => escaped = false,
            (None, '"' | '\'') => quote = Some(character),
            (None, '#') => in_comment = true,
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth = depth.saturating_sub(1),
            (None, _) => {}
        }
        if !in_comment {
            current.push(character);
        }
    }
    lines.push(Line { number: start, text: current });
    lines.retain(|line| !line.text.trim().is_empty());
    assert!(lines.iter().all(|line| line.number <= number), "every line lies in the file");
    lines
}

/// The key and the value of the logical line `line`, split at its first `=` outside quotes.
fn split_key(line: &str) -> Option<(String, &str)> {
    let mut quote: Option<char> = None;
    for (offset, character) in line.char_indices() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (None, '"' | '\'') => quote = Some(character),
            (None, '=') => {
                let key = unquoted_name(line.get(..offset)?);
                return Some((key, line.get(offset + 1..)?));
            }
            _ => {}
        }
    }
    None
}

/// A dotted TOML name, `a . "b" . c`, with its spaces and quotes left out: `a.b.c`.
fn unquoted_name(name: &str) -> String {
    name.split('.').map(|part| part.trim().trim_matches(['"', '\''])).collect::<Vec<_>>().join(".")
}

/// The tokens of the TOML value `value`.
fn value_tokens(value: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut characters = value.chars().peekable();
    for _ in 0..=value.len() {
        let Some(character) = characters.next() else {
            return tokens;
        };
        match character {
            '"' | '\'' => tokens.push(Token::Text(quoted(character, &mut characters))),
            _ if character.is_whitespace() => {}
            _ if is_word_character(character) => {
                tokens.push(Token::Word(word(character, &mut characters)));
            }
            _ => tokens.push(Token::Mark(character)),
        }
    }
    panic!("the tokens of a value are fewer than its characters");
}

/// True for a character of a bare word: a key, a number or a boolean.
fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || "_-+.".contains(character)
}

/// The rest of the string that `open` began, read from `characters` through its closing quote,
/// with the escapes of a basic string read. An unclosed string runs to the end.
fn quoted(open: char, characters: &mut Peekable<Chars<'_>>) -> String {
    let mut text = String::new();
    let mut escaped = false;
    for next in characters.by_ref() {
        if escaped {
            text.push(match next {
                'n' => '\n',
                't' => '\t',
                other => other,
            });
            escaped = false;
        } else if next == '\\' && open == '"' {
            escaped = true;
        } else if next == open {
            return text;
        } else {
            text.push(next);
        }
    }
    text
}

/// The bare word that `first` begins, read from `characters`.
fn word(first: char, characters: &mut Peekable<Chars<'_>>) -> String {
    let mut word = String::from(first);
    for _ in 0..CHARACTERS_MAX {
        let Some(next) = characters.next_if(|&next| is_word_character(next)) else {
            return word;
        };
        word.push(next);
    }
    panic!("a word is longer than {CHARACTERS_MAX} characters");
}

/// Every `key = "string"` pair in `tokens`, at any depth of inline tables.
fn pairs(tokens: &[Token]) -> Vec<(String, String)> {
    tokens
        .array_windows::<3>()
        .filter_map(|window| match window {
            [Token::Word(key) | Token::Text(key), Token::Mark('='), Token::Text(value)] => {
                Some((key.clone(), value.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Every string in `tokens` that is not the value of a `key =` pair: the entries of an array.
fn strings(tokens: &[Token]) -> Vec<String> {
    let mut found = Vec::new();
    let mut previous: Option<&Token> = None;
    for token in tokens {
        if let Token::Text(text) = token
            && previous != Some(&Token::Mark('='))
        {
            found.push(text.clone());
        }
        previous = Some(token);
    }
    found
}

/// True if `text` holds `cfg(` with a parenthesised part that names the word `miri`.
fn predicate_names_miri(text: &str) -> bool {
    text.match_indices("cfg(").any(|(offset, opening)| {
        let rest = text.get(offset + opening.len()..).unwrap_or_default();
        let mut depth: u32 = 1;
        let inside: String = rest
            .chars()
            .take_while(|&character| {
                match character {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                depth > 0
            })
            .collect();
        has_word(&inside, "miri")
    })
}

/// True if `text` holds `word` with no letter, digit or `_` on either side of it.
fn has_word(text: &str, word: &str) -> bool {
    let is_name = |character: char| character.is_alphanumeric() || character == '_';
    text.match_indices(word).any(|(offset, _)| {
        let before = text.get(..offset).and_then(|head| head.chars().next_back());
        let after = text.get(offset + word.len()..).and_then(|tail| tail.chars().next());
        !before.is_some_and(is_name) && !after.is_some_and(is_name)
    })
}

#[cfg(test)]
mod tests {
    use super::cargo_findings;

    /// The lines of the findings in `text`, read as the Cargo file at `path`.
    fn lines_at(path: &str, text: &str) -> Vec<u32> {
        cargo_findings(path, text).iter().map(|finding| finding.line).collect()
    }

    // Goal: a Cargo `cfg` or `rustflags` that names Miri, and a manifest path that is absolute,
    // leaves the tree, lies under an excluded directory, or names a target that is not a `.rs`
    // file, are found in every form the plan lists, and an ordinary manifest passes.
    #[test]
    fn cargo_forms_are_found() {
        let gated = "[target.'cfg(miri)'.dependencies]\nx = \"1\"\n";
        assert_eq!(lines_at("Cargo.toml", gated), [1], "a target table");
        let flags = "[build]\nrustflags = [\n  \"--cfg\",\n  \"miri\",\n]\n";
        assert_eq!(lines_at(".cargo/config.toml", flags), [2], "split flags");
        assert_eq!(lines_at(".cargo/config", "rustflags = [\"--cfg=miri\"]\n"), [1], "joined");
        let paths = "[package]\nbuild = \"build.txt\"\n[[test]]\npath = \"tests/probe.txt\"\n\
                     [[bin]]\npath = \"target/x.rs\"\n[dev-dependencies]\n\
                     helper = { path = \"target/helper\" }\n[dev-dependencies.other]\n\
                     path = \"../../../outside\"\n[workspace]\nmembers = [\"a\", \"target/b\"]\n\
                     [patch.crates-io]\nx = { path = \"/abs\" }\n";
        assert_eq!(lines_at("Cargo.toml", paths), [2, 4, 6, 8, 10, 12, 14]);
        let fine = "[package]\nname = \"a\" # cfg(miri) in a comment\nbuild = \"build.rs\"\n\
                    [dependencies]\nb = { path = \"../b\" }\n\
                    [workspace.metadata.dylint]\nlibraries = [{ path = \"lints\" }]\n";
        assert_eq!(lines_at("crates/a/Cargo.toml", fine), [0_u32; 0], "an ordinary manifest");
    }
}
