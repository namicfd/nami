//! Rules about manifests and cargo configuration files: runtime dependencies and their
//! overrides (ADR-0001).
//!
//! xtask has no TOML parser (ADR-0001), so manifests are read line by line. That is enough for
//! the way manifests are written here. Where a line is ambiguous the rule reports it, so that an
//! unusual spelling cannot hide a dependency. A small lexer reads values only as far as it takes
//! to know whether a line starts inside a value of an earlier line, such as a multi-line string:
//! cargo reads such a line as part of that value, so a `[` at its start is not a header.

use std::iter::Peekable;
use std::path::Path;
use std::str::Chars;
use std::vec::IntoIter;
use std::{fs, io};

use super::Violation;

/// The rule that the dependency tables are checked against.
const RULE: &str = "runtime-dependency";

/// The rule that reports `[patch]` and `[replace]` in the workspace manifest.
const OVERRIDE_RULE: &str = "dependency-override";

/// Top-level keys of the workspace manifest that make a dependency resolve to other source
/// code than its name and version say.
const OVERRIDE_KEYS: [&str; 2] = ["patch", "replace"];

/// Tables whose entries are linked into the crate or its build script. Dev-dependencies are
/// governed by the cargo-deny allow-list, by [`TOOLING_CRATES`] and by the apps
/// ([`app_crates`], ADR-20261201-2115).
const RUNTIME_TABLES: [&str; 2] = ["dependencies", "build-dependencies"];

/// Tables whose entries only the crate's tests, examples and benchmarks link.
const DEV_TABLES: [&str; 1] = ["dev-dependencies"];

/// Crates that an ADR allows for tooling only, never for a nami crate, not even as a
/// dev-dependency: xtask's (ADR-0001, ADR-20261206-1448) and its `agent-token` crate's
/// (ADR-20261206-1451). With `libm`, they are cargo-deny's whole allow-list, which is one list
/// for the whole graph, so `cargo deny` cannot tell them apart from a nami crate's
/// dependencies; a test keeps this table in step with `deny.toml`. xtask's own packages are
/// here too, since a dependency on one brings in its dependencies.
const TOOLING_CRATES: [&str; 40] = [
    "agent-token",
    "autocfg",
    "base64ct",
    "bitflags",
    "block-buffer",
    "cfg-if",
    "cmov",
    "const-oid",
    "cpubits",
    "cpufeatures",
    "crypto-bigint",
    "crypto-common",
    "crypto-primes",
    "ctutils",
    "der",
    "digest",
    "errno",
    "hmac",
    "hybrid-array",
    "libc",
    "linux-raw-sys",
    "num-traits",
    "pem-rfc7468",
    "pkcs1",
    "pkcs8",
    "proc-macro2",
    "quote",
    "rand_core",
    "rsa",
    "rustix",
    "sha2",
    "signature",
    "spki",
    "syn",
    "typenum",
    "unicode-ident",
    "windows-link",
    "windows-sys",
    "xtask",
    "zeroize",
];

/// The key that makes a dependency resolve to a crate other than the one its name says.
const RENAME_KEY: &str = "package";

/// U+FEFF, the byte order mark. Cargo skips one at the start of a file. In tidy, a line that
/// starts with one never acts as a header, so the manifest rules report it.
const BYTE_ORDER_MARK: char = '\u{feff}';

/// Lint levels that fail the gate. A warning counts, because `just` and CI deny warnings
/// (ADR-0006).
const ENFORCED_LEVELS: [&str; 3] = ["warn", "deny", "forbid"];

/// What a `[header]` says about the lines that follow it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Section {
    /// One of the dependency tables that the caller reads, such as `[dependencies]`, or its
    /// `[target.<x>.…]` form: every key names a dependency.
    Table,
    /// `[dependencies.NAME]`, or the same form of another table that the caller reads, and its
    /// target form: the keys describe `NAME`.
    Entry(String),
    /// Anything else, the dependency tables that the caller does not read included.
    Other,
}

/// The values that a line of a manifest leaves open for the next line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    /// How many arrays and inline tables are open.
    brackets: u32,
    /// The quote of the open multi-line string, `"` or `'`, if one is open.
    string: Option<u8>,
}

/// For each line of `text`, whether it starts inside a value that an earlier line opened: a
/// multi-line string, an array or an inline table. Cargo reads such a line as part of that
/// value, so a `[` at its start does not begin a header, though tidy would read one there.
///
/// The lexer knows strings, escapes, comments and brackets, which is all it needs to find where
/// a value ends in valid TOML. Cargo rejects a manifest that is not valid TOML, so such a
/// manifest cannot hide anything.
fn continuation_lines(text: &str) -> Vec<bool> {
    let mut open = Open { brackets: 0, string: None };
    let mut continues = Vec::new();
    for line in text.lines() {
        continues.push(open.brackets > 0 || open.string.is_some());
        let before = open;
        open = assert_lexed(line, before, lex_line(line, before));
    }
    assert_eq!(continues.len(), text.lines().count(), "the callers zip the flags with the lines");
    continues
}

/// Checks what [`lex_line`] read from `line`, which it found `before` and left `after`, and
/// returns `after`: it opens one array or inline table at most per bracket, and opens or closes
/// a multi-line string only at a delimiter.
fn assert_lexed(line: &str, before: Open, after: Open) -> Open {
    // The count can also fall, as a line closes brackets.
    let opened = after.brackets.saturating_sub(before.brackets);
    let opening = line.bytes().filter(|byte| *byte == b'[' || *byte == b'{');
    let brackets = u32::try_from(opening.count()).expect("a manifest line has < 2^32 bytes");
    assert!(opened <= brackets, "a line opens one value at most per bracket: {line}");
    if after.string != before.string {
        assert!(
            line.contains("\"\"\"") || line.contains("'''"),
            "a multi-line string opens or closes only at a delimiter: {line}"
        );
    }
    after
}

/// Reads one line of a manifest, which starts with the values that the lines `before` it left
/// open, and returns what it leaves open. A single-line string and a comment end with their
/// line; a multi-line string, an array and an inline table do not.
fn lex_line(line: &str, before: Open) -> Open {
    let mut open = before;
    let bytes = line.as_bytes();
    // The quotes in a row from `index`. Counting stops at six: an opening delimiter needs three
    // quotes, and a closing run takes at most five, two of content and three of delimiter.
    let run_at = |index: usize, quote: u8| -> usize {
        let rest = bytes.get(index..).unwrap_or_default();
        rest.iter().take(6).take_while(|&&byte| byte == quote).count()
    };
    // An open single-line string, and how many bytes the lexer has already read past `index`.
    let mut single: Option<u8> = None;
    let mut skip = 0_usize;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        let quote = single.or(open.string);
        if skip > 0 {
            skip -= 1;
        } else if escaped {
            escaped = false;
        } else if quote == Some(b'"') && byte == b'\\' {
            escaped = true;
        } else if single.is_some() && quote == Some(byte) {
            single = None;
        } else if open.string == Some(byte) && run_at(index, byte) >= 3 {
            // A closing delimiter may follow one or two quotes of the content.
            open.string = None;
            skip = run_at(index, byte).min(5) - 1;
        } else if quote.is_some() {
            // Any other byte of a string is its content.
        } else if byte == b'#' {
            break;
        } else if (byte == b'"' || byte == b'\'') && run_at(index, byte) >= 3 {
            open.string = Some(byte);
            skip = 2;
        } else if byte == b'"' || byte == b'\'' {
            single = Some(byte);
        } else if byte == b'[' || byte == b'{' {
            open.brackets += 1;
        } else if byte == b']' || byte == b'}' {
            open.brackets = open.brackets.saturating_sub(1);
        } else {
            // A key, a bare value, whitespace, `=`, `,` or `.` opens nothing.
        }
    }
    assert_eq!(skip, 0, "the quotes of a delimiter are on its line: {line}");
    if escaped {
        assert_eq!(single.or(open.string), Some(b'"'), "an escape is only in a basic string");
    }
    open
}

/// The names of the crates under `crates/`, sorted. A workspace crate is named after its
/// directory (ADR-0015).
pub(crate) fn workspace_crates(root: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(root.join("crates"))?
        .map(|entry| entry.map(|directory| directory.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<_>>()?;
    names.sort();
    assert!(names.iter().all(|name| !name.is_empty()), "crate directories have names");
    Ok(names)
}

/// The package names of the apps, sorted.
///
/// One for each directory under `apps/` that holds a `Cargo.toml`, read from its `[package]`
/// table ([`package_name`]). A hidden directory that holds a `Cargo.toml` is an error that
/// names the file: the shell's `apps/*/Cargo.toml` in `just deny` skips it, so no `cargo deny`
/// run would check that app with `apps/deny.toml`. A hidden directory without one is no app.
/// The test
/// `deny_excludes_exactly_the_apps` reads the apps with this function too, so `deny.toml`'s
/// exclude list and this rule name the same apps. cargo-deny's check of the nami crates' graph
/// with `deny.toml` excludes the apps, so it sees none of the crates that an app brings in: only
/// `apps/deny.toml`, the apps' looser policy, checks those (ADR-20261201-2115, point 3). A
/// manifest whose package name tidy cannot read, or whose name is empty, is an error that names
/// the file, so that an app cannot go unnamed. A tree without `apps/`, such as a test's scratch
/// workspace, has no apps, as the workspace's `apps/*` member glob matches none there.
///
/// # Errors
///
/// Returns an error if `apps/` or an app's manifest cannot be read, if a manifest names no
/// package that tidy can read, or if a hidden directory under `apps/` holds a manifest.
pub fn app_crates(root: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    let entries = match fs::read_dir(root.join("apps")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(names),
        read => read?,
    };
    for entry in entries {
        let directory = entry?.path();
        let manifest = directory.join("Cargo.toml");
        let hidden =
            directory.file_name().is_some_and(|name| name.as_encoded_bytes().starts_with(b"."));
        if !manifest.is_file() {
            continue;
        }
        if hidden {
            let message = format!(
                "{}: an app in a hidden directory, which `just deny`'s `apps/*/Cargo.toml` skips, \
                 so no `cargo deny` run checks it with `apps/deny.toml`; rename the directory so \
                 that it does not start with `.`, or remove it",
                manifest.display()
            );
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        let text = fs::read_to_string(&manifest)?;
        let Some(name) = package_name(&text).filter(|name| !name.is_empty()) else {
            let message = format!(
                "{}: no `name` in its `[package]` table that tidy can read gives the app a name; \
                 write it as `name = \"...\"` under `[package]`",
                manifest.display()
            );
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        };
        names.push(name.to_owned());
    }
    names.sort();
    assert!(names.iter().all(|name| !name.is_empty()), "every app's package has a name");
    Ok(names)
}

/// The `name` of the `[package]` table of the manifest `text`: a `name` key under the
/// `[package]` header, or a `package.name` key before any header, spaced or not, whose value is
/// a string that [`string_value`] reads. A line inside a value that an earlier line opened is
/// no key ([`continuation_lines`]). `None` when there is no such key, as when the name is
/// written in an inline table, `package = { name = ".." }`, or with an escape.
fn package_name(text: &str) -> Option<&str> {
    let mut header: Vec<String> = Vec::new();
    for (untrimmed, continues) in text.lines().zip(continuation_lines(text)) {
        let line = untrimmed.trim();
        if continues {
            continue;
        }
        if line.starts_with('[') {
            header = header_segments(line);
            continue;
        }
        let Some((key, value)) = key_and_value(line) else {
            continue;
        };
        let mut path = header.clone();
        path.extend(key_segments(key));
        if path == ["package", "name"] {
            return string_value(value);
        }
    }
    None
}

/// Checks the dependencies of one crate manifest. The normal and build dependencies are each
/// `libm` or a workspace crate, and none is renamed; no dev-dependency is a tooling crate or
/// one of `apps` ([`check_dev_dependencies`]). A dependency table written as a dotted key, such
/// as `dependencies.serde = "1"`, is read too ([`dotted_line`]). A line that starts with a byte
/// order mark is reported, and does not change the section, so it cannot hide a dependency.
pub(crate) fn check_manifest(
    relative: &Path,
    text: &str,
    workspace_crates: &[String],
    apps: &[String],
) -> Vec<Violation> {
    let is_allowed =
        |name: &str| name == "libm" || workspace_crates.iter().any(|member| member == name);
    let mut violations = Vec::new();
    let mut section = Section::Other;
    let mut header: Vec<String> = Vec::new();
    let mut in_dotted = false;
    let lines = text.lines().zip(continuation_lines(text));
    for (line_index, (untrimmed, continues)) in lines.enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("manifest has < 2^32 lines");
        let line = untrimmed.trim();
        let mut report = |message: String| {
            violations.push(Violation::new(relative, line_number, RULE, message));
        };
        if line.starts_with(BYTE_ORDER_MARK) {
            report(byte_order_mark(relative));
        } else if !continues && line.starts_with('[') {
            section = section_of(line, &RUNTIME_TABLES);
            header = header_segments(line);
            in_dotted = false;
            if let Section::Entry(name) = &section
                && !is_allowed(name)
            {
                report(disallowed(name));
            }
        } else if line.is_empty() || line.starts_with('#') {
            // Blank lines and comments say nothing about dependencies.
        } else if section == Section::Table || (continues && in_dotted) {
            report_table_line(line, &is_allowed, &mut report);
        } else if section == Section::Other && !continues {
            let dotted = dotted_line(&header, line, &RUNTIME_TABLES);
            in_dotted = report_dotted_line(&dotted, &is_allowed, &mut report);
        } else if let Section::Entry(name) = &section
            && key_of(line).is_some_and(|key| key.first().is_some_and(|first| first == RENAME_KEY))
        {
            report(renamed(name));
        } else {
            // A line of a section that holds no dependency, or a dependency key other than its
            // rename.
        }
    }
    violations.extend(check_dev_dependencies(relative, text, apps));
    violations.sort_by_key(|violation| violation.line);
    violations
}

/// Checks the dev-dependencies of one crate manifest: none is a tooling crate
/// ([`TOOLING_CRATES`]) or one of `apps` ([`app_crates`]), which no nami crate depends on
/// (ADR-20261201-2115, point 1), under its own name or renamed to one with `package = "..."`.
/// Any other crate is left to `deny.toml`'s allow-list, whose check excludes the apps and so
/// does not see an app's dependencies. A `package` key is read on every line of a
/// dev-dependency, continuation lines included, so a rename inside a value that spans lines is
/// seen too. A name or a `package` value that tidy cannot read, such as one with an escape, is
/// reported, so that an unusual spelling cannot hide a tooling crate. A dev-dependency table
/// written as a dotted key is read too ([`dotted_line`]).
fn check_dev_dependencies(relative: &Path, text: &str, apps: &[String]) -> Vec<Violation> {
    let mut violations: Vec<Violation> = Vec::new();
    let mut section = Section::Other;
    let mut header: Vec<String> = Vec::new();
    // #[gamma::skip(literal.bool_flip, reason = "a value's first line sets it before any read")]
    let mut in_dotted = false;
    let lines = text.lines().zip(continuation_lines(text));
    for (line_index, (untrimmed, continues)) in lines.enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("manifest has < 2^32 lines");
        let line = untrimmed.trim();
        let mut messages: Vec<String> = Vec::new();
        // Blank lines and comments say nothing about dependencies. Read on, a blank line reports
        // nothing, and the `in_dotted` that it clears is set again before any read, by the line
        // that opens the next value.
        // #[gamma::skip(logical.or_remove_left, reason = "a blank line changes nothing read")]
        let says_nothing = line.is_empty() || line.starts_with('#');
        if !continues && line.starts_with('[') {
            section = section_of(line, &DEV_TABLES);
            header = header_segments(line);
            // #[gamma::skip(stmt.delete_assign, literal.bool_flip, reason = "set before any read")]
            // #[gamma::skip(assign_value.default, reason = "the default of a bool is false")]
            in_dotted = false;
            if let Section::Entry(name) = &section {
                messages = dev_messages(vec![readable_name(name)], apps);
            }
        } else if says_nothing {
            // Nothing to read.
        } else if section == Section::Table && !continues {
            messages = dev_messages(dev_table_names(line), apps);
        } else if section != Section::Other || (continues && in_dotted) {
            messages = dev_messages(renamed_to(line), apps);
        } else if !continues {
            let dotted = dotted_line(&header, line, &DEV_TABLES);
            in_dotted = dotted != Dotted::Outside;
            messages = match dotted {
                Dotted::Line(table_line) => dev_messages(dev_table_names(&table_line), apps),
                Dotted::Whole(table) => vec![whole_table(&table)],
                Dotted::Outside => Vec::new(),
            };
        } else {
            // A line that continues a value outside any dev-dependency.
        }
        for message in messages {
            violations.push(Violation::new(relative, line_number, RULE, message));
        }
    }
    violations
}

/// The messages for the crates that a line of a dev-dependency names: one for each tooling
/// crate, one for each of `apps`, and one for each name or value that tidy cannot read.
fn dev_messages(named: Vec<Result<&str, &str>>, apps: &[String]) -> Vec<String> {
    named
        .into_iter()
        .filter_map(|found| match found {
            Ok(crate_name) if TOOLING_CRATES.contains(&crate_name) => Some(tooling(crate_name)),
            Ok(crate_name) if apps.iter().any(|app_name| app_name == crate_name) => {
                Some(app(crate_name))
            }
            Ok(_) => None,
            Err(unread) => Some(unreadable_dev_name(unread)),
        })
        .collect()
}

/// How a `key = value` line outside a dependency table's header reads, when its dotted key, or
/// a key of its inline-table value at any depth joined to it, reaches into one of `tables`: the
/// same line as it would read under that table's own header.
#[derive(Debug, PartialEq, Eq)]
enum Dotted {
    /// Neither the key nor a key of its inline-table value, joined to it, reaches into
    /// `tables`.
    Outside,
    /// The key names a dependency inside a table, as `dependencies.serde = "1"` does: the line
    /// as it would read under the table's header, `serde = "1"`.
    Line(String),
    /// The line writes a whole table as an inline table, as `dependencies = { serde = "1" }`
    /// and `target.<x> = { dependencies = { ... } }` do: the table's dotted key, made of the
    /// header's, the line's key and the inline table's keys, down to the table.
    Whole(String),
}

/// How a `key = value` line under the header whose dotted key is `header`, or before any header
/// when `header` is empty, reads against `tables`. Cargo reads a dotted key as the tables it
/// names, so `dependencies.serde = "1"` in the root table, `dependencies.libc = "0.2"` under
/// `[target.<x>]`, and `target.<x>.dependencies.libc = "0.2"` each add a dependency, though no
/// header names the table. A dependency table inside a larger inline table, at any depth, as
/// in `target.<x> = { dependencies = { ... } }` or `target = { <x> = { dependencies = ... } }`,
/// is read as a whole table ([`inline_key_paths`]) when it holds a key, and a line whose own key
/// names the table is read as one when its value is an inline table. So `dependencies =
/// ["serde"]`, a feature's list under `[features]` or in `features = { .. }`, is no table.
fn dotted_line(header: &[String], line: &str, tables: &[&str]) -> Dotted {
    let Some((key, value)) = key_and_value(line) else {
        return Dotted::Outside;
    };
    let path: Vec<String> = header.iter().cloned().chain(key_segments(key)).collect();
    let Some(table) = path.iter().position(|segment| tables.contains(&segment.as_str())) else {
        let is_inline_table = value.trim_start().starts_with('{');
        let nested = if is_inline_table { inline_key_paths(value) } else { Vec::new() };
        let whole = nested.into_iter().find_map(|inner_path| {
            let full: Vec<String> = path.iter().cloned().chain(inner_path).collect();
            let inner = full.iter().position(|segment| tables.contains(&segment.as_str()))?;
            // A dependency table holds a key; a key that holds none, such as a feature's list
            // `dependencies = ["serde"]` or an empty table, adds no dependency.
            if full.len() <= inner + 1 {
                return None;
            }
            Some(dotted_key(full.get(..=inner)?))
        });
        return whole.map_or(Dotted::Outside, Dotted::Whole);
    };
    let (outer, inside) = path.split_at(table + 1);
    if inside.is_empty() {
        // Only an inline table is a whole dependency table; `dependencies = ["serde"]` under
        // `[features]` is a feature's list.
        let is_inline_table = value.trim_start().starts_with('{');
        return if is_inline_table { Dotted::Whole(dotted_key(outer)) } else { Dotted::Outside };
    }
    Dotted::Line(format!("{} ={value}", dotted_key(inside)))
}

/// The dotted key of `segments`, each as [`key_segments`] gives it, without quotes: a bare key
/// stays bare, and any other segment is quoted, so that [`key_segments`] reads the key back as
/// the same segments. `["target", "cfg(unix)", "dependencies"]` gives
/// `target."cfg(unix)".dependencies`, and an empty segment gives `""`. A known limit: it is
/// not always a TOML key. `key_segments` decodes no escapes, so a segment with a backslash, from
/// `'a\'`, is written `"a\"`, which TOML reads as an escape.
fn dotted_key(segments: &[String]) -> String {
    assert!(!segments.is_empty(), "a key has a segment");
    let quoted: Vec<String> = segments.iter().map(|segment| quoted_segment(segment)).collect();
    let key = quoted.join(".");
    assert_eq!(key_segments(&key), segments, "the key reads back as its segments");
    key
}

/// One segment of [`dotted_key`]: bare if it is a bare key, else in the quotes it does not
/// hold. A segment that holds both kinds, which only a crafted key gives, is written one
/// character at a time, as quoted pieces that [`key_segments`] joins.
fn quoted_segment(segment: &str) -> String {
    let is_bare = !segment.is_empty()
        && segment.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let quoted = if is_bare {
        segment.to_owned()
    } else if !segment.contains('"') {
        format!("\"{segment}\"")
    } else if !segment.contains('\'') {
        format!("'{segment}'")
    } else {
        let pieces =
            segment.chars().map(|c| if c == '"' { "'\"'".to_owned() } else { format!("\"{c}\"") });
        pieces.collect()
    };
    assert!(!quoted.is_empty(), "a segment is written as at least one character");
    quoted
}

/// Reports a line outside a dependency table's header, read by [`dotted_line`], as
/// [`report_table_line`] would under the table's header, and returns whether the line reaches
/// into a dependency table, so that the lines that continue its value are read too.
fn report_dotted_line(
    dotted: &Dotted,
    is_allowed: &impl Fn(&str) -> bool,
    report: &mut impl FnMut(String),
) -> bool {
    match dotted {
        Dotted::Line(table_line) => report_table_line(table_line, is_allowed, report),
        Dotted::Whole(table) => report(whole_table(table)),
        Dotted::Outside => {}
    }
    *dotted != Dotted::Outside
}

/// The message for a dependency table written as one inline table, `dependencies = { ... }`.
fn whole_table(table: &str) -> String {
    format!(
        "the dependency table `{table}` is written as one inline table, which tidy does not \
         read; write it as a `[{table}]` table, one dependency on each line, so that tidy can \
         check it (ADR-0001)"
    )
}

/// The crates that one `name = ...` line of a `[dev-dependencies]` table names: its key, and
/// every crate it renames a dependency to. An `Err` holds a name or a value that tidy cannot
/// read.
fn dev_table_names(line: &str) -> Vec<Result<&str, &str>> {
    assert!(!line.starts_with('['), "the caller reads a header itself, never as a table line");
    let mut names = renamed_to(line);
    let Some((key, value)) = key_and_value(line) else {
        return names;
    };
    let segments = key_segments(key);
    let is_dotted_rename = segments.get(1).is_some_and(|sub_key| sub_key == RENAME_KEY);
    if is_dotted_rename {
        names.push(string_value(value).ok_or(value.trim()));
    }
    if let Some(name) = key.split('.').next().map(str::trim).filter(|name| !name.is_empty()) {
        names.push(readable_name(name.trim_matches(['"', '\''])));
    }
    names
}

/// The crates that `package = "..."` keys on `line` name, whether the key is the line's own,
/// as in a `[dev-dependencies.NAME]` table, or one of an inline table's. An `Err` holds a value
/// that tidy cannot read. A `package` key written with an escape, `"pack\u0061ge"`, is not
/// read: writing one takes a deliberate act, not an honest mistake (ADR-20261202-1638).
fn renamed_to(line: &str) -> Vec<Result<&str, &str>> {
    assert_eq!(line, line.trim(), "the caller trims the line, so a key starts at its start");
    let pieces = line.split(['{', ',']);
    let renames = pieces.filter_map(|piece| piece.split_once('='));
    let targets: Vec<Result<&str, &str>> = renames
        .filter(|(key, _value)| key.trim().trim_matches(['"', '\'']) == RENAME_KEY)
        .map(|(_key, value)| string_value(value).ok_or(value.trim()))
        .collect();
    targets
}

/// A crate's name as a key, or an `Err` if tidy cannot read it: tidy does not decode TOML
/// escapes, so a name with a backslash could spell any crate.
fn readable_name(name: &str) -> Result<&str, &str> {
    if name.contains('\\') { Err(name) } else { Ok(name) }
}

/// The content of the TOML string that `value` starts with: a basic `"..."` or literal `'...'`
/// string, or their multi-line forms on one line. `None` for any other value, and for a basic
/// string with an escape, which tidy does not decode.
fn string_value(value: &str) -> Option<&str> {
    let start = value.trim_start();
    for quote in ["\"\"\"", "'''", "\"", "'"] {
        let Some(rest) = start.strip_prefix(quote) else {
            continue;
        };
        let content = rest.split(quote).next().filter(|_| rest.contains(quote))?;
        let escaped = quote.starts_with('"') && content.contains('\\');
        return (!escaped).then_some(content);
    }
    None
}

/// The message for a dev-dependency's name or `package` value, `text`, that tidy cannot read.
fn unreadable_dev_name(text: &str) -> String {
    format!(
        "cannot read the dev-dependency name or `package` value `{text}`; write it as a plain \
         name or a string without escapes, so that tidy can check that it is no tooling crate \
         (ADR-0001)"
    )
}

/// The message for the dev-dependency `name`, which is a tooling crate.
fn tooling(name: &str) -> String {
    format!(
        "dev-dependency `{name}` is a tooling crate, which an ADR allows only for xtask or the \
         dylint library, not for nami's crates, not even in their tests. Write the test without \
         it, or allow the crate in an ADR approved by a human (ADR-0001)"
    )
}

/// The message for the dev-dependency `name`, which is an app.
fn app(name: &str) -> String {
    format!(
        "dev-dependency `{name}` is an app, which no nami crate depends on, not even in its \
         tests: `deny.toml`'s check of the nami crates excludes the apps, so the crates that the \
         app brings in would reach a nami crate under only the apps' policy (`apps/deny.toml`). \
         Write the test without it (ADR-20261201-2115, ADR-0001)"
    )
}

/// Checks the workspace manifest. Crates inherit `[workspace.dependencies]` with
/// `name.workspace = true`, so a rename there would hide a crate from [`check_manifest`]. A
/// `[patch]` or `[replace]` there would swap the source of `libm` under its own name. The
/// table written as a dotted key, `workspace.dependencies.libm = { ... }`, is read too.
pub(crate) fn check_workspace_manifest(relative: &Path, text: &str) -> Vec<Violation> {
    let mut violations = check_overrides(relative, text);
    let mut section = Section::Other;
    let mut header: Vec<String> = Vec::new();
    let mut in_dotted = false;
    let lines = text.lines().zip(continuation_lines(text));
    for (line_index, (untrimmed, continues)) in lines.enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("manifest has < 2^32 lines");
        let line = untrimmed.trim();
        let mut report = |message: String| {
            violations.push(Violation::new(relative, line_number, RULE, message));
        };
        if !continues && line.starts_with('[') {
            header = header_segments(line);
            in_dotted = false;
            let is_workspace = header.first().is_some_and(|first| first == "workspace");
            section =
                if is_workspace { section_of(line, &["dependencies"]) } else { Section::Other };
        } else if line.is_empty() || line.starts_with('#') {
            // Blank lines and comments say nothing about dependencies.
        } else if section == Section::Table || (continues && in_dotted) {
            report_table_line(line, &|_name: &str| true, &mut report);
        } else if section == Section::Other && !continues {
            let key = key_of(line).unwrap_or_default();
            let path_start = header.first().or(key.first());
            let in_workspace = path_start.is_some_and(|first| first == "workspace");
            let dotted = if in_workspace {
                dotted_line(&header, line, &["dependencies"])
            } else {
                Dotted::Outside
            };
            in_dotted = report_dotted_line(&dotted, &|_name: &str| true, &mut report);
        } else if let Section::Entry(name) = &section
            && key_of(line).is_some_and(|key| key.first().is_some_and(|first| first == RENAME_KEY))
        {
            report(renamed(name));
        } else {
            // A line of a section that holds no dependency, or a dependency key other than its
            // rename.
        }
    }
    violations
}

/// Reports every `[patch.<source>]` and `[replace]` table of the workspace manifest, and the
/// same keys written as dotted or inline keys in its root table. Cargo applies only the root
/// manifest's overrides, so crate manifests are not read.
///
/// `cargo deny check sources` rejects a git override but accepts a path override, because a
/// path dependency has no source to check. So the rule bans both, and does not rely on it.
///
/// Tidy does not decode TOML escapes, so `"patch"` would read as another key. A top-level
/// key with a backslash is reported too, because it could spell an override. So is a line that
/// starts with a byte order mark: it could be a header or a key, and it does not end the root
/// table.
fn check_overrides(relative: &Path, text: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    let mut in_root_table = true;
    let lines = text.lines().zip(continuation_lines(text));
    for (line_index, (untrimmed, continues)) in lines.enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("manifest has < 2^32 lines");
        let line = untrimmed.trim();
        let key = if !continues && line.starts_with('[') {
            in_root_table = false;
            header_segments(line).into_iter().next()
        } else if in_root_table && !line.starts_with('#') {
            key_of(line).and_then(|segments| segments.into_iter().next())
        } else {
            None
        };
        let problem = match key {
            _ if line.starts_with(BYTE_ORDER_MARK) => Some(byte_order_mark(relative)),
            Some(name) if OVERRIDE_KEYS.contains(&name.as_str()) => Some(overridden(&name)),
            Some(name) if name.contains('\\') => Some(escaped(&name)),
            Some(_) | None => None,
        };
        if let Some(message) = problem {
            violations.push(Violation::new(relative, line_number, OVERRIDE_RULE, message));
        }
    }
    let line_count = text.lines().count();
    assert!(
        violations.is_sorted_by(|earlier, later| earlier.line < later.line),
        "at most one violation per line, in line order"
    );
    assert!(
        violations.iter().all(|violation| {
            usize::try_from(violation.line).is_ok_and(|line| (1..=line_count).contains(&line))
        }),
        "every reported line is a line of the manifest"
    );
    violations
}

/// The message for a line of the manifest or cargo configuration file `relative` that starts
/// with a byte order mark.
fn byte_order_mark(relative: &Path) -> String {
    assert!(!relative.as_os_str().is_empty(), "the message names the file");
    format!(
        "a line of `{}` starts with a byte order mark (U+FEFF); tidy does not read such a line \
         as a header, so it could hide a dependency, an override or a target table; remove the \
         mark (ADR-0001)",
        relative.display()
    )
}

/// The message for the top-level key `key` of the workspace manifest, which holds an escape.
fn escaped(key: &str) -> String {
    format!(
        "cannot read the top-level key `{key}` of the workspace manifest: it holds an escape, \
         which tidy does not decode, so it could spell `patch` or `replace`. Write the key \
         without escapes (ADR-0001)"
    )
}

/// The message for the top-level table `[key]` of the workspace manifest, which overrides a
/// dependency's source.
fn overridden(key: &str) -> String {
    format!(
        "`[{key}]` in the workspace manifest swaps a dependency's source under its own name, \
         and `cargo deny` does not see a path override; remove it and depend on the released \
         crate. Changing `libm` needs an ADR approved by a human (ADR-0001)"
    )
}

/// Reports the top-level `patch`, `source`, `paths` and `include` keys of a cargo configuration
/// file (`.cargo/config.toml` or `.cargo/config`), as headers and as dotted or inline keys in
/// its root table. Cargo reads `[patch]` there as it does in the workspace manifest, `[source]`
/// can replace a registry with local files, `paths = [..]` makes a local directory stand in for
/// every crate of the same name, and `include = [..]` merges another file, which tidy does not
/// read. None of them shows in `Cargo.toml`, so [`check_overrides`] cannot see them.
///
/// As there, a top-level key with a backslash is reported too: tidy does not decode TOML
/// escapes, so it could spell any of them. So is a line that starts with a byte order mark,
/// which does not end the root table either.
pub(crate) fn check_cargo_config(relative: &Path, text: &str) -> Vec<Violation> {
    let rule = "cargo-config-override";
    let mut violations = Vec::new();
    let mut in_root_table = true;
    let lines = text.lines().zip(continuation_lines(text));
    for (line_index, (untrimmed, continues)) in lines.enumerate() {
        let line_number = u32::try_from(line_index + 1).expect("a config has < 2^32 lines");
        let line = untrimmed.trim();
        let key = if !continues && line.starts_with('[') {
            in_root_table = false;
            header_segments(line).into_iter().next()
        } else if in_root_table && !line.starts_with('#') {
            key_of(line).and_then(|segments| segments.into_iter().next())
        } else {
            None
        };
        let problem = match key {
            _ if line.starts_with(BYTE_ORDER_MARK) => Some(byte_order_mark(relative)),
            Some(name) if ["patch", "source", "paths", "include"].contains(&name.as_str()) => {
                Some(config_overridden(relative, &name))
            }
            Some(name) if name.contains('\\') => Some(config_escaped(relative, &name)),
            Some(_) | None => None,
        };
        if let Some(message) = problem {
            violations.push(Violation::new(relative, line_number, rule, message));
        }
    }
    let line_count = text.lines().count();
    assert!(
        violations.is_sorted_by(|earlier, later| earlier.line < later.line),
        "at most one violation per line, in line order"
    );
    assert!(
        violations.iter().all(|violation| {
            usize::try_from(violation.line).is_ok_and(|line| (1..=line_count).contains(&line))
        }),
        "every reported line is a line of the config"
    );
    violations
}

/// The message for the top-level key `key` of the cargo configuration file `relative`, which
/// holds an escape.
fn config_escaped(relative: &Path, key: &str) -> String {
    assert!(key.contains('\\'), "only a key with an escape is reported as one");
    assert!(!relative.as_os_str().is_empty(), "the message names the file");
    format!(
        "cannot read the top-level key `{key}` of `{}`: it holds an escape, which tidy does not \
         decode, so it could spell `patch`, `source`, `paths` or `include`. Write the key \
         without escapes (ADR-0001)",
        relative.display()
    )
}

/// The message for the top-level key `key` of the cargo configuration file `relative`: a
/// `patch` or `source` table, or a `paths` or `include` key.
fn config_overridden(relative: &Path, key: &str) -> String {
    assert!(!key.contains('\\'), "a key with an escape is reported as one");
    assert!(!relative.as_os_str().is_empty(), "the message names the file");
    let file = relative.display();
    if key == "include" {
        return format!(
            "`include` in `{file}` merges another file into cargo's configuration, and tidy \
             does not read that file, so it could swap a dependency's source; remove it and \
             write the settings in `{file}` itself (ADR-0001)"
        );
    }
    let what = if key == "paths" { "`paths`".to_owned() } else { format!("`[{key}]`") };
    format!(
        "{what} in `{file}` swaps a dependency's source under its own name, and `cargo deny` \
         does not see a path override; remove it and depend on the released crate. Changing \
         `libm` needs an ADR approved by a human (ADR-0001)"
    )
}

/// The lints that the table `[<table>]` of a manifest switches on: those set to `warn`, `deny`
/// or `forbid`, as a plain string or as `{ level = "..." }`. A lint set to `allow` is not listed.
pub(crate) fn enforced_lints(manifest: &str, table: &[&str]) -> Vec<String> {
    let mut lints = Vec::new();
    let mut in_table = false;
    let lines = manifest.lines().map(str::trim).zip(continuation_lines(manifest));
    for (line, continues) in lines {
        if continues {
            // A line inside a value, such as a multi-line string, is neither a header nor a
            // setting.
        } else if line.starts_with('[') {
            in_table = header_segments(line) == table;
        } else if in_table
            && !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
        {
            let segments = key_segments(key);
            let level = match segments.get(1).map(String::as_str) {
                None => lint_level(value),
                Some("level") => quoted(value),
                Some(_) => None,
            };
            if let Some(name) = segments.first()
                && level.is_some_and(|setting| ENFORCED_LEVELS.contains(&setting))
            {
                lints.push(name.clone());
            }
        } else {
            // A line outside the table, a comment, or a line with no `=` sets no lint.
        }
    }
    lints
}

/// The level in the value of a lint: `"deny"` or `{ level = "deny", priority = -1 }`.
fn lint_level(value: &str) -> Option<&str> {
    if !value.trim_start().starts_with('{') {
        return quoted(value);
    }
    let mut settings = value.split(['{', ',', '}']).filter_map(|piece| piece.split_once('='));
    settings.find(|(key, _)| key.trim() == "level").and_then(|(_, level)| quoted(level))
}

/// The content of the double-quoted string that `value` starts with.
fn quoted(value: &str) -> Option<&str> {
    let mut parts = value.split('"');
    let before = parts.next()?;
    let content = parts.next()?;
    let _after = parts.next()?;
    before.trim().is_empty().then_some(content)
}

/// Reports what is wrong with one `name = ...` line of a dependency table.
fn report_table_line(
    line: &str,
    is_allowed: &impl Fn(&str) -> bool,
    report: &mut impl FnMut(String),
) {
    let Some((key, value)) = key_and_value(line) else {
        report(format!(
            "cannot read `{line}` as `name = ...`; write each dependency on one line, so that \
             tidy can check it (ADR-0001)"
        ));
        return;
    };
    let segments = key_segments(key);
    let name = segments.first().map_or("", String::as_str);
    if !is_allowed(name) {
        report(disallowed(name));
    }
    let renamed_by_dotted_key = segments.get(1).is_some_and(|sub_key| sub_key == RENAME_KEY);
    if renamed_by_dotted_key
        || inline_table_keys(value).iter().any(|inline_key| inline_key == RENAME_KEY)
    {
        report(renamed(name));
    }
}

/// The message for the runtime dependency `name`, which is not allowed.
fn disallowed(name: &str) -> String {
    format!(
        "runtime dependency `{name}`; the only runtime dependency allowed is `libm`. Adding a \
         crate needs an ADR approved by a human (ADR-0001)"
    )
}

/// The message for the dependency `name` renamed with a [`RENAME_KEY`] key.
fn renamed(name: &str) -> String {
    format!(
        "dependency `{name}` is renamed with `{RENAME_KEY} = \"...\"`; a rename hides the real \
         crate behind an allowed name. Depend on the crate under its own name (ADR-0001)"
    )
}

/// Classifies a `[header]` line. `tables` are the table names that hold dependencies.
fn section_of(header: &str, tables: &[&str]) -> Section {
    let segments = header_segments(header);
    let mut after_table = segments.iter().skip_while(|segment| !tables.contains(&segment.as_str()));
    match (after_table.next(), after_table.next()) {
        (Some(_table), Some(name)) => Section::Entry(name.clone()),
        (Some(_table), None) => Section::Table,
        (None, _) => Section::Other,
    }
}

/// The dotted key inside a `[header]` or `[[header]]`, split into its segments.
pub(crate) fn header_segments(header: &str) -> Vec<String> {
    let inner = header.trim_start_matches('[');
    let mut quote: Option<char> = None;
    let mut end = inner.len();
    for (index, character) in inner.char_indices() {
        if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && (character == '"' || character == '\'') {
            quote = Some(character);
        } else if quote.is_none() && character == ']' {
            end = index;
            break;
        } else {
            // Any other character, or any character inside quotes, belongs to the key.
        }
    }
    key_segments(inner.get(..end).unwrap_or(inner))
}

/// The dotted key of a `key = value` line, split into its segments.
fn key_of(line: &str) -> Option<Vec<String>> {
    key_and_value(line).map(|(key, _value)| key_segments(key))
}

/// A `key = value` line split at its first `=` outside quotes, so that a quoted key segment
/// such as `'cfg(target_os = "linux")'` stays whole. A known limit: an escaped quote inside a
/// basic string key, `"a\"b"`, is read as the end of the string, as in [`key_segments`], so
/// such a key is misread. A `cfg(..)` key needs no escape when it is written in single quotes,
/// `'cfg(target_os = "linux")'`.
fn key_and_value(line: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    for (index, character) in line.char_indices() {
        if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && (character == '"' || character == '\'') {
            quote = Some(character);
        } else if quote.is_none() && character == '=' {
            let (key, rest) = line.split_at(index);
            let value = rest.strip_prefix('=').expect("the split is at the `=`");
            return Some((key, value));
        } else {
            // Any other character, or any character inside quotes, belongs to the key.
        }
    }
    None
}

/// Splits a dotted TOML key at the dots outside quotes, and strips whitespace and quotes from
/// each segment: `target.'cfg(unix)'.dependencies` has three segments.
fn key_segments(key: &str) -> Vec<String> {
    let mut segments = vec![String::new()];
    let mut quote: Option<char> = None;
    for character in key.chars() {
        if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && (character == '"' || character == '\'') {
            quote = Some(character);
        } else if quote.is_none() && character == '.' {
            segments.push(String::new());
        } else {
            let segment = segments.last_mut().expect("the segments start with one and only grow");
            segment.push(character);
        }
    }
    segments.iter().map(|segment| segment.trim().to_owned()).collect()
}

/// The keys of an inline table `{ a = 1, b.c = 2 }`: here `a` and `b`. The split is on commas
/// and braces wherever they are, so a value may add keys that are not there; the rule that
/// reads them is a ban, which makes that the safe direction.
fn inline_table_keys(value: &str) -> Vec<String> {
    let pieces = value.split(['{', ',']);
    let keys = pieces.filter_map(key_of);
    keys.filter_map(|segments| segments.first().cloned()).collect()
}

/// The dotted key of every key in the inline table `value`, at any depth, relative to the
/// table: `{ a = 1, b = { c.d = 2 } }` gives `a`, `b` and `b.c.d`. Text in quotes is part of a
/// key or a string, never a key of its own, so `{ a = "b = c" }` gives `a` only; in a basic
/// string, `".."`, a backslash escapes the next character, so `\"` does not end it. Each table
/// in an array counts under the array's key: `{ x = [{ y = 1 }, { z = 2 }] }` gives `x`, `x.y`
/// and `x.z`. A known limit: a multi-line string, `"""..."""`, is read as three basic strings, so
/// one written on one line that holds a lone quote is misread.
fn inline_key_paths(value: &str) -> Vec<Vec<String>> {
    let mut paths: Vec<Vec<String>> = Vec::new();
    // The key path and the opening bracket, `{` or `[`, of each open table and array.
    let mut open: Vec<(Vec<String>, char)> = Vec::new();
    let mut last_key: Vec<String> = Vec::new();
    let mut key_start: Option<usize> = None;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in value.char_indices() {
        if let Some(closing) = quote {
            if escaped {
                escaped = false;
            } else if closing == '"' && character == '\\' {
                escaped = true;
            } else if character == closing {
                quote = None;
            } else {
                // Any other character of the string.
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '{' => {
                let table = match open.last() {
                    None => Vec::new(),
                    Some((array, '[')) => array.clone(),
                    Some(_) => last_key.clone(),
                };
                open.push((table, '{'));
                key_start = Some(index + 1);
            }
            '[' => {
                open.push((last_key.clone(), '['));
                key_start = None;
            }
            ',' => key_start = Some(index + 1),
            '}' | ']' => {
                open.truncate(open.len().saturating_sub(1));
                key_start = None;
            }
            '=' => {
                let key_text = key_start.take().and_then(|start| value.get(start..index));
                if let (Some((table, '{')), Some(key)) = (open.last(), key_text) {
                    last_key = table.iter().cloned().chain(key_segments(key)).collect();
                    paths.push(last_key.clone());
                }
            }
            _ => {}
        }
    }
    paths
}

/// The rule that keeps Cargo's target tables out of the packages that `cargo_package` builds.
const TARGET_RULE: &str = "cargo-target-table";

/// Cargo's target tables. `cargo_package` builds the targets that Cargo finds by its default
/// layout and does not read these, so with one of them cargo and Bazel would build different
/// targets, and the Bazel gate could test less than cargo.
const TARGET_TABLES: [&str; 5] = ["lib", "bin", "test", "bench", "example"];

/// The manifest that [`check_target_tables`] does not read: the lints', whose `[lib]` sets the
/// `cdylib` crate type that dylint needs. `.github/CODEOWNERS` protects it instead.
const LINTS_MANIFEST: &str = "lints/Cargo.toml";

/// True if `relative` is a `Cargo.toml` that [`check_target_tables`] reads: every one below the
/// root except [`LINTS_MANIFEST`] and those below `bazel/`, whose build files are protected. The
/// path alone decides, so this covers every manifest that `cargo_package` builds: the Bazel
/// build refuses a `Cargo.toml` with no `BUILD.bazel` of its own.
pub(crate) fn is_package_manifest(relative: &Path) -> bool {
    let directory = relative.parent().unwrap_or_else(|| Path::new(""));
    relative.file_name().is_some_and(|name| name == "Cargo.toml")
        && directory != Path::new("")
        && relative != Path::new(LINTS_MANIFEST)
        && !relative.starts_with("bazel")
}

/// The keys of `[package]` that change which targets or build script cargo builds:
/// `cargo_package` reads none of them, and finds `build.rs` and the targets by the default
/// layout only.
const PACKAGE_KEYS: [&str; 6] =
    ["build", "autolib", "autobins", "autotests", "autobenches", "autoexamples"];

/// Reports Cargo's target tables in a package manifest: a `[lib]`, `[[bin]]`, `[[test]]`,
/// `[[bench]]` or `[[example]]` header, or the same table as a key of the root table
/// (`lib.path = ...`, `test = [...]`); a [`PACKAGE_KEYS`] key of `[package]`, also written
/// `package.build = ...` or `package = { build = ... }`; and a line that starts with a byte
/// order mark, which cargo skips at the start of a file and tidy cannot read past. Tidy does not
/// decode escapes, so a key spelled with one is not seen; writing it so has no purpose but to
/// hide it.
pub(crate) fn check_target_tables(relative: &Path, text: &str) -> Vec<Violation> {
    assert!(is_package_manifest(relative), "only a package's manifest is checked");
    let mut violations = Vec::new();
    // The header the lines are under; empty for the root table.
    let mut table: Vec<String> = Vec::new();
    let lines = text.lines().zip(continuation_lines(text));
    for (line_index, (untrimmed, continues)) in lines.enumerate() {
        let line = untrimmed.trim();
        let line_number = u32::try_from(line_index + 1).expect("manifest has < 2^32 lines");
        let mut report = |message: String| {
            violations.push(Violation::new(relative, line_number, TARGET_RULE, message));
        };
        // A blank line or a comment needs no branch of its own: it starts no header, and the
        // first segment of any key read from a comment keeps its `#`, so it names no table.
        if continues {
            // Inside a value an earlier line opened.
        } else if line.starts_with(BYTE_ORDER_MARK) {
            report(byte_order_mark(relative));
        } else if line.starts_with('[') {
            table = header_segments(line);
            let first = table.first().map_or("", String::as_str);
            if TARGET_TABLES.contains(&first) {
                report(target_table(first));
            }
        } else {
            let key = key_of(line).unwrap_or_default();
            let first = key.first().map_or("", String::as_str);
            if table.is_empty() && TARGET_TABLES.contains(&first) {
                report(target_table(first));
            }
            let mut path = table.clone();
            path.extend(key);
            let value = key_and_value(line).map_or("", |(_key, value)| value);
            for package_key in package_keys(&path, value) {
                report(package_key_message(&package_key));
            }
        }
    }
    violations
}

/// The [`PACKAGE_KEYS`] that a line sets, from the full dotted path of its key (its table's
/// header and the key) and its value: `["package", "build"]`, or `["package"]` with an inline
/// table that holds one.
fn package_keys(path: &[String], value: &str) -> Vec<String> {
    let is_package = path.first().is_some_and(|first| first == "package");
    let named: Vec<String> = match path {
        [_package, key] => vec![key.clone()],
        [_package] => inline_table_keys(value),
        _ => Vec::new(),
    };
    let set = named.into_iter().filter(|key| PACKAGE_KEYS.contains(&key.as_str()));
    if is_package { set.collect() } else { Vec::new() }
}

/// The message for the `[package]` key `key`, one of [`PACKAGE_KEYS`].
fn package_key_message(key: &str) -> String {
    format!(
        "`[package]` key `{key}`: `cargo_package` reads neither it nor the build script or \
         targets it changes, so Bazel would build other code than cargo. Use Cargo's default \
         layout, or extend `bazel/cargo_package.bzl` first (ADR-20261204-1031)"
    )
}

/// The message for the target table `table` in a package manifest.
fn target_table(table: &str) -> String {
    format!(
        "Cargo target table `{table}`: `cargo_package` does not read target tables, so Bazel \
         would build other targets than cargo. Use Cargo's default layout, or extend \
         `bazel/cargo_package.bzl` first (ADR-20261204-1031)"
    )
}

/// Reports what declares a feature in a package manifest: a header or a root-table key whose
/// first segment is `features`, and a key named `optional` at any depth, in a header, a dotted
/// key or an inline table, since cargo makes an optional dependency a feature. No gate builds
/// every feature: `cargo_package` passes rustc none, and the cargo path (`cargo xtask dylint`,
/// clippy, the tests) builds only a crate's default ones, so the code behind a feature would be
/// checked by one gate only, or by none. A line inside an array or
/// inline table that an earlier line opened is read for its keys too, so an `optional` in a
/// multi-line inline table is reported, also after a bracket that the line closes first. A line
/// that starts inside a multi-line string is text and not read, so a known limit is the keys
/// after the string's end on that line, as in `""", optional = true }`.
pub(crate) fn check_features(relative: &Path, text: &str) -> Vec<Violation> {
    assert!(is_package_manifest(relative), "only a package's manifest is checked");
    let mut violations = Vec::new();
    // The header the lines are under; empty for the root table.
    let mut table: Vec<String> = Vec::new();
    let lines = text.lines().zip(open_values(text));
    for (line_index, (untrimmed, open)) in lines.enumerate() {
        let line = untrimmed.trim();
        // The full dotted path of every key the line names, and whether it opens `features`.
        let mut paths: Vec<Vec<String>> = Vec::new();
        let mut opens_features = false;
        if open.string.is_some() {
            // Inside a multi-line string an earlier line opened: text, not keys.
        } else if open.brackets > 0 {
            // Inside arrays or inline tables earlier lines opened: its keys, relative to them.
            // One `{` per open bracket, so that a `]` or `}` that closes an inner one leaves the
            // outer ones open for the keys after it, as in `], optional = true }`.
            let depth = usize::try_from(open.brackets).expect("the depth fits in usize");
            paths = inline_key_paths(&format!("{}{line}", "{".repeat(depth)));
        } else if line.starts_with('[') {
            table = header_segments(line);
            opens_features = table.first().is_some_and(|first| first == "features");
            paths.push(table.clone());
        } else if let Some((key, value)) = key_and_value(line) {
            let mut path = table.clone();
            path.extend(key_segments(key));
            let first = path.first().map_or("", String::as_str);
            opens_features = table.is_empty() && first == "features";
            for inner in inline_key_paths(value) {
                paths.push(path.iter().cloned().chain(inner).collect());
            }
            paths.push(path);
        } else {
            // A blank line or a comment names no key.
        }
        let declares = opens_features
            || paths.iter().any(|path| path.iter().any(|segment| segment == "optional"));
        if declares {
            let line_number = u32::try_from(line_index + 1).expect("manifest has < 2^32 lines");
            let message = "a feature (`[features]` or an `optional` dependency): no gate \
                           builds every feature, since `cargo_package` passes rustc none and \
                           the cargo path builds only a crate's default ones, so the dylint \
                           lints, clippy and the tests would see the code behind it on one \
                           gate only, or on none. Do without it. A crate that needs one, such \
                           as `fabric` with `infiniband` (ADR-0040), needs this rule changed \
                           first, and the code owner decides: an exception narrows it, a \
                           loosening that needs a policy ADR (ADR-0022, point 8), and gates \
                           that build the feature change `bazel/`, a protected path";
            violations.push(Violation::new(relative, line_number, "cargo-feature", message));
        }
    }
    let line_count = text.lines().count();
    let mut previous = 0_u32;
    for violation in &violations {
        assert_eq!(violation.rule, "cargo-feature", "only this rule reports here");
        let line = usize::try_from(violation.line).expect("a line number fits in usize");
        assert!(violation.line > previous, "one report per line, in order");
        assert!(line <= line_count, "the report's line is in the manifest");
        previous = violation.line;
    }
    violations
}

/// For each line of `text`, the values that earlier lines left open at its start: the state
/// that [`continuation_lines`] reduces to a flag.
fn open_values(text: &str) -> Vec<Open> {
    let mut open = Open { brackets: 0, string: None };
    let mut found = Vec::new();
    for line in text.lines() {
        found.push(open);
        let before = open;
        open = assert_lexed(line, before, lex_line(line, before));
    }
    assert_eq!(found.len(), text.lines().count(), "the caller zips the states with the lines");
    found
}

/// The rule that holds a package's `BUILD.bazel` to the one-macro form.
const BUILD_RULE: &str = "build-file-form";

/// The Bazel build files that may hold more than `cargo_package`. Each is protected by
/// `.github/CODEOWNERS`, so the code owner reviews every target they add, skip or change. An
/// entry that ends in `/` covers its directory, which must have no unowned path below it.
pub(crate) const CUSTOM_BUILD_FILES: [&str; 4] =
    ["BUILD.bazel", "bazel/", "lints/BUILD.bazel", "xtask/BUILD.bazel"];

/// The arguments of `cargo_package` that a package's build file may pass. The others,
/// `run_tests`, `test_env` and `test_tags`, can switch tests off.
const BUILD_ARGUMENTS: [&str; 5] =
    ["name", "workspace_deps", "workspace_dev_deps", "data", "test_data"];

/// A token of a Bazel build file: a name, a string literal, or any other character.
#[derive(Debug, PartialEq, Eq)]
enum BuildToken {
    /// An identifier, such as `load` or `name`.
    Name(String),
    /// The content of a string literal.
    Text(String),
    /// Any other character outside whitespace and comments: `(`, `=`, `+`, ...
    Mark(char),
}

/// Where the form fails: the line, and what is there.
type BuildProblem = (u32, String);

/// The tokens of a build file, each with its line.
type BuildTokens = Peekable<IntoIter<(u32, BuildToken)>>;

/// True if `relative` is a Bazel build file (`BUILD.bazel` or `BUILD`) outside
/// [`CUSTOM_BUILD_FILES`]: one that [`check_build_file`] holds to the one-macro form.
pub(crate) fn is_package_build_file(relative: &Path) -> bool {
    let is_build =
        relative.file_name().is_some_and(|name| name == "BUILD.bazel" || name == "BUILD");
    let path = relative.to_string_lossy();
    let is_custom = CUSTOM_BUILD_FILES.iter().any(|custom| {
        if custom.ends_with('/') { path.starts_with(custom) } else { path == *custom }
    });
    is_build && !is_custom
}

/// Checks that a package's build file is a `load` of `cargo_package` and one call of it, with
/// only [`BUILD_ARGUMENTS`], as strings and lists of strings. Comments and a docstring are free.
/// Reports the first place where the file departs from that form, once.
pub(crate) fn check_build_file(relative: &Path, text: &str) -> Vec<Violation> {
    assert!(is_package_build_file(relative), "only a package's build file has the form");
    let problem = build_tokens(text).and_then(read_build_form).err();
    let violations: Vec<Violation> = problem
        .into_iter()
        .map(|(line, found)| {
            let message = format!(
                "`{}`: a package's build file is only `load(\"//bazel:cargo_package.bzl\", \
                 \"cargo_package\")` and one `cargo_package(...)` call, whose arguments are \
                 `name` (a string) and `workspace_deps`, `workspace_dev_deps`, `data` or \
                 `test_data` (lists of strings); found {found}. Then no unprotected build \
                 file can switch a test off. A target that cargo does not derive belongs in \
                 `bazel/cargo_package.bzl` or another protected build file \
                 (ADR-20261204-1031)",
                relative.display()
            );
            Violation::new(relative, line, BUILD_RULE, message)
        })
        .collect();
    assert!(violations.len() <= 1, "the form is reported once, where it first departs");
    violations
}

/// Splits a build file into tokens, without whitespace and comments. A string with a
/// backslash, or one that does not end, is a problem: the form needs neither.
fn build_tokens(text: &str) -> Result<(BuildTokens, u32), BuildProblem> {
    let mut tokens = Vec::new();
    let mut line = 1_u32;
    let mut characters = text.chars().peekable();
    // Each round reads at least one character, so the length bounds the rounds.
    for _ in 0..=text.len() {
        let Some(character) = characters.next() else { break };
        match character {
            '\n' => line += 1,
            '#' => {
                let _comment: String = take_while(&mut characters, |next| next != '\n');
            }
            '"' | '\'' => {
                let start = line;
                let literal = string_literal(character, &mut characters, &mut line);
                let content = literal.ok_or_else(|| {
                    (start, "a string with a backslash, or one that does not end".to_owned())
                })?;
                tokens.push((start, BuildToken::Text(content)));
            }
            _ if character.is_ascii_alphabetic() || character == '_' => {
                let mut name = String::from(character);
                name.push_str(&take_while(&mut characters, |next| {
                    next.is_ascii_alphanumeric() || next == '_'
                }));
                tokens.push((line, BuildToken::Name(name)));
            }
            _ if character.is_whitespace() => {}
            _ => tokens.push((line, BuildToken::Mark(character))),
        }
    }
    assert!(characters.peek().is_none(), "every character was read");
    assert!(tokens.is_sorted_by_key(|(found, _)| *found), "tokens come in line order");
    let end = tokens.last().map_or(1, |(found, _)| *found);
    Ok((tokens.into_iter().peekable(), end))
}

/// Takes the characters that `wanted` accepts, up to the first that it refuses.
fn take_while<F: Fn(char) -> bool>(characters: &mut Peekable<Chars<'_>>, wanted: F) -> String {
    let mut taken = String::new();
    // A `Chars` has at most as many characters left as bytes.
    let limit = characters.size_hint().1.unwrap_or_default();
    for _ in 0..limit {
        let Some(character) = characters.next_if(|next| wanted(*next)) else { break };
        taken.push(character);
    }
    assert!(characters.peek().is_none_or(|next| !wanted(*next)), "taken up to a refusal");
    taken
}

/// The rest of a string literal whose first `quote` was just read: its content, or `None` if it
/// has a backslash or does not end. Counts the newlines of a triple-quoted string into `line`.
fn string_literal(
    quote: char,
    characters: &mut Peekable<Chars<'_>>,
    line: &mut u32,
) -> Option<String> {
    let mut opening = 1_u32;
    for _ in 0..2 {
        if characters.next_if_eq(&quote).is_none() {
            break;
        }
        opening += 1;
    }
    if opening == 2 {
        return Some(String::new());
    }
    assert!(opening == 1 || opening == 3, "a string opens with one quote or three");
    let mut literal = String::new();
    let mut closing = 0_u32;
    for character in characters.by_ref() {
        match character {
            '\\' => return None,
            '\n' if opening == 1 => return None,
            '\n' => *line += 1,
            _ => {}
        }
        closing = if character == quote { closing + 1 } else { 0 };
        if closing == opening {
            // The closing quotes before this one were pushed as content.
            let pushed = literal.len().saturating_sub(usize::try_from(closing - 1).ok()?);
            literal.truncate(pushed);
            return Some(literal);
        }
        literal.push(character);
    }
    None
}

/// Reads a build file's tokens against the form: a docstring, the `load`, and the call.
fn read_build_form((mut tokens, end): (BuildTokens, u32)) -> Result<(), BuildProblem> {
    let _docstring: Option<(u32, BuildToken)> =
        tokens.next_if(|(_, token)| matches!(token, BuildToken::Text(_)));
    let load = [
        BuildToken::Name("load".to_owned()),
        BuildToken::Mark('('),
        BuildToken::Text("//bazel:cargo_package.bzl".to_owned()),
        BuildToken::Mark(','),
        BuildToken::Text("cargo_package".to_owned()),
    ];
    for wanted in &load {
        expect_token(&mut tokens, wanted, end)?;
    }
    let _trailing_comma: Option<(u32, BuildToken)> =
        tokens.next_if(|(_, token)| *token == BuildToken::Mark(','));
    expect_token(&mut tokens, &BuildToken::Mark(')'), end)?;
    expect_token(&mut tokens, &BuildToken::Name("cargo_package".to_owned()), end)?;
    expect_token(&mut tokens, &BuildToken::Mark('('), end)?;
    read_build_arguments(&mut tokens, end)?;
    match tokens.next() {
        Some((line, token)) => Err((line, format!("{} after the call", describe(&token)))),
        None => Ok(()),
    }
}

/// Reads the arguments of the `cargo_package` call, up to and with its `)`.
fn read_build_arguments(tokens: &mut BuildTokens, end: u32) -> Result<(), BuildProblem> {
    let mut seen: Vec<String> = Vec::new();
    // Each round reads one argument that was not seen before, or the `)`.
    for _ in 0..=BUILD_ARGUMENTS.len() {
        let closing = tokens.next_if(|(_, token)| *token == BuildToken::Mark(')'));
        if let Some((line, _)) = closing {
            return named(&seen, line);
        }
        let (line, token) = tokens.next().ok_or((end, "the end of the file".to_owned()))?;
        let BuildToken::Name(key) = token else {
            return Err((line, format!("{} where an argument belongs", describe(&token))));
        };
        if !BUILD_ARGUMENTS.contains(&key.as_str()) || seen.contains(&key) {
            return Err((line, format!("the argument `{key}`, which is not allowed here")));
        }
        expect_token(tokens, &BuildToken::Mark('='), end)?;
        if key == "name" {
            read_string(tokens, end)?;
        } else {
            read_string_list(tokens, end)?;
        }
        seen.push(key);
        if tokens.next_if(|(_, next)| *next == BuildToken::Mark(',')).is_none() {
            expect_token(tokens, &BuildToken::Mark(')'), end)?;
            return named(&seen, line);
        }
    }
    Err((end, "more arguments than `cargo_package` takes".to_owned()))
}

/// Accepts the arguments `seen` if `name` is one of them; `line` is the call's last.
fn named(seen: &[String], line: u32) -> Result<(), BuildProblem> {
    assert!(seen.len() <= BUILD_ARGUMENTS.len(), "each argument is seen at most once");
    assert!(line >= 1, "lines count from one");
    if seen.iter().any(|key| key == "name") {
        Ok(())
    } else {
        Err((line, "a `cargo_package` call without `name`".to_owned()))
    }
}

/// Reads one string literal.
fn read_string(tokens: &mut BuildTokens, end: u32) -> Result<(), BuildProblem> {
    match tokens.next() {
        Some((_, BuildToken::Text(_))) => Ok(()),
        Some((line, token)) => Err((line, format!("{} where a string belongs", describe(&token)))),
        None => Err((end, "the end of the file where a string belongs".to_owned())),
    }
}

/// Reads a list of string literals, `[` to `]`, with an optional trailing comma: a `]` closes
/// it anywhere, a string belongs after the `[` or a `,`, and a `,` after a string.
fn read_string_list(tokens: &mut BuildTokens, end: u32) -> Result<(), BuildProblem> {
    assert!(end >= 1, "lines count from one");
    expect_token(tokens, &BuildToken::Mark('['), end)?;
    // What a message names as belonging next: `]` after a string, though a `,` belongs there
    // too, else a string.
    let wanted = |after_string: bool| {
        if after_string { describe(&BuildToken::Mark(']')) } else { "a string".to_owned() }
    };
    let mut after_string = false;
    for (line, token) in tokens.by_ref() {
        match token {
            BuildToken::Mark(']') => return Ok(()),
            BuildToken::Text(_) if !after_string => {}
            BuildToken::Mark(',') if after_string => {}
            BuildToken::Name(_) | BuildToken::Text(_) | BuildToken::Mark(_) => {
                assert!(line <= end, "no token lies after the last token's line");
                return Err((
                    line,
                    format!("{} where {} belongs", describe(&token), wanted(after_string)),
                ));
            }
        }
        after_string = matches!(token, BuildToken::Text(_));
    }
    Err((end, format!("the end of the file where {} belongs", wanted(after_string))))
}

/// Takes the next token if it is `wanted`, else reports what is there instead.
fn expect_token(
    tokens: &mut BuildTokens,
    wanted: &BuildToken,
    end: u32,
) -> Result<(), BuildProblem> {
    match tokens.next() {
        Some((_, token)) if token == *wanted => Ok(()),
        Some((line, token)) => {
            Err((line, format!("{} where {} belongs", describe(&token), describe(wanted))))
        }
        None => Err((end, format!("the end of the file where {} belongs", describe(wanted)))),
    }
}

/// A token as a message quotes it; a long string is cut after 40 characters.
fn describe(token: &BuildToken) -> String {
    match token {
        BuildToken::Name(name) => format!("`{name}`"),
        BuildToken::Text(text) if text.chars().count() > 40 => {
            format!("the string \"{}...\"", text.chars().take(40).collect::<String>())
        }
        BuildToken::Text(text) => format!("the string \"{text}\""),
        BuildToken::Mark(mark) => format!("`{mark}`"),
    }
}

#[cfg(test)]
mod tests {
    use std::panic;
    use std::path::Path;

    use super::{
        Section, app_crates, check_build_file, check_manifest, check_target_tables,
        check_workspace_manifest, enforced_lints, header_segments, inline_key_paths,
        inline_table_keys, is_package_build_file, is_package_manifest, key_segments, package_name,
        section_of, workspace_crates,
    };
    use crate::tidy::scratch::Scratch;

    /// What [`lines`] returns for a manifest that the rule passes.
    const NONE: [u32; 0] = [];

    /// The line numbers that the rule reports in a crate manifest. `base` and `kernels` are
    /// the workspace crates, and `taskui` is the app.
    fn lines(manifest: &str) -> Vec<u32> {
        let workspace = ["base".to_owned(), "kernels".to_owned()];
        let apps = ["taskui".to_owned()];
        let path = Path::new("crates/a/Cargo.toml");
        let violations = check_manifest(path, manifest, &workspace, &apps);
        assert!(violations.iter().all(|violation| violation.rule == "runtime-dependency"));
        violations.iter().map(|violation| violation.line).collect()
    }

    // Goal: only libm and workspace crates may be runtime dependencies; a dev-dependency that is
    // no tooling crate is not reported. A crate that merely looks like a workspace crate
    // (`base-extra`) is rejected.
    #[test]
    fn runtime_dependency_rule_fires() {
        let manifest = "[package]\nname = \"x\"\n\n[dependencies]\nlibm.workspace = true\n\
                        base = { path = \"../base\" }\nserde = \"1\"\nbase-extra = \"1\"\n\n\
                        [dev-dependencies]\nproptest = \"1\"\n";
        assert_eq!(lines(manifest), [7, 8]);
    }

    // Goal: build-dependencies and target-specific dependencies count as runtime, and a
    // comment after the header does not hide the section.
    #[test]
    fn build_and_target_dependencies_are_runtime() {
        let manifest =
            "[build-dependencies]\ncc = \"1\"\n[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n";
        assert_eq!(lines(manifest), [2, 4]);
        assert_eq!(
            lines("[target.x86_64-unknown-linux-gnu.build-dependencies]\ncc = \"1\"\n"),
            [2]
        );
        assert_eq!(lines("[dependencies] # the runtime ones\nserde = \"1\"\n"), [2]);
        assert_eq!(lines("[ dependencies ]\nserde = \"1\"\n"), [2]);
    }

    // Goal: a dependency written as its own table is recognised in every form: plain, build
    // and target-specific, with or without quotes. A dev-dependency that is no tooling crate
    // is not reported.
    #[test]
    fn dependency_tables_are_recognised() {
        assert_eq!(lines("[dependencies.serde]\nversion = \"1\"\n"), [1]);
        assert_eq!(lines("[build-dependencies.cc]\nversion = \"1\"\n"), [1]);
        assert_eq!(lines("[target.'cfg(unix)'.dependencies.libc]\nversion = \"0.2\"\n"), [1]);
        assert_eq!(lines("[target.\"cfg(a.b)\".build-dependencies.cc]\nversion = \"1\"\n"), [1]);
        assert_eq!(lines("[dependencies.\"serde\"]\nversion = \"1\"\n"), [1]);
        assert_eq!(lines("[dependencies.libm]\nworkspace = true\n"), NONE);
        assert_eq!(lines("[dependencies.kernels]\npath = \"../kernels\"\n"), NONE);
        assert_eq!(lines("[dev-dependencies.proptest]\nversion = \"1\"\n"), NONE);
        assert_eq!(lines("[target.'cfg(unix)'.dev-dependencies.a]\nversion = \"1\"\n"), NONE);
    }

    // Goal: a dependency table written as a dotted key is read like one under its own header,
    // in the root table, under `[target]` or `[target.<x>]`, for runtime, build and dev
    // dependencies: a disallowed or tooling crate, a rename, and a whole table written as one
    // inline table, alone or inside a larger one, are reported, as are the lines that continue
    // such a value. An `=` inside a quoted key segment does not end the key. Allowed
    // dependencies and other dotted keys are not.
    #[test]
    fn dotted_dependency_tables_are_read() {
        assert_eq!(lines("dependencies.serde = \"1\"\n"), [1]);
        assert_eq!(lines("build-dependencies.cc = \"1\"\n"), [1]);
        assert_eq!(lines("[target.'cfg(unix)']\ndependencies.libc = \"0.2\"\n"), [2]);
        assert_eq!(lines("target.'cfg(unix)'.dependencies.libc = \"0.2\"\n"), [1]);
        assert_eq!(lines("[target]\n'cfg(unix)'.dependencies.libc = \"0.2\"\n"), [2]);
        assert_eq!(lines("dependencies.libm.package = \"serde\"\n"), [1]);
        assert_eq!(lines("dependencies.libm = { package = \"serde\" }\n"), [1]);
        assert_eq!(lines("dependencies = { serde = \"1\" }\n"), [1]);
        let spanning = "dependencies.serde = { version = \"1\", features = [\n  \"a\",\n] }\n";
        assert_eq!(lines(spanning), [1, 2, 3]);
        assert_eq!(lines("dev-dependencies.syn = \"2\"\n"), [1]);
        assert_eq!(lines("[target.'cfg(unix)']\ndev-dependencies.syn = \"2\"\n"), [2]);
        assert_eq!(lines("dev-dependencies.helper.package = 'syn'\n"), [1]);
        assert_eq!(lines("dev-dependencies = { syn = \"2\" }\n"), [1]);
        let dev_spanning =
            "dev-dependencies.a = { features = [\n  \"x\",\n], package = \"syn\" }\n";
        assert_eq!(lines(dev_spanning), [3]);
        let allowed =
            "dependencies.libm.workspace = true\ndependencies.kernels = { path = \"x\" }\n";
        assert_eq!(lines(allowed), NONE);
        assert_eq!(lines("dev-dependencies.proptest = \"1\"\n"), NONE);
        assert_eq!(
            lines("package.name = \"x\"\n[package]\ndescription = \"\"\"\nx\n\"\"\"\n"),
            NONE
        );
        let linux = "target.'cfg(target_os = \"linux\")'";
        assert_eq!(lines(&format!("{linux}.dependencies.serde = \"1\"\n")), [1], "= in a key");
        let under_target = "[target]\n'cfg(target_os = \"linux\")'.dependencies.serde = \"1\"\n";
        assert_eq!(lines(under_target), [2], "= in a key under [target]");
        let dev_under_target = under_target.replace("dependencies.serde", "dev-dependencies.syn");
        assert_eq!(lines(&dev_under_target), [2], "= in a dev key under [target]");
        assert_eq!(lines(&format!("{linux}.dev-dependencies.syn = \"2\"\n")), [1]);
        assert_eq!(lines(&format!("{linux}.dependencies = {{ serde = \"1\" }}\n")), [1]);
        let nested = "target.'cfg(unix)' = { dependencies = { serde = \"1\" } }\n";
        assert_eq!(lines(nested), [1], "a dependency table inside a larger inline table");
        let dev_nested = "target.'cfg(unix)' = { dev-dependencies = { syn = \"2\" } }\n";
        assert_eq!(lines(dev_nested), [1]);
        assert_eq!(lines("package.metadata = { a = \"x = y\" }\n"), NONE);
        let escaped = "target.\"cfg(target_os = \\\"linux\\\")\".dependencies.serde = \"1\"\n";
        assert_eq!(lines(escaped), [1], "an escaped quote in a basic string key");
        let deep = "target = { 'cfg(unix)' = { dependencies = { serde = \"1\" } } }\n";
        let found = check_manifest(Path::new("crates/a/Cargo.toml"), deep, &[], &[]);
        assert_eq!(found.len(), 1, "a dependency table two inline tables deep");
        let named = found.first().map_or("", |violation| violation.message.as_str());
        assert!(named.contains("`[target.\"cfg(unix)\".dependencies]`"), "{named}");
        let quiet = "package.metadata = { a = { b = 1 }, c = [{ d = \"dependencies\" }] }\n";
        assert_eq!(lines(quiet), NONE, "no key of the inline table is a dependency table");
        let message =
            check_manifest(Path::new("crates/a/Cargo.toml"), "dependencies = {}\n", &[], &[]);
        assert!(message[0].message.starts_with("the dependency table `dependencies` is written"));
        // A key segment that is empty or not a bare key keeps its quotes in the line that is
        // read as under the table's header.
        assert_eq!(lines("dev-dependencies. = \"1\"\n"), NONE, "an empty name is no tooling");
        assert_eq!(lines("dev-dependencies.\"[x]\" = \"1\"\n"), NONE);
        assert_eq!(lines("dev-dependencies.\"syn\" = \"2\"\n"), [1], "a quoted tooling crate");
        assert_eq!(lines("dependencies. = \"1\"\n"), [1], "an empty name is not `libm`");
        assert_eq!(lines("[features]\ndependencies = [\"serde\"]\n"), NONE, "a feature's list");
        let in_features = "features = { dependencies = [\"serde\"] }\n";
        assert_eq!(lines(in_features), NONE, "a feature's list inside an inline table");
        assert_eq!(lines("[package.metadata]\nx = { dependencies = 1 }\n"), NONE);
    }

    // Goal: a dotted key built from segments reads back as the same segments, whatever they
    // hold, so the line rebuilt from it says what the manifest says.
    #[test]
    fn dotted_keys_read_back() {
        let key = |segments: &[&str]| -> String {
            let owned: Vec<String> = segments.iter().map(|segment| (*segment).to_owned()).collect();
            super::dotted_key(&owned)
        };
        assert_eq!(
            key(&["target", "cfg(unix)", "dependencies"]),
            "target.\"cfg(unix)\".dependencies"
        );
        assert_eq!(key(&[""]), "\"\"");
        assert_eq!(key(&["a.b", "[x]"]), "\"a.b\".\"[x]\"");
        assert_eq!(key(&["cfg(target_os = \"linux\")"]), "'cfg(target_os = \"linux\")'");
        assert_eq!(key(&["a\"b'"]), "\"a\"'\"'\"b\"\"'\"");
    }

    // Goal: in the workspace manifest, a rename in `[workspace.dependencies]` written as a
    // dotted key is reported, in the root table and under `[workspace]`; names are still not
    // restricted, and a dotted key outside `workspace` is not read.
    #[test]
    fn dotted_workspace_renames_are_reported() {
        let lines = |manifest: &str| -> Vec<u32> {
            let violations = check_workspace_manifest(Path::new("Cargo.toml"), manifest);
            violations.iter().map(|violation| violation.line).collect()
        };
        assert_eq!(lines("workspace.dependencies.libm = { package = \"serde\" }\n"), [1]);
        assert_eq!(lines("[workspace]\ndependencies.libm.package = \"serde\"\n"), [2]);
        assert_eq!(lines("[workspace]\ndependencies.serde = \"1\"\n"), NONE);
        assert_eq!(lines("dependencies.libm = { package = \"serde\" }\n"), NONE);
    }
    // Goal: a rename is reported in every spelling, because the key then says nothing about
    // the crate that is linked. A dev-dependency renamed to a crate that is no tooling crate,
    // and other keys, are not affected.
    #[test]
    fn renamed_dependencies_are_reported() {
        assert_eq!(lines("[dependencies]\nlibm = { package = \"serde\", version = \"1\" }\n"), [2]);
        assert_eq!(lines("[dependencies]\nlibm = { version = \"1\", package = \"serde\" }\n"), [2]);
        assert_eq!(lines("[dependencies]\nlibm = {package=\"serde\"}\n"), [2]);
        assert_eq!(lines("[dependencies]\nlibm = { \"package\" = \"serde\" }\n"), [2]);
        assert_eq!(lines("[dependencies]\nlibm.package = \"serde\"\n"), [2]);
        assert_eq!(lines("[dependencies.libm]\npackage = \"serde\"\nversion = \"1\"\n"), [2]);
        assert_eq!(lines("[build-dependencies.base]\n\"package\" = \"cc\"\n"), [2]);
        assert_eq!(lines("[dependencies]\nserde = { package = \"libm\" }\n"), [2, 2]);
        assert_eq!(lines("[dev-dependencies]\nlibm = { package = \"serde\" }\n"), NONE);
        assert_eq!(
            lines("[dependencies]\nlibm = { version = \"1\", features = [\"arch\"] }\n"),
            NONE
        );
        assert_eq!(lines("[package]\npackage = \"x\"\n"), NONE);
    }

    // Goal: a line that is not `name = ...` inside a dependency table is reported instead of
    // skipped, so that a dependency cannot hide in an unusual layout.
    #[test]
    fn unreadable_dependency_lines_are_reported() {
        let manifest = "[dependencies]\nlibm = { version = \"1\", features = [\n  \"arch\",\n] }\n";
        assert_eq!(lines(manifest), [3, 4]);
        assert_eq!(lines("[dependencies]\n\n# only libm\nlibm.workspace = true\n"), NONE);
    }

    // Goal: each message names the dependency, says what to do and cites the ADR.
    #[test]
    fn messages_name_the_dependency_and_the_fix() {
        let manifest = "[dependencies]\nserde = \"1\"\nlibm = { package = \"cc\" }\n\"arch\",\n";
        let violations = check_manifest(Path::new("crates/a/Cargo.toml"), manifest, &[], &[]);
        let messages: Vec<&str> =
            violations.iter().map(|violation| violation.message.as_str()).collect();
        assert_eq!(messages.len(), 3, "a disallowed crate, a rename and an unreadable line");
        assert!(messages[0].starts_with("runtime dependency `serde`; the only runtime dependency"));
        assert!(messages[1].starts_with("dependency `libm` is renamed with `package = \"...\"`;"));
        assert!(messages[2].starts_with("cannot read `\"arch\",` as `name = ...`; write each"));
        assert!(messages.iter().all(|message| message.ends_with("(ADR-0001)")), "the reason");
    }

    // Goal: a tooling crate is reported as a dev-dependency in each of these forms: a table
    // line, a dotted or inherited key, its own table, a target table, and a rename to it in a
    // basic or literal string, single- or triple-quoted, also inside a value that spans lines.
    // A name or a `package` value that tidy cannot read, with an escape or in a string that
    // spans lines, is reported as unreadable. Other dev-dependencies, comments and other tables
    // are not reported.
    #[test]
    fn tooling_dev_dependencies_are_reported() {
        assert_eq!(lines("[dev-dependencies]\nproptest = \"1\"\nsyn = \"2\"\n"), [3]);
        assert_eq!(lines("[dev-dependencies]\nrustix.workspace = true\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\n'quote' = { version = \"1\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies.proc-macro2]\nversion = \"1\"\n"), [1]);
        assert_eq!(lines("[target.'cfg(unix)'.dev-dependencies]\nlibc = \"0.2\"\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nxtask = { path = \"../../xtask\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nbase = { package = \"rsa\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nbase.package = \"sha2\"\n"), [2]);
        assert_eq!(lines("[dev-dependencies.a]\npackage = \"agent-token\"\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper = { package = 'syn' }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper.package = 'syn'\n"), [2]);
        assert_eq!(lines("[dev-dependencies.h]\npackage = 'syn'\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper = { package = \"\"\"syn\"\"\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper = { package = '''syn''' }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper = { package = \"\"\"\nsyn\"\"\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper = { package = \"s\\u0079n\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\n\"s\\u0079n\" = \"2\"\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\nhelper = { package = 'proptest' }\n"), NONE);
        let spanning = "[dev-dependencies]\na = { features = [\n  \"x\",\n], package = \"syn\" }\n";
        assert_eq!(lines(spanning), [4]);
        assert_eq!(lines("[dev-dependencies]\n# syn = \"2\"\nkernels.workspace = true\n"), NONE);
        assert_eq!(lines("[package]\nname = \"syn\"\n[features]\nsyn = []\n"), NONE);
        let manifest = "[dev-dependencies]\nsyn = \"2\"\n";
        let violations = check_manifest(Path::new("crates/a/Cargo.toml"), manifest, &[], &[]);
        assert!(violations[0].message.starts_with("dev-dependency `syn` is a tooling crate"));
        assert!(violations[0].message.ends_with("(ADR-0001)"), "the message cites the ADR");
    }

    // Goal: an app is reported as a dev-dependency, as a normal dependency already is, in a
    // table line, its own table, a dotted key, a target table and a rename to it; a crate that
    // merely looks like an app (`taskui-extra`) is not. The message names the app and the ADR.
    #[test]
    fn app_dev_dependencies_are_reported() {
        let path = "{ path = \"../../apps/taskui\" }";
        assert_eq!(lines(&format!("[dev-dependencies]\ntaskui = {path}\n")), [2]);
        assert_eq!(lines(&format!("[dependencies]\ntaskui = {path}\n")), [2]);
        assert_eq!(lines("[dev-dependencies.taskui]\npath = \"../../apps/taskui\"\n"), [1]);
        assert_eq!(lines("dev-dependencies.taskui.path = \"../../apps/taskui\"\n"), [1]);
        assert_eq!(
            lines(&format!("[target.'cfg(unix)'.dev-dependencies]\ntaskui = {path}\n")),
            [2]
        );
        assert_eq!(lines("[dev-dependencies]\nview = { package = \"taskui\" }\n"), [2]);
        assert_eq!(lines("[dev-dependencies.view]\npackage = 'taskui'\n"), [2]);
        assert_eq!(lines("[dev-dependencies]\ntaskui-extra = \"1\"\n"), NONE);
        let manifest = format!("[dev-dependencies]\ntaskui = {path}\n");
        let apps = ["taskui".to_owned()];
        let violations = check_manifest(Path::new("crates/a/Cargo.toml"), &manifest, &[], &apps);
        assert_eq!(violations.len(), 1, "the app is reported once: {violations:?}");
        assert!(violations[0].message.starts_with("dev-dependency `taskui` is an app"));
        assert!(violations[0].message.ends_with("(ADR-20261201-2115, ADR-0001)"), "the ADRs");
        let unlisted = check_manifest(Path::new("crates/a/Cargo.toml"), &manifest, &[], &[]);
        assert!(unlisted.is_empty(), "only the apps passed in are apps: {unlisted:?}");
    }

    // Goal: the apps are the package names of the directories under `apps/` that hold a
    // manifest, sorted; a file there, such as `apps/deny.toml`, and a hidden directory without a
    // manifest are no app. A manifest that names no package, or an empty one, and a manifest in
    // a hidden directory are each an error that names the file. A tree without `apps/` has no
    // apps.
    #[test]
    fn app_crates_are_the_apps_packages() {
        let empty = Scratch::new("app-crates-none");
        let none = app_crates(empty.root()).expect("a tree without apps/ reads");
        assert!(none.is_empty(), "a tree without apps/ has no apps: {none:?}");
        let names = app_crates(&crate::workspace_root()).expect("the apps are readable");
        assert!(names.is_sorted(), "names are sorted");
        assert!(names.iter().any(|name| name == "taskui"), "taskui is an app: {names:?}");
        assert!(!names.iter().any(|name| name.contains("deny")), "a file is no app: {names:?}");
        let scratch = Scratch::new("app-crates");
        scratch.write("apps/b/Cargo.toml", "[package]\nname = \"b-view\"\n");
        scratch.write("apps/a/Cargo.toml", "[package]\nname = \"a-view\"\n");
        scratch.write("apps/deny.toml", "[graph]\n");
        scratch.write("apps/.cache/notes.txt", "not an app\n");
        let read = app_crates(scratch.root()).expect("the scratch apps are readable");
        assert_eq!(read, ["a-view", "b-view"], "the package names, not the directories");
        let hidden = Scratch::new("app-crates-hidden");
        hidden.write("apps/a/Cargo.toml", "[package]\nname = \"a-view\"\n");
        hidden.write("apps/.hidden/Cargo.toml", "[package]\nname = \"hidden\"\n");
        let refused = app_crates(hidden.root()).expect_err("a hidden app is an error");
        let skipped = "apps/.hidden/Cargo.toml: an app in a hidden directory, which `just deny`";
        assert!(refused.to_string().contains(skipped), "the error names the file: {refused}");
        assert!(refused.to_string().contains("rename the directory"), "the fix: {refused}");
        scratch.write("apps/c/Cargo.toml", "[package]\nversion = \"1\"\n");
        let error = app_crates(scratch.root()).expect_err("an app without a name is an error");
        let named = "apps/c/Cargo.toml: no `name` in its `[package]` table that tidy can read";
        assert!(error.to_string().contains(named), "the error names the file: {error}");
        scratch.write("apps/c/Cargo.toml", "[package]\nname = \"\"\n");
        let unnamed = app_crates(scratch.root()).expect_err("an empty name is an error");
        assert!(unnamed.to_string().contains(named), "the error names the file: {unnamed}");
    }

    // Goal: the package name is the `[package]` table's `name`, whatever comes before it and
    // however it is spaced or quoted: not a `[lib]` or `[[bin]]` table's `name` above it, nor a
    // `name` key in another table, nor a line inside a multi-line string, nor a comment. A
    // `package.name` key before any header counts. A name that tidy cannot read, in an inline
    // table or with an escape, is none.
    #[test]
    fn the_package_name_is_the_package_tables() {
        let lib_first = "[lib]\nname = \"taskui_core\"\n[package]\nname = \"taskui\"\n";
        assert_eq!(package_name(lib_first), Some("taskui"), "not the [lib] table's name");
        let unspaced = "[package]\nname=\"taskui\"\n[[bin]]\nname = \"other\"\n";
        assert_eq!(package_name(unspaced), Some("taskui"), "an unspaced name");
        let bin_first = "[[bin]]\nname = \"other\"\n[package]\n  name = 'taskui' # c\n";
        assert_eq!(package_name(bin_first), Some("taskui"), "a literal string, indented");
        assert_eq!(package_name("package.name = \"taskui\"\n"), Some("taskui"), "a dotted key");
        let quoted = "[\"package\"]\n\"name\" = \"taskui\"\n";
        assert_eq!(package_name(quoted), Some("taskui"), "quoted keys");
        let inside = "[package]\ndescription = \"\"\"\nname = \"x\"\n\"\"\"\nname = \"taskui\"\n";
        assert_eq!(package_name(inside), Some("taskui"), "not a line inside a string");
        assert_eq!(package_name("[package]\n# name = \"x\"\n"), None, "not a comment");
        assert_eq!(package_name("[lib]\nname = \"x\"\n"), None, "no [package] table");
        assert_eq!(package_name("[package.metadata]\nname = \"x\"\n"), None, "another table");
        assert_eq!(package_name("package = { name = \"x\" }\n"), None, "an inline table");
        assert_eq!(package_name("[package]\nname = \"a\\u0062\"\n"), None, "an escape");
    }

    // Goal: a line is read for a dev-dependency only where it can name one. A comment is not,
    // even one with a rename; a line that continues a value outside the dependency tables is
    // not, though it holds a rename or spells a dotted dev-dependency key; a key line after a
    // dotted one is read as a key of its own. In the table, a line that continues a value is
    // read for renames only, not as a key, and is no header though it starts with `[`. A whole
    // table written inline under a header is named with the header's key.
    #[test]
    fn dev_dependencies_are_read_only_where_a_line_can_name_one() {
        assert_eq!(lines("[dev-dependencies]\n# a = { package = \"syn\" }\n"), NONE);
        let inline = "[target.unix]\ndev-dependencies = { syn = \"2\" }\n";
        let violations = check_manifest(Path::new("crates/a/Cargo.toml"), inline, &[], &[]);
        assert_eq!(violations.len(), 1, "the inline table is reported once: {violations:?}");
        let named = "the dependency table `target.unix.dev-dependencies` is written as one inline";
        assert!(violations[0].message.starts_with(named), "{}", violations[0].message);
        assert_eq!(lines("[features]\nx = [\n  \"a\", { package = \"syn\" },\n]\n"), NONE);
        assert_eq!(lines("a = \"\"\"\ndev-dependencies.syn = \"2\"\n\"\"\"\n"), NONE);
        assert_eq!(lines("dev-dependencies.a = \"1\"\ndev-dependencies.syn = \"2\"\n"), [2]);
        let nested = "[dev-dependencies]\na = { features = [\n  [\"x\"],\n], package = \"syn\" }\n";
        assert_eq!(lines(nested), [4]);
        let key_like = concat!(
            "[dev-dependencies]\n",
            "a = { version = \"1\", features = [\"\"\"\nsyn = \"2\"\n\"\"\"] }\n"
        );
        assert_eq!(lines(key_like), NONE, "a line inside a string is no key");
    }

    // Goal: the tooling table holds every crate of cargo-deny's allow-list but `libm`, so a
    // crate that a later ADR allows for tooling cannot be a nami crate's dev-dependency unseen;
    // besides those it holds only xtask's own packages. An allow entry in another form fails
    // the test rather than being skipped. It assumes that every allowed crate but `libm` is
    // tooling: when crates that ADR-0001 allows as dev-dependencies (such as `proptest`)
    // reach `deny.toml`, this test and the table must learn to tell them apart.
    #[test]
    fn tooling_crates_match_the_deny_allow_list() {
        let deny = super::fs::read_to_string(crate::workspace_root().join("deny.toml"))
            .expect("deny.toml is readable");
        let bans = deny.split("\n[bans]\n").nth(1).expect("deny.toml has a [bans] table");
        let after = bans.split("\nallow = [\n").nth(1).expect("[bans] has an allow list");
        let list = after.split("\n]").next().expect("the allow list ends");
        let trimmed = list.lines().map(str::trim);
        let entries = trimmed.filter(|line| !line.is_empty() && !line.starts_with('#'));
        let allowed: Vec<&str> = entries
            .map(|line| {
                let name = line.strip_prefix('"').and_then(|rest| rest.strip_suffix("\","));
                name.unwrap_or_else(|| {
                    panic!(
                        "cannot read the allow entry `{line}`; write it as a plain `\"name\",`, \
                         or teach this test its form"
                    )
                })
            })
            .collect();
        assert!(allowed.contains(&"libm"), "the allow list was read, and holds libm");
        assert!(allowed.len() > 1, "the allow list holds tooling crates besides libm");
        for crate_name in allowed.iter().filter(|name| **name != "libm") {
            assert!(super::TOOLING_CRATES.contains(crate_name), "{crate_name} is tooling");
        }
        for crate_name in super::TOOLING_CRATES {
            let own = ["xtask", "agent-token"].contains(&crate_name);
            assert!(own || allowed.contains(&crate_name), "{crate_name} is in deny.toml");
        }
    }

    // Goal: in the workspace manifest, a rename in `[workspace.dependencies]` is reported, in
    // the inline and in the table form. Names are not restricted there, and other tables are
    // not read.
    #[test]
    fn workspace_renames_are_reported() {
        let lines = |manifest: &str| -> Vec<u32> {
            let violations = check_workspace_manifest(Path::new("Cargo.toml"), manifest);
            violations.iter().map(|violation| violation.line).collect()
        };
        let good = "[workspace.dependencies]\nlibm = { version = \"=0.2.16\" }\nproptest = \"1\"\n";
        assert_eq!(lines(good), NONE);
        assert_eq!(lines("[workspace.dependencies]\nlibm = { package = \"serde\" }\n"), [2]);
        assert_eq!(lines("[workspace.dependencies.libm]\npackage = \"serde\"\n"), [2]);
        assert_eq!(lines("[workspace.package]\npackage = \"x\"\n"), NONE);
        assert_eq!(lines("[workspace.metadata.x]\nlibm = { package = \"serde\" }\n"), NONE);
        assert_eq!(lines("[dependencies]\nlibm = { package = \"serde\" }\n"), NONE);
    }

    // Goal: a `[patch]` or `[replace]` in the workspace manifest is reported in every spelling,
    // path and git alike, because cargo deny does not see a path override. Keys of the same
    // name inside other tables are not overrides.
    #[test]
    fn dependency_overrides_are_reported() {
        let lines = |manifest: &str| -> Vec<u32> {
            let violations = check_workspace_manifest(Path::new("Cargo.toml"), manifest);
            assert!(violations.iter().all(|violation| violation.rule == "dependency-override"));
            violations.iter().map(|violation| violation.line).collect()
        };
        assert_eq!(lines("[patch.crates-io]\nlibm = { path = \"../libm\" }\n"), [1]);
        assert_eq!(lines("[patch.'https://github.com/a/b']\nlibm = { git = \"x\" }\n"), [1]);
        assert_eq!(lines("[patch.crates-io.libm]\npath = \"../libm\"\n"), [1]);
        assert_eq!(lines("[replace]\n\"libm:0.2.16\" = { path = \"../libm\" }\n"), [1]);
        assert_eq!(lines("[ \"patch\" . crates-io ] # fork\nlibm = { path = \"x\" }\n"), [1]);
        assert_eq!(lines("patch.crates-io.libm = { path = \"x\" }\n[workspace]\n"), [1]);
        assert_eq!(lines("replace = { \"libm:0.2.16\" = { path = \"x\" } }\n"), [1]);
        assert_eq!(lines("# [patch.crates-io]\n[workspace]\nmembers = []\n"), NONE);
        assert_eq!(lines("[workspace.metadata.patch]\npatch = 1\nreplace = 2\n"), NONE);
        assert_eq!(lines("[workspace]\npatch.crates-io.libm = { path = \"x\" }\n"), NONE);
        // Escapes are not decoded, so an escaped top-level key is reported: it could spell
        // `patch`. An escape below the top level cannot.
        assert_eq!(lines("[\"p\\u0061tch\".crates-io]\nlibm = { path = \"x\" }\n"), [1]);
        assert_eq!(lines("\"p\\u0061tch\".crates-io.libm = { path = \"x\" }\n"), [1]);
        assert_eq!(lines("\"r\\u0065place\" = { \"libm:0.2.16\" = { path = \"x\" } }\n"), [1]);
        assert_eq!(lines("[workspace]\n\"p\\u0061tch\" = 1\n"), NONE);
        assert_eq!(lines("[workspace.metadata.\"a\\u0062\"]\n"), NONE);
        let message_of = |manifest: &str| -> String {
            let violations = check_workspace_manifest(Path::new("Cargo.toml"), manifest);
            violations.first().map_or(String::new(), |violation| violation.message.clone())
        };
        let escape = message_of("[\"p\\u0061tch\"]\n");
        assert!(escape.starts_with("cannot read the top-level key `p\\u0061tch`"), "{escape}");
        assert!(escape.ends_with("(ADR-0001)"), "the message cites the reason");
        let replace = message_of("[replace]\n");
        assert!(replace.starts_with("`[replace]` in the workspace manifest swaps"), "{replace}");
        assert!(replace.ends_with("(ADR-0001)"), "the message cites the reason");
    }

    // Goal: a top-level `patch`, `source`, `paths` or `include` in a cargo configuration file
    // is reported in every spelling, because neither the manifests nor cargo deny show it. Keys
    // of the same name inside other tables, and cargo's other settings, are not overrides.
    #[test]
    fn cargo_config_overrides_are_reported() {
        let config = Path::new(".cargo/config.toml");
        let lines = |text: &str| -> Vec<u32> {
            let violations = super::check_cargo_config(config, text);
            assert!(violations.iter().all(|violation| violation.rule == "cargo-config-override"));
            violations.iter().map(|violation| violation.line).collect()
        };
        assert_eq!(lines("[patch.crates-io]\nlibm = { path = \"../libm\" }\n"), [1]);
        assert_eq!(lines("[alias]\nx = \"run\"\n[patch.'https://a/b']\nlibm = {}\n"), [3]);
        assert_eq!(lines("[ \"patch\" . crates-io ] # fork\nlibm = { path = \"x\" }\n"), [1]);
        assert_eq!(lines("patch.crates-io.libm = { path = \"x\" }\n[alias]\n"), [1]);
        assert_eq!(lines("patch = { crates-io = { libm = { path = \"x\" } } }\n"), [1]);
        assert_eq!(lines("paths = [\"../libm\"]\n[alias]\nx = \"run\"\n"), [1]);
        assert_eq!(lines("[source.crates-io]\nreplace-with = \"v\"\n[source.v]\n"), [1, 3]);
        assert_eq!(lines("include = [\"other.toml\"]\n[alias]\n"), [1]);
        assert_eq!(lines("\u{feff}paths = [\"../libm\"]\n"), [1], "after a byte order mark");
        assert_eq!(lines("\u{feff}[patch.crates-io]\n"), [1], "after a byte order mark");
        assert_eq!(lines("# paths = [\"../libm\"]\n# [patch.crates-io]\n"), NONE);
        assert_eq!(lines("[env]\npaths = \"x\"\npatch = \"y\"\ninclude = 1\n"), NONE);
        assert_eq!(lines("[alias]\nxtask = \"run --locked\"\n[build]\njobs = 1\n"), NONE);
        assert_eq!(lines("[target.x86_64-unknown-linux-gnu]\nrustflags = [\"-C\"]\n"), NONE);
        // Escapes are not decoded, so an escaped top-level key is reported: it could spell
        // any of the four. An escape below the top level cannot.
        assert_eq!(lines("[\"p\\u0061tch\".crates-io]\nlibm = { path = \"x\" }\n"), [1]);
        assert_eq!(lines("\"p\\u0061ths\" = [\"../libm\"]\n"), [1]);
        assert_eq!(lines("[env]\n\"p\\u0061ths\" = 1\n"), NONE);
        let message_of = |text: &str| -> String {
            let violations = super::check_cargo_config(config, text);
            violations.first().map_or(String::new(), |violation| violation.message.clone())
        };
        let escape = message_of("\"p\\u0061ths\" = []\n");
        let named = "cannot read the top-level key `p\\u0061ths` of `.cargo/config.toml`";
        assert!(escape.starts_with(named), "{escape}");
        assert!(escape.ends_with("(ADR-0001)"), "the message cites the reason");
        let patch = message_of("[patch.crates-io]\n");
        assert!(patch.starts_with("`[patch]` in `.cargo/config.toml` swaps"), "{patch}");
        assert!(patch.ends_with("(ADR-0001)"), "the message cites the reason");
        let paths = message_of("paths = []\n");
        assert!(paths.starts_with("`paths` in `.cargo/config.toml` swaps"), "{paths}");
        let source = message_of("[source.v]\n");
        assert!(source.starts_with("`[source]` in `.cargo/config.toml` swaps"), "{source}");
        let include = message_of("include = []\n");
        let merges = "`include` in `.cargo/config.toml` merges another file";
        assert!(include.starts_with(merges), "{include}");
        assert!(include.ends_with("`.cargo/config.toml` itself (ADR-0001)"), "{include}");
    }

    // Goal: headers and keys split at dots outside quotes; sections follow from the segments.
    #[test]
    fn headers_and_keys_are_split() {
        assert_eq!(key_segments("libm.workspace "), ["libm", "workspace"]);
        assert_eq!(key_segments(" \"a.b\" . c"), ["a.b", "c"]);
        assert_eq!(
            header_segments("[target.'cfg(a.b)'.dependencies]"),
            ["target", "cfg(a.b)", "dependencies"]
        );
        assert_eq!(header_segments("[[bin]]"), ["bin"]);
        assert_eq!(header_segments("[a.']'.b] # ]"), ["a", "]", "b"]);
        let tables = ["dependencies", "build-dependencies"];
        assert_eq!(section_of("[dependencies]", &tables), Section::Table);
        assert_eq!(section_of("[dependencies.a]", &tables), Section::Entry("a".to_owned()));
        assert_eq!(section_of("[package.metadata.dependencies]", &tables), Section::Table);
        assert_eq!(section_of("[dev-dependencies]", &tables), Section::Other);
        assert_eq!(section_of("[package]", &tables), Section::Other);
        assert_eq!(inline_table_keys(" { a = 1, b.c = 2, \"d\" = 3 }"), ["a", "b", "d"]);
        let paths =
            inline_key_paths(" { a = 1, b = { c.d = 2, e = '{ f = 3 }' }, g = [{ h = 4 }] }");
        let joined: Vec<String> = paths.iter().map(|path| path.join(".")).collect();
        assert_eq!(joined, ["a", "b", "b.c.d", "b.e", "g", "g.h"]);
        let array = inline_key_paths(" { g = [{ h = 4 }, { i = 5 }], j = [1, 2], k = 3 }");
        let in_array: Vec<String> = array.iter().map(|path| path.join(".")).collect();
        assert_eq!(in_array, ["g", "g.h", "g.i", "j", "k"], "each table in an array");
        let in_string = inline_key_paths(" { a = \"x\\\", dependencies = {\" }");
        assert_eq!(in_string, [["a"]], "an escaped quote does not end a basic string");
        assert_eq!(inline_table_keys(" \"1\""), Vec::<String>::new());
    }

    // Goal: a lint counts as switched on when its level is warn, deny or forbid, in the plain,
    // inline-table and dotted forms. `allow`, other tables and comments do not count.
    #[test]
    fn enforced_lints_are_read_from_one_table() {
        let manifest = "[workspace.lints.rust]\nunsafe_code = \"deny\"\n\n\
                        [workspace.lints.clippy]\n# a_comment = \"deny\"\n\
                        pedantic = { level = \"warn\", priority = -1 }\n\
                        unwrap_used = \"deny\" # no unwrap\nfloat_cmp = \"forbid\"\n\
                        similar_names = \"allow\"\nquiet = { level = \"allow\" }\n\
                        dotted.level = \"warn\"\ndotted.priority = 1\nbare = deny\n\
                        unlevelled = { priority = \"warn\" }\n\n[lints]\nworkspace = true\n";
        let clippy = enforced_lints(manifest, &["workspace", "lints", "clippy"]);
        assert_eq!(clippy, ["pedantic", "unwrap_used", "float_cmp", "dotted"]);
        assert_eq!(enforced_lints(manifest, &["workspace", "lints", "rust"]), ["unsafe_code"]);
        assert_eq!(enforced_lints(manifest, &["workspace", "lints"]), Vec::<String>::new());
        assert_eq!(enforced_lints(manifest, &["lints"]), Vec::<String>::new());
    }

    // Goal: a line that starts with a byte order mark is reported by every manifest and cargo
    // configuration rule, on line 1 as anywhere else. It never acts as a header, so it ends
    // neither the root table nor a dependency entry, and a later override or rename is still
    // reported, also when cargo reads the marked line as content of a string.
    #[test]
    fn byte_order_mark_lines_are_reported() {
        let (overrides, runtime) = ("dependency-override", "runtime-dependency");
        let workspace = |text: &str| -> Vec<(u32, &'static str)> {
            let violations = check_workspace_manifest(Path::new("Cargo.toml"), text);
            violations.iter().map(|violation| (violation.line, violation.rule)).collect()
        };
        let config = |text: &str| -> Vec<u32> {
            let violations = super::check_cargo_config(Path::new(".cargo/config.toml"), text);
            violations.iter().map(|violation| violation.line).collect()
        };
        let patch_key = "patch.crates-io.libm = { path = \"x\" }\n";
        assert_eq!(workspace("\u{feff}[patch.crates-io]\n"), [(1, overrides)]);
        assert_eq!(workspace(&format!("\u{feff}{patch_key}")), [(1, overrides)]);
        assert_eq!(
            workspace(&format!("\u{feff}[workspace]\n{patch_key}")),
            [(1, overrides), (2, overrides)]
        );
        let in_string = "\"\"\"\n\u{feff}[workspace]\n\"\"\"\n";
        assert_eq!(
            workspace(&format!("note = {in_string}{patch_key}")),
            [(2, overrides), (4, overrides)]
        );
        let entry = "[workspace.dependencies.libm]\nnote = ";
        assert_eq!(
            workspace(&format!("{entry}{in_string}package = \"x\"\n")),
            [(3, overrides), (5, runtime)]
        );
        assert_eq!(lines("\u{feff}[dependencies]\nserde = \"1\"\n"), [1]);
        assert_eq!(
            lines(&format!("[dependencies.libm]\nnote = {in_string}package = \"x\"\n")),
            [3, 5]
        );
        assert_eq!(config("\u{feff}[alias]\npaths = [\"../libm\"]\n"), [1, 2]);
        assert_eq!(config(&format!("note = {in_string}paths = [\"../libm\"]\n")), [2, 4]);
        assert_eq!(config("[alias]\nx = 1\n\u{feff}[patch.crates-io]\n"), [3]);
        assert_eq!(config("\u{feff}\n"), [1], "a mark alone on its line");
        // In `[workspace.dependencies]` the key of a marked line is still read: the mark is
        // reported by `dependency-override`, and the rename by `runtime-dependency`.
        let table = "[workspace.dependencies]\n\u{feff}libm = { package = \"serde\" }\n";
        assert_eq!(workspace(table), [(2, overrides), (2, runtime)]);
        assert_eq!(workspace("[workspace]\nnote = \"a\u{feff}b\"\n"), [], "not at a line's start");
        let message = super::byte_order_mark(Path::new(".cargo/config.toml"));
        assert!(message.starts_with("a line of `.cargo/config.toml` starts with a byte order"));
        assert!(message.ends_with("remove the mark (ADR-0001)"), "the fix and the reason");
    }

    // Goal: a line that starts with `[` inside a multi-line string, array or inline table is
    // not a header, so it ends neither the root table nor a dependency entry, and a later
    // override or rename is still reported, in every manifest and cargo configuration rule.
    #[test]
    fn lines_inside_values_are_not_headers() {
        let workspace = |text: &str| -> Vec<(u32, &'static str)> {
            let violations = check_workspace_manifest(Path::new("Cargo.toml"), text);
            violations.iter().map(|violation| (violation.line, violation.rule)).collect()
        };
        let config = |text: &str| -> Vec<u32> {
            let violations = super::check_cargo_config(Path::new(".cargo/config.toml"), text);
            violations.iter().map(|violation| violation.line).collect()
        };
        let patch_key = "patch.crates-io.libm = { path = \"x\" }\n";
        let (overrides, runtime) = ("dependency-override", "runtime-dependency");
        for value in
            ["\"\"\"\n[workspace]\n\"\"\"", "'''\n[workspace]\n'''", "[\n[\"workspace\"]\n]"]
        {
            assert_eq!(workspace(&format!("note = {value}\n{patch_key}")), [(4, overrides)]);
            let entry = format!("[workspace.dependencies.libm]\nnote = {value}\npackage = \"x\"\n");
            assert_eq!(workspace(&entry), [(5, runtime)], "{entry}");
            assert_eq!(
                lines(&format!("[dependencies.libm]\nnote = {value}\npackage = \"x\"\n")),
                [5]
            );
            assert_eq!(config(&format!("note = {value}\npaths = [\"../libm\"]\n")), [4]);
            let manifest =
                format!("[workspace.lints.clippy]\nnote = {value}\npedantic = \"deny\"\n");
            assert_eq!(enforced_lints(&manifest, &["workspace", "lints", "clippy"]), ["pedantic"]);
        }
        // Inside a dependency table such a line is still reported, as a line that is not
        // `name = ...`.
        assert_eq!(lines("[dependencies]\nlibm = { features = [\n[\"x\"]\n] }\n"), [3, 4]);
        // A header-like line that cargo reads as string content applies no table, so it is not a
        // header and is not reported. A setting in a string is no lint either.
        let in_string = |inner: &str| format!("note = \"\"\"\n{inner}\n\"\"\"\n");
        assert_eq!(workspace(&in_string("[patch.crates-io]")), []);
        assert_eq!(config(&in_string("[source.v]")), NONE);
        assert_eq!(lines(&format!("[dependencies.libm]\n{}", in_string("[dependencies.x]"))), NONE);
        let clippy = format!("[workspace.lints.clippy]\n{}", in_string("pedantic = \"deny\""));
        assert_eq!(
            enforced_lints(&clippy, &["workspace", "lints", "clippy"]),
            Vec::<String>::new()
        );
        // A real header after the value has ended is still a header.
        assert_eq!(workspace(&format!("note = \"\"\"\n\"\"\"\n[workspace]\n{patch_key}")), []);
        assert_eq!(config("note = [\n]\n[patch.crates-io]\n"), [3]);
    }

    // Goal: the lexer finds where a value ends in every spelling of valid TOML: escapes, extra
    // quotes before a closing delimiter, comments, and brackets or quotes inside strings and
    // comments.
    #[test]
    fn continuation_lines_follow_strings_and_brackets() {
        let flags = |text: &str| -> Vec<usize> {
            let continues = super::continuation_lines(text);
            (1..=continues.len()).filter(|&line| continues[line - 1]).collect()
        };
        assert_eq!(flags("a = 1\n[b]\nc = [1, [2]]\nd = { e = 1 }\n"), Vec::<usize>::new());
        assert_eq!(flags("a = \"\"\"\nx\n\"\"\"\nb = 1\n"), [2, 3]);
        assert_eq!(flags("a = '''\nx\n'''\nb = 1\n"), [2, 3]);
        assert_eq!(flags("a = \"\"\"x\"\"\"\nb = 1\n"), Vec::<usize>::new(), "on one line");
        assert_eq!(flags("a = \"\"\"\"\"\"\nb = 1\n"), Vec::<usize>::new(), "empty");
        assert_eq!(flags("a = \"\"\"\nx\"\"\"\"\"\nb = 1\n"), [2], "two quotes of content");
        assert_eq!(flags("a = \"\"\"\nx\"\"\"\"\nb = 1\n"), [2], "one quote of content");
        assert_eq!(flags("a = \"\"\"\"\n\"\"\"\nb = 1\n"), [2], "a quote after the opening");
        assert_eq!(flags("a = \"\"\"\n\\\"\"\"\nx\"\"\"\nb\n"), [2, 3], "an escaped quote");
        assert_eq!(flags("a = \"\"\"\nx\\\n\"\"\"\nb\n"), [2, 3], "a line-ending backslash");
        assert_eq!(flags("a = '''\nx\\'''\nb = 1\n"), [2], "no escapes in a literal string");
        assert_eq!(flags("a = \"\"\nb = ''\nc = 1\n"), Vec::<usize>::new(), "empty strings");
        assert_eq!(flags("a = [\"\\\"\", \"\"\"\nb\n\"\"\"]\n"), [2, 3], "an escape, a string");
        assert_eq!(flags("a = \"[\" # [\nb = '{'\n[\"]\"]\n"), Vec::<usize>::new());
        assert_eq!(flags("a = 1 # \"\"\"\n[b]\n"), Vec::<usize>::new(), "in a comment");
        assert_eq!(flags("a = \"#\" # [\nb = [\n\"]\", # ]\n]\nc\n"), [3, 4]);
        assert_eq!(flags("a = { b = [\n1,\n] }\nc\n"), [2, 3], "an inline table");
        assert_eq!(flags("a = [\"\"\"\n]\n\"\"\"]\nb\n"), [2, 3], "a string in an array");
    }

    // Goal: the lexer's checks fire on a line that it read wrong: one that opens more values
    // than it has brackets, or a multi-line string without a delimiter; a line read right
    // passes, also one that opens as many values as it has brackets, and is passed on.
    #[test]
    fn lexed_lines_are_checked() {
        let open = |brackets, string| super::Open { brackets, string };
        let checked = super::assert_lexed("a = [{", open(0, None), open(2, None));
        assert_eq!(checked, open(2, None), "a line read right is passed on");
        _ = super::assert_lexed("a = '''", open(1, None), open(0, Some(b'\'')));
        let extra = panic::catch_unwind(|| {
            _ = super::assert_lexed("a = [", open(0, None), open(2, None));
        });
        assert!(extra.is_err(), "two values opened by one bracket");
        let unopened = panic::catch_unwind(|| {
            _ = super::assert_lexed("a = 1", open(0, None), open(0, Some(b'"')));
        });
        assert!(unopened.is_err(), "a string opened without a delimiter");
        let unclosed = panic::catch_unwind(|| {
            _ = super::assert_lexed("a = 1", open(0, Some(b'"')), open(0, None));
        });
        assert!(unclosed.is_err(), "a string closed without a delimiter");
    }

    // Goal: the workspace crates are the directory names under `crates/`, in sorted order.
    #[test]
    fn workspace_crates_are_the_crate_directories() {
        let names = workspace_crates(&crate::workspace_root()).unwrap();
        assert!(names.is_sorted(), "names are sorted");
        assert!(names.iter().any(|name| name == "kernels"), "kernels is a workspace crate");
        assert!(!names.iter().any(|name| name == "xtask"), "xtask is not under crates/");
    }

    /// The lines that `build-file-form` reports in `crates/demo/BUILD.bazel`.
    fn build_lines(text: &str) -> Vec<u32> {
        let violations = check_build_file(Path::new("crates/demo/BUILD.bazel"), text);
        assert!(violations.iter().all(|violation| violation.rule == "build-file-form"));
        violations.iter().map(|violation| violation.line).collect()
    }

    /// The `load` that every package's build file starts with.
    const LOAD: &str = "load(\"//bazel:cargo_package.bzl\", \"cargo_package\")\n";

    // Goal: the plain form passes in each spelling that Starlark allows: a docstring and
    // comments, single or double quotes, trailing commas, and every allowed argument.
    #[test]
    fn plain_build_files_pass() {
        let plain = [
            format!("{LOAD}cargo_package(name = \"base\")\n"),
            format!(
                "\"\"\"Doc.\n\nMore.\"\"\"\n\n# A comment.\n{LOAD}cargo_package(name = 'x',)\n"
            ),
            format!(
                "{LOAD}cargo_package(\n    name = \"t\",\n    \
                 workspace_deps = [\"//xtask:xtask_lib\"],\n    \
                 workspace_dev_deps = [\"//crates/reference\"],\n    data = [],\n    \
                 test_data = [\"a\", 'b',],\n)\n"
            ),
            "load('//bazel:cargo_package.bzl', 'cargo_package',)\ncargo_package(name = '')\n"
                .to_owned(),
        ];
        for text in plain {
            assert_eq!(build_lines(&text), NONE, "{text}");
        }
    }

    // Goal: every way to switch a test off, or to add a target, is reported once, on the line
    // where the file departs from the form.
    #[test]
    fn departures_from_the_form_fire_once_on_their_line() {
        let cases = [
            (format!("{LOAD}cargo_package(name = \"x\", run_tests = False)\n"), 2),
            (
                format!(
                    "{LOAD}cargo_package(\n    name = \"x\",\n    test_tags = [\"manual\"],\n)\n"
                ),
                4,
            ),
            (format!("{LOAD}cargo_package(name = \"x\", test_env = {{}})\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\")\nfilegroup(name = \"s\")\n"), 3),
            (format!("{LOAD}load(\"//:a.bzl\", \"b\")\ncargo_package(name = \"x\")\n"), 2),
            (format!("{LOAD}cargo_package(data = [])\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\", name = \"y\")\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\", data = glob([\"**\"]))\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\", data = [\"a\"] + [\"b\"])\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\\u0041\")\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x)\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\n\")\n"), 2),
            (
                format!("\"\"\"Doc.\n\nMore.\"\"\"\n{LOAD}cargo_package(name = \"x\", data = 1)\n"),
                5,
            ),
            (format!("{LOAD}cargo_package(name = \"x\"\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\", data = [\"a\"\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\", data =\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\", data = [\n"), 2),
            (format!("{LOAD}cargo_package(name = \"x\",\n data = [x])\n"), 3),
            ("cargo_package(name = \"x\")\n".to_owned(), 1),
            (String::new(), 1),
        ];
        for (text, line) in cases {
            assert_eq!(build_lines(&text), [line], "{text}");
        }
    }

    // Goal: the message names what the file holds where the form departs, and what belongs
    // there, and quotes a long string only up to its fortieth character.
    #[test]
    fn departures_name_what_is_found_and_what_belongs() {
        let forty = "a".repeat(40);
        let cases = [
            (
                format!("{LOAD}cargo_package[name = \"x\")\n"),
                "found `[` where `(` belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = \"{forty}\")\n"),
                format!("found the string \"{forty}\" where `[` belongs"),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = \"{forty}b\")\n"),
                format!("found the string \"{forty}...\" where `[` belongs"),
            ),
            (
                format!("{LOAD}cargo_package(name = x)\n"),
                "found `x` where a string belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [\n"),
                "found the end of the file where a string belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [\"a\",\n"),
                "found the end of the file where a string belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [\"a\"\n"),
                "found the end of the file where `]` belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [\"a\" \"b\"])\n"),
                "found the string \"b\" where `]` belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [\"a\", x])\n"),
                "found `x` where a string belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [,])\n"),
                "found `,` where a string belongs".to_owned(),
            ),
            (
                format!("{LOAD}cargo_package(name = \"x\", data = [\"a\",,])\n"),
                "found `,` where a string belongs".to_owned(),
            ),
        ];
        for (text, found) in &cases {
            let violations = check_build_file(Path::new("crates/demo/BUILD.bazel"), text);
            assert_eq!(violations.len(), 1, "{text}");
            let message = &violations[0].message;
            assert!(message.contains(&format!("{found}. ")), "{message} names {found}");
        }
    }

    // Goal: the rule reads both names Bazel accepts, everywhere except the protected build
    // files, which are free to hold more.
    #[test]
    fn only_unprotected_build_files_have_the_form() {
        for path in ["crates/a/BUILD.bazel", "crates/a/BUILD", "apps/b/BUILD.bazel", "BUILD"] {
            assert!(is_package_build_file(Path::new(path)), "{path} has the form");
        }
        for path in
            ["BUILD.bazel", "bazel/deny/BUILD.bazel", "xtask/BUILD.bazel", "lints/BUILD.bazel"]
        {
            assert!(!is_package_build_file(Path::new(path)), "{path} is protected");
        }
        // Below the rule paths, which have no owner, the form holds.
        for path in ["lints/src/BUILD.bazel", "xtask/fixtures/tidy/BUILD"] {
            assert!(is_package_build_file(Path::new(path)), "{path} has the form");
        }
        assert!(!is_package_build_file(Path::new("crates/a/BUILD.bzl")), "not a build file");
    }

    /// The lines that `cargo-target-table` reports in `crates/demo/Cargo.toml`, each with the
    /// table its message names.
    fn target_tables(text: &str) -> Vec<(u32, String)> {
        let violations = check_target_tables(Path::new("crates/demo/Cargo.toml"), text);
        let found = violations.iter().map(|violation| {
            assert_eq!(violation.rule, "cargo-target-table", "only this rule reports");
            let table = violation.message.split('`').nth(1).expect("the message names a table");
            (violation.line, table.to_owned())
        });
        found.collect()
    }

    // Goal: each spelling below of a feature is reported, at its line: the `[features]` table
    // and an optional dependency; a dependency's own features, comments and strings are not.
    // Method: one manifest per spelling. A key spelled with an escape is a known limit.
    #[test]
    fn features_are_reported_wherever_cargo_reads_them() {
        let reported = |text: &str| -> Vec<u32> {
            let violations = super::check_features(Path::new("crates/demo/Cargo.toml"), text);
            let rules = violations.iter().map(|violation| violation.rule);
            assert!(rules.clone().all(|rule| rule == "cargo-feature"), "only this rule reports");
            violations.iter().map(|violation| violation.line).collect()
        };
        assert_eq!(reported("[package]\nname = \"d\"\n[features]\nfast = []\n"), [3], "header");
        assert_eq!(reported("features.fast = []\nfeatures = { a = [] }\n"), [1, 2], "root keys");
        let optional = "[dependencies]\nlibm = { version = \"1\", optional = true }\n\
                        [dependencies.syn]\noptional = true\n[target.'cfg(unix)'.dependencies]\n\
                        rustix.optional = true\n[dev-dependencies.x.optional]\n";
        assert_eq!(reported(optional), [2, 4, 6, 7], "an optional dependency, each spelling");
        let multi_line = "[dependencies]\nlibm = {\n  version = \"1\",\n  optional = true,\n}\n\
                          syn = {\n  version = \"3\", optional = true }\n";
        assert_eq!(reported(multi_line), [4, 7], "an optional in a multi-line inline table");
        let after_close = "[dependencies]\nsyn = { version = \"1\", features = [\n], optional = \
                           true }\nx = { a = {\n  b = 1,\n}, optional = true }\n";
        assert_eq!(reported(after_close), [3, 6], "an optional after the line closes a bracket");
        let in_string = "[package]\ndescription = \"\"\"\noptional = true\n\"\"\"\n\
                         keywords = [\n  \"optional\",\n]\n";
        assert_eq!(reported(in_string), NONE, "a multi-line string, an array of strings");
        let not_features = "[package]\nname = \"d\"\ndescription = \"\"\"\n[features]\n\"\"\"\n\
                            # optional = true\n[dependencies]\n\
                            syn = { version = \"3\", features = [\"optional\"] }\n\
                            [package.metadata]\nfeatures = 1\n";
        assert_eq!(reported(not_features), NONE, "a dependency's features, a comment, a string");
    }

    // Goal: every spelling of a target table that cargo reads is reported, at its line, by
    // name; text that only looks like one is not. Method: headers, root-table keys, a key of
    // another table, a multi-line string and a line inside an array.
    #[test]
    fn target_tables_are_reported_wherever_cargo_reads_them() {
        let headers = "[package]\nname = \"demo\"\n[lib]\npath = \"src/other.rs\"\n[[bin]]\n\
                       [[test]]\n[ \"bench\" ]\n[[example]]\n[features]\n";
        let named = [(3, "lib"), (5, "bin"), (6, "test"), (7, "bench"), (8, "example")];
        assert_eq!(target_tables(headers), named.map(|(line, table)| (line, table.to_owned())));
        let root_keys = "lib.path = \"src/other.rs\"\ntest = [{ name = \"x\" }]\n[package]\n\
                         lib = 1\n";
        assert_eq!(target_tables(root_keys), [(1, "lib".to_owned()), (2, "test".to_owned())]);
        let text_only = "[package]\nname = \"demo\"\ndescription = \"\"\"\n[lib]\n\"\"\"\n\
                         keywords = [\n[\"bin\"],\n]\n";
        assert_eq!(target_tables(text_only), []);
    }

    // Goal: a `[package]` key that moves the build script or switches off the default targets is
    // reported in each of its spellings, and the same names elsewhere are not.
    #[test]
    fn package_keys_that_change_the_targets_are_reported() {
        let path = Path::new("crates/demo/Cargo.toml");
        let reported = |text: &str| -> Vec<u32> {
            let violations = check_target_tables(path, text);
            violations.iter().map(|violation| violation.line).collect()
        };
        let header = "[package]\nname = \"demo\"\nbuild = \"gen/build.rs\"\nautotests = false\n";
        assert_eq!(reported(header), [3, 4]);
        assert_eq!(reported("package.build = \"gen/build.rs\"\n"), [1], "a dotted root key");
        assert_eq!(reported("package = { name = \"d\", autobins = false }\n"), [1], "inline");
        let elsewhere = "[package]\nmetadata.build = 1\n[features]\nbuild = []\n[dependencies]\n\
                         build = \"1\"\n";
        assert_eq!(reported(elsewhere), NONE, "a key of another table");
        let comments = "# [lib]\n#lib.path = \"x\"\n\n# test = []\n[package]\n# build = \"b.rs\"\n\
                        #build = \"b.rs\"\n# autotests = false\n";
        assert_eq!(reported(comments), NONE, "a comment or a blank line names nothing");
        let message = &check_target_tables(path, "[package]\nbuild = \"b.rs\"\n")[0].message;
        assert!(message.contains("`build`"), "the message names the key: {message}");
    }

    // Goal: a line that starts with a byte order mark, which cargo skips at the start of a file,
    // is reported, so that a marked header or key cannot hide a target table.
    #[test]
    fn a_byte_order_mark_is_reported() {
        let path = Path::new("crates/demo/Cargo.toml");
        for text in ["\u{feff}[lib]\npath = \"src/x.rs\"\n", "\u{feff}lib.path = \"src/x.rs\"\n"] {
            let violations = check_target_tables(path, text);
            let lines: Vec<u32> = violations.iter().map(|violation| violation.line).collect();
            assert_eq!(lines, [1], "{text:?}");
            assert!(violations[0].message.contains("byte order mark"), "{text:?}");
        }
    }

    // Goal: the rule reads every manifest below the root except the root's, the lints' and
    // those below `bazel/`, so every manifest that `cargo_package` builds, xtask's included.
    #[test]
    fn package_manifests_are_all_but_the_protected_ones() {
        let read =
            ["crates/a/Cargo.toml", "apps/b/Cargo.toml", "xtask/Cargo.toml", "lints/x/Cargo.toml"];
        for path in read {
            assert!(is_package_manifest(Path::new(path)), "{path} is read");
        }
        let skipped = ["Cargo.toml", "lints/Cargo.toml", "bazel/x/Cargo.toml", "crates/a/lib.toml"];
        for path in skipped {
            assert!(!is_package_manifest(Path::new(path)), "{path} is not read");
        }
    }
}
