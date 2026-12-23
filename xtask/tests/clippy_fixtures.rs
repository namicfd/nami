//! Planted violations prove that every clippy ban and configured lint still fires (ADR-0006).
//!
//! `clippy.toml` bans paths by name, and the workspace lint table switches lints on by name. A
//! toolchain bump can rename a lint or stop a path from resolving, and the check then goes
//! silent. `xtask/fixtures/clippy/` holds one file per lint that the lint table sets to `warn`
//! or `deny`, which must cover every lint that a `[clippy:..]` or `[rustc:..]` tag in the style
//! guide names, and each entry of a list `disallowed-<kind>` in `disallowed_<kind>.rs`. Each
//! file's first line names the diagnostic it plants (`// expect: clippy::float_cmp`);
//! `pedantic.rs` plants one lint of the group. The test builds a crate of those files under the
//! root's lint table and `clippy.toml`, runs clippy on it and expects every planted diagnostic
//! in its own file. `mod_module_files.rs` is planted as `src/mod_module_files/mod.rs`, since its
//! lint reports the file's name. clippy itself at most warns about a path that does not
//! resolve or a lint that it does not know, and `-D warnings` does not make that an error.
//!
//! It misses: a group, such as `pedantic`, is proven by one planted member; each lint is proven on
//! one planted form; a lint's level is not checked, since clippy runs with `--cap-lints=warn`; the
//! tools' own lint tables and `[workspace.lints.rustdoc]` are not read; and of `clippy.toml`, only
//! the ban lists are, so a loosened threshold shows only as far as its fixture lies past it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, process};

use xtask::json::{self, Value};

/// The fixtures, relative to the root.
const FIXTURES: &str = "xtask/fixtures/clippy";

/// The first line of a fixture: this prefix, then the diagnostic codes it plants.
const MARKER: &str = "// expect: ";

/// The ban lists of `clippy.toml`, each with the lint that reports its entries.
const BAN_LISTS: [(&str, &str); 3] = [
    ("disallowed-macros", "disallowed_macros"),
    ("disallowed-methods", "disallowed_methods"),
    ("disallowed-types", "disallowed_types"),
];

/// The names that `clippy.toml`'s `disallowed-names` adds to clippy's own list: the abbreviations
/// that the style guide forbids, but for `buf`, `dst` and `ptr`, which traits choose
/// (ADR-20261223-0701).
const ABBREVIATIONS: [&str; 12] =
    ["tmp", "temp", "val", "idx", "ctx", "cfg", "src", "cnt", "res", "ret", "data", "info"];

/// The lint tables of the root manifest, as in `[workspace.lints.<table>]`.
const LINT_TABLES: [&str; 2] = ["rust", "clippy"];

/// Fixtures planted as a directory module, `src/<name>/mod.rs`, not as `src/<name>.rs`: their
/// lint reports the file's name.
const MOD_FILE_FIXTURES: [&str; 1] = ["mod_module_files"];

/// The lints that leave one form for each choice and fired at most a few times when they were
/// switched on (ADR-0033, point 2; strict-rust task `rustfmt-nightly`).
const ONE_FORM_LINTS: [&str; 11] = [
    "unseparated_literal_suffix",
    "mod_module_files",
    "ambiguous_negative_literals",
    "else_if_without_else",
    "impl_trait_in_params",
    "doc_paragraphs_missing_punctuation",
    "unused_qualifications",
    "shadow_same",
    "missing_debug_implementations",
    "redundant_lifetimes",
    "unused_lifetimes",
];

/// The lints that ban shadowing a name, for whatever reason (ADR-0033, point 2; strict-rust task
/// `lints-shadowing-visibility`).
const SHADOWING_LINTS: [&str; 3] = ["shadow_unrelated", "shadow_same", "shadow_reuse"];

/// The lints that make a crate-private item say so (ADR-0033, point 2; strict-rust task
/// `lints-shadowing-visibility`).
const VISIBILITY_LINTS: [&str; 1] = ["unreachable_pub"];

/// The lints that make code import a name instead of writing its path inline (ADR-0033, point 2).
const PATH_LINTS: [&str; 1] = ["absolute_paths"];

/// The lints that make every item, private ones too, carry a doc comment, and keep a public
/// item's first doc paragraph short (ADR-0033, point 2).
const DOC_LINTS: [&str; 2] = ["missing_docs_in_private_items", "too_long_first_doc_paragraph"];

/// The lints that keep signatures readable at the call site: no `bool` parameter, at most four
/// parameters, `let _` with its type, and a trait's parameter names kept (ADR-0033, points 2
/// and 3; strict-rust task `lints-signatures-division`).
const SIGNATURE_LINTS: [&str; 4] = [
    "fn_params_excessive_bools",
    "too_many_arguments",
    "let_underscore_untyped",
    "renamed_function_params",
];

/// The lints that ban `/` and `%` on integers, so that a division names its rounding
/// (ADR-0033, point 2; strict-rust task `lints-signatures-division`).
const INTEGER_DIVISION_LINTS: [&str; 1] = ["integer_division_remainder_used"];

/// The lint that keeps names whole: no name shorter than three characters but the equation
/// symbols (ADR-0033, point 3; strict-rust task `naming-rules`).
const IDENTIFIER_LINTS: [&str; 1] = ["min_ident_chars"];

/// One diagnostic from clippy's JSON output.
struct Diagnostic {
    code: String,
    file: String,
    /// The line of the primary span, counted from 1.
    line: u32,
    message: String,
}

/// A crate under the root's `target/`, removed on drop, also when an assertion fails first.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // A leftover directory below `target/` is harmless, so a failed removal is reported,
        // not raised.
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove the scratch crate {}: {error}", self.0.display());
        }
    }
}

// Goal: every lint the workspace switches on, every lint the style guide names and every path
// that clippy.toml bans has a planted violation, and clippy reports each one.
#[test]
fn every_configured_lint_fires() {
    let root = xtask::workspace_root();
    let manifest = read(&root.join("Cargo.toml"));
    let configuration = read(&root.join("clippy.toml"));
    let fixtures = fixtures(&root);
    let names: BTreeSet<&str> = fixtures.iter().map(|(name, _)| name.as_str()).collect();
    let required =
        required_lints(&manifest, &configuration, &read(&root.join("docs/TIGER_STYLE.md")));
    let missing: Vec<&String> =
        required.iter().filter(|lint| !names.contains(lint.as_str())).collect();
    assert!(missing.is_empty(), "no fixture in {FIXTURES}/ for {missing:?}; plant one");
    let stray: Vec<&&str> = names.iter().filter(|name| !required.contains(**name)).collect();
    assert!(stray.is_empty(), "fixtures in {FIXTURES}/ for lints nobody configures: {stray:?}");
    let diagnostics = run_clippy(&root, &manifest, &configuration, &fixtures);
    let mut silent = silent_fixtures(&fixtures, &diagnostics);
    for (list, lint) in BAN_LISTS {
        let file = format!("src/{lint}.rs");
        for path in banned_paths(&configuration, list) {
            let named = format!("`{path}`");
            let fires = diagnostics.iter().any(|found| {
                found.code == format!("clippy::{lint}")
                    && found.file == file
                    && found.message.contains(&named)
            });
            if !fires {
                silent.push(format!("{list} entry {path} in {FIXTURES}/{lint}.rs"));
            }
        }
    }
    assert!(silent.is_empty(), "these planted violations did not fire: {silent:#?}");
}

// Goal: the one-form lints of ADR-0033, point 2, stay switched on and keep firing. Dropping one
// from the lint table, or a toolchain that renames one, fails here by name. Method: a crate of
// their fixtures alone, under the root's lint tables and `clippy.toml`.
#[test]
fn one_form_lints_fire() {
    assert_lints_fire(&ONE_FORM_LINTS, "one-form");
}

// Goal: no name is shadowed, not even to refine the same quantity (ADR-0033, point 2): the
// three shadowing lints stay switched on and keep firing. Method: as `one_form_lints_fire`.
#[test]
fn shadowing_lints_fire() {
    assert_lints_fire(&SHADOWING_LINTS, "shadowing");
}

// Goal: an item that is reachable only inside its crate is `pub(crate)`, not `pub`
// (ADR-0033, point 2): `unreachable_pub` stays switched on and keeps firing. Method: as
// `one_form_lints_fire`.
#[test]
fn visibility_lints_fire() {
    assert_lints_fire(&VISIBILITY_LINTS, "visibility");
}

// Goal: code imports a name, or its module, and writes the short name, instead of a path from
// its crate (ADR-0033, point 2): `absolute_paths` stays switched on and keeps firing. Method: as
// `one_form_lints_fire`.
#[test]
fn path_lints_fire() {
    assert_lints_fire(&PATH_LINTS, "path");
}

// Goal: every item, private ones too, has a doc comment, and a public item's first paragraph
// is short (ADR-0033, point 2): both doc lints stay switched on and keep firing. Method: as
// `one_form_lints_fire`.
#[test]
fn doc_lints_fire() {
    assert_lints_fire(&DOC_LINTS, "doc");
}

// Goal: no `bool` parameter, at most four parameters, no untyped `let _`, and no renamed trait
// parameter (ADR-0033, points 2 and 3): the four lints stay switched on, and `clippy.toml`'s
// thresholds keep them firing at one `bool` and at five parameters. Method: as
// `one_form_lints_fire`.
#[test]
fn signature_lints_fire() {
    assert_lints_fire(&SIGNATURE_LINTS, "signature");
}

// Goal: `/` and `%` on integers are banned, so that a division names its rounding (ADR-0033,
// point 2): `integer_division_remainder_used` stays switched on and keeps firing. Method: as
// `one_form_lints_fire`.
#[test]
fn integer_division_lints_fire() {
    assert_lints_fire(&INTEGER_DIVISION_LINTS, "integer-division");
}

// Goal: the lint against short names (ADR-0033, point 3) stays switched on and keeps firing
// on its fixture. Method: as `one_form_lints_fire`.
#[test]
fn identifier_lints_fire() {
    assert_lints_fire(&IDENTIFIER_LINTS, "identifier");
}

// Goal: a trait implementation's parameter that keeps the trait's short name, `n` in
// `Iterator::nth`, is not reported by `min_ident_chars` (ADR-20261204-1501, point 3), while
// short names the code chose in the same fixture are. Method: clippy on that fixture alone, and
// no report on the line of `fn nth`.
#[test]
fn trait_parameter_names_stay_silent() {
    let root = xtask::workspace_root();
    let manifest = read(&root.join("Cargo.toml"));
    let configuration = read(&root.join("clippy.toml"));
    let fixtures: Vec<(String, String)> =
        fixtures(&root).into_iter().filter(|(name, _text)| name == "min_ident_chars").collect();
    let (_name, text) = fixtures.first().expect("the fixture of min_ident_chars");
    let position = text.lines().position(|line| line.contains("fn nth(")).expect("a `fn nth`");
    let nth_line = u32::try_from(position + 1).expect("a short fixture");
    let diagnostics = run_clippy(&root, &manifest, &configuration, &fixtures);
    let reported: Vec<u32> = diagnostics
        .iter()
        .filter(|found| found.code == "clippy::min_ident_chars")
        .map(|found| found.line)
        .collect();
    assert!(!reported.is_empty(), "min_ident_chars fires on the fixture's own short names");
    assert!(!reported.contains(&nth_line), "`n` in `Iterator::nth` is reported: {reported:?}");
}

// Goal: `exit`, `abort`, `mem::forget`, the three `leak`s and both thread spawns stay banned
// everywhere (ADR-0033, point 5, which names `Box::leak` and `thread::spawn`; the other leaks
// and `Builder::spawn` are the same escapes by another path): clippy.toml lists each, and
// clippy reports each planted call. Method: clippy on the `disallowed_methods` fixture alone.
#[test]
fn escape_hatch_bans_fire() {
    let paths = [
        "std::process::exit",
        "std::process::abort",
        "std::mem::forget",
        "std::boxed::Box::leak",
        "std::vec::Vec::leak",
        "std::string::String::leak",
        "std::thread::spawn",
        "std::thread::Builder::spawn",
    ];
    assert_methods_banned(&paths, "escape-hatch");
}

// Goal: `f64::min`, `max`, `clamp` and `is_nan` stay banned (ADR-0033, point 5), so a selection
// goes through `kernels::math::min` and `max`, which assert finite arguments. Method: as
// `escape_hatch_bans_fire`.
#[test]
fn float_selection_bans_fire() {
    let paths = ["f64::min", "f64::max", "f64::clamp", "f64::is_nan"];
    assert_methods_banned(&paths, "float-selection");
}

// Goal: each forbidden abbreviation, and clippy's own placeholder names, stay disallowed
// (ADR-20261223-0701): `clippy.toml` lists exactly [`ABBREVIATIONS`] and the `..` that keeps
// clippy's list, and clippy reports each abbreviation and `foo`, a name of its own list. Method:
// clippy on the `disallowed_names` fixture alone.
#[test]
fn abbreviations_fire() {
    let root = xtask::workspace_root();
    let manifest = read(&root.join("Cargo.toml"));
    let configuration = read(&root.join("clippy.toml"));
    let (_before, after) =
        configuration.split_once("\ndisallowed-names = [").expect("clippy.toml disallows names");
    let (list, _after) = after.split_once(']').expect("the list of names is closed");
    let listed: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
    let expected: Vec<&str> = [".."].into_iter().chain(ABBREVIATIONS).collect();
    assert_eq!(listed, expected, "clippy.toml's `disallowed-names` and this test's names differ");
    let fixtures: Vec<(String, String)> =
        fixtures(&root).into_iter().filter(|(name, _text)| name == "disallowed_names").collect();
    assert_eq!(fixtures.len(), 1, "the fixture of disallowed_names");
    let diagnostics = run_clippy(&root, &manifest, &configuration, &fixtures);
    let silent: Vec<&str> = ABBREVIATIONS
        .into_iter()
        .chain(["foo"])
        .filter(|name| {
            let named = format!("`{name}`");
            !diagnostics.iter().any(|found| {
                found.code == "clippy::disallowed_names" && found.message.contains(&named)
            })
        })
        .collect();
    assert!(silent.is_empty(), "these disallowed names did not fire: {silent:?}");
}

/// Asserts that clippy.toml's `disallowed-methods` lists each of `paths`, and that clippy reports
/// a call of each in the `disallowed_methods` fixture. `family` names the bans in the messages.
fn assert_methods_banned(paths: &[&str], family: &str) {
    assert!(!paths.is_empty(), "the {family} bans are listed");
    let root = xtask::workspace_root();
    let manifest = read(&root.join("Cargo.toml"));
    let configuration = read(&root.join("clippy.toml"));
    let banned = banned_paths(&configuration, "disallowed-methods");
    let unlisted: Vec<&&str> =
        paths.iter().filter(|path| !banned.iter().any(|listed| listed == **path)).collect();
    assert!(unlisted.is_empty(), "clippy.toml does not ban {unlisted:?} (ADR-0033, point 5)");
    let fixtures: Vec<(String, String)> =
        fixtures(&root).into_iter().filter(|(name, _text)| name == "disallowed_methods").collect();
    assert_eq!(fixtures.len(), 1, "the fixture of disallowed_methods");
    let diagnostics = run_clippy(&root, &manifest, &configuration, &fixtures);
    let silent: Vec<&&str> = paths
        .iter()
        .filter(|path| {
            let named = format!("`{path}`");
            !diagnostics.iter().any(|found| {
                found.code == "clippy::disallowed_methods" && found.message.contains(&named)
            })
        })
        .collect();
    assert!(silent.is_empty(), "these {family} bans did not fire: {silent:?}");
}

/// Asserts that the root's lint tables switch on each of `lints`, and that clippy reports the
/// planted violation of each, in a crate of their fixtures alone. `family` names the lints in
/// the messages.
fn assert_lints_fire(lints: &[&str], family: &str) {
    assert!(!lints.is_empty(), "the {family} lints are listed");
    let root = xtask::workspace_root();
    let manifest = read(&root.join("Cargo.toml"));
    let configuration = read(&root.join("clippy.toml"));
    let mut enabled = Vec::new();
    for table in LINT_TABLES {
        enabled.extend(enabled_lints(&manifest, &format!("[workspace.lints.{table}]")));
    }
    let off: Vec<&&str> = lints
        .iter()
        .filter(|lint| !enabled.iter().any(|enabled_lint| enabled_lint == **lint))
        .collect();
    assert!(off.is_empty(), "the lint table does not switch on {off:?} (ADR-0033, point 2)");
    let fixtures: Vec<(String, String)> = fixtures(&root)
        .into_iter()
        .filter(|(name, _text)| lints.contains(&name.as_str()))
        .collect();
    assert_eq!(fixtures.len(), lints.len(), "a fixture for each {family} lint");
    let diagnostics = run_clippy(&root, &manifest, &configuration, &fixtures);
    let silent = silent_fixtures(&fixtures, &diagnostics);
    assert!(silent.is_empty(), "these {family} lints did not fire: {silent:#?}");
}

/// The planted diagnostics of `fixtures` that are not among `diagnostics`, each in its own file.
fn silent_fixtures(fixtures: &[(String, String)], diagnostics: &[Diagnostic]) -> Vec<String> {
    assert!(!fixtures.is_empty(), "there are fixtures to check");
    let mut silent = Vec::new();
    for (name, text) in fixtures {
        let file = planted_file(name);
        for code in expected_codes(name, text) {
            if !diagnostics.iter().any(|found| found.code == code && found.file == file) {
                silent.push(format!("{code} in {FIXTURES}/{name}.rs"));
            }
        }
    }
    silent
}

/// Where the fixture crate holds the fixture `name`, relative to the crate.
fn planted_file(name: &str) -> String {
    assert!(!name.is_empty(), "a fixture has a name");
    if MOD_FILE_FIXTURES.contains(&name) {
        format!("src/{name}/mod.rs")
    } else {
        format!("src/{name}.rs")
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// Every fixture, as its file stem and text, sorted by stem.
fn fixtures(root: &Path) -> Vec<(String, String)> {
    let directory = root.join(FIXTURES);
    let entries = fs::read_dir(&directory).expect("the fixture directory is readable");
    let mut found = Vec::new();
    for entry in entries {
        let path = entry.expect("a fixture entry is readable").path();
        let is_rust = path.extension().is_some_and(|extension| extension == "rs");
        assert!(is_rust, "{} is not a `.rs` fixture", path.display());
        let stem = path.file_stem().and_then(|stem| stem.to_str()).expect("a UTF-8 file stem");
        found.push((stem.to_owned(), read(&path)));
    }
    found.sort();
    assert!(!found.is_empty(), "{FIXTURES}/ holds no fixtures");
    found
}

/// The diagnostic codes that the fixture plants, from its first line.
fn expected_codes(name: &str, text: &str) -> Vec<String> {
    let first = text.lines().next().unwrap_or_default();
    let listed = first.strip_prefix(MARKER).unwrap_or_else(|| {
        panic!("{FIXTURES}/{name}.rs must start with `{MARKER}<code>`, the diagnostic it plants")
    });
    let codes: Vec<String> = listed.split(", ").map(str::to_owned).collect();
    assert!(codes.iter().all(|code| !code.is_empty()), "{FIXTURES}/{name}.rs names an empty code");
    codes
}

/// The lints that need a fixture: those the lint tables switch on, but no `disallowed_<kind>`
/// whose list in `clippy.toml` is empty. Every lint that a style-guide tag names must be one of
/// them, so a tag is always backed by the table and not by a lint's default level.
fn required_lints(manifest: &str, configuration: &str, style_guide: &str) -> BTreeSet<String> {
    let mut required = BTreeSet::new();
    for table in LINT_TABLES {
        required.extend(enabled_lints(manifest, &format!("[workspace.lints.{table}]")));
    }
    for tool in ["clippy", "rustc"] {
        let opening = format!("`[{tool}:");
        for piece in style_guide.split(opening.as_str()).skip(1) {
            let (lint, _rest) = piece.split_once("]`").expect("a tag ends in ]`");
            let is_configured = lint == "<lint>" || required.contains(lint);
            assert!(
                is_configured,
                "the style guide tags `[{tool}:{lint}]`, which no table enables"
            );
        }
    }
    for (list, lint) in BAN_LISTS {
        if banned_paths(configuration, list).is_empty() {
            let _removed = required.remove(lint);
        }
    }
    assert!(required.contains("pedantic"), "the lint tables switch on the pedantic group");
    required
}

/// The lines of the manifest section that `header` opens, up to the next section.
fn section<'a>(manifest: &'a str, header: &str) -> Vec<&'a str> {
    let mut lines = manifest.lines().skip_while(|line| line.trim() != header);
    assert!(lines.next().is_some(), "Cargo.toml has no {header} section");
    lines.take_while(|line| !line.starts_with('[')).collect()
}

/// The lints that the section `header` sets to `warn`, `deny` or `forbid`.
fn enabled_lints(manifest: &str, header: &str) -> Vec<String> {
    let mut enabled = Vec::new();
    for raw in section(manifest, header) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').unwrap_or_else(|| {
            panic!("{header} line `{line}` is not `lint = level`; teach this test its form")
        });
        let name = key.trim();
        let is_name =
            name.chars().all(|character| character.is_ascii_lowercase() || character == '_');
        assert!(is_name, "{header} names the lint `{name}`, which is no lint name");
        if ["\"warn\"", "\"deny\"", "\"forbid\""].iter().any(|level| value.contains(level)) {
            enabled.push(name.to_owned());
        }
    }
    assert!(!enabled.is_empty(), "{header} switches on no lint");
    enabled
}

/// The `path`s of the ban list `list` in `clippy.toml`; none if the list is absent.
fn banned_paths(configuration: &str, list: &str) -> Vec<String> {
    let opening = format!("{list} = [");
    let mut lines = configuration.lines().skip_while(|line| line.trim() != opening);
    if lines.next().is_none() {
        let is_written_otherwise = configuration.lines().any(|line| line.starts_with(list));
        assert!(
            !is_written_otherwise,
            "clippy.toml's {list} does not open with `{opening}` on a line of its own; write it \
             so, or teach this test its form"
        );
        return Vec::new();
    }
    let mut paths = Vec::new();
    for line in lines.take_while(|line| line.trim() != "]") {
        if let Some((_before, after)) = line.split_once("path = \"") {
            let (path, _rest) = after.split_once('"').expect("a path string is closed");
            paths.push(path.to_owned());
        }
    }
    assert!(!paths.is_empty(), "clippy.toml's {list} list holds no path");
    paths
}

/// Runs clippy on a crate of the fixtures, under the root's lint tables and `clippy.toml`, and
/// returns its diagnostics. `--cap-lints=warn` keeps a denied lint from ending the build early.
fn run_clippy(
    root: &Path,
    manifest: &str,
    configuration: &str,
    fixtures: &[(String, String)],
) -> Vec<Diagnostic> {
    let scratch = Scratch(root.join("target").join(format!("clippy-fixtures-{}", process::id())));
    write_crate(&scratch.0, manifest, configuration, fixtures);
    let output = Command::new("cargo")
        .args(["clippy", "--locked", "--offline", "--quiet", "--message-format=json"])
        .arg("--target-dir")
        .arg(scratch.0.join("target"))
        .args(["--", "--cap-lints=warn"])
        .current_dir(&scratch.0)
        .env_remove("RUSTFLAGS")
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "clippy failed on the fixture crate: {stderr}");
    let stdout = String::from_utf8(output.stdout).expect("cargo writes UTF-8 JSON");
    let diagnostics: Vec<Diagnostic> = stdout.lines().filter_map(diagnostic).collect();
    assert!(!diagnostics.is_empty(), "clippy reported nothing on the fixture crate: {stderr}");
    diagnostics
}

/// Writes the fixture crate to `directory`: a manifest with the root's lint tables, a lockfile
/// for `--locked`, `clippy.toml`, and a library with each fixture as a public module.
fn write_crate(
    directory: &Path,
    manifest: &str,
    configuration: &str,
    fixtures: &[(String, String)],
) {
    if directory.exists() {
        fs::remove_dir_all(directory).expect("a stale fixture crate is removable");
    }
    fs::create_dir_all(directory.join("src")).expect("target/ is writable");
    let edition = section(manifest, "[workspace.package]")
        .into_iter()
        .find_map(|line| line.strip_prefix("edition = "))
        .expect("[workspace.package] sets the edition");
    let lint_tables: Vec<String> = LINT_TABLES
        .iter()
        .map(|table| {
            let lines = section(manifest, &format!("[workspace.lints.{table}]"));
            format!("\n[lints.{table}]\n{}\n", lines.join("\n"))
        })
        .collect();
    let crate_manifest = format!(
        "[package]\nname = \"clippy-fixtures\"\nversion = \"0.0.0\"\nedition = {edition}\n\
         publish = false\n\n# Not a member of the nami workspace.\n[workspace]\n{}",
        lint_tables.concat()
    );
    let lockfile = "version = 4\n\n[[package]]\nname = \"clippy-fixtures\"\nversion = \"0.0.0\"\n";
    let modules: Vec<String> = fixtures
        .iter()
        .map(|(name, _text)| format!("/// The fixture `{name}.rs`.\npub mod {name};\n"))
        .collect();
    let library = format!("//! Planted violations, one module per lint.\n{}", modules.concat());
    for (name, text) in fixtures {
        let file = directory.join(planted_file(name));
        let parent = file.parent().expect("a planted file is in a directory");
        fs::create_dir_all(parent).expect("the fixture crate is writable");
        fs::write(file, text).expect("writable");
    }
    let files = [
        ("Cargo.toml", crate_manifest.as_str()),
        ("Cargo.lock", lockfile),
        ("clippy.toml", configuration),
        ("src/lib.rs", library.as_str()),
    ];
    for (relative, text) in files {
        fs::write(directory.join(relative), text).expect("the fixture crate is writable");
    }
    assert!(directory.join("src/lib.rs").is_file(), "the fixture crate has its library");
}

/// The diagnostic in one line of cargo's JSON output, if the line holds one with a code and a
/// primary span.
fn diagnostic(line: &str) -> Option<Diagnostic> {
    let value = json::parse(line).ok()?;
    if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
        return None;
    }
    let message = value.get("message")?;
    let code = message.get("code")?.get("code")?.as_str()?;
    let spans = message.get("spans")?.as_array()?;
    let primary =
        spans.iter().find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true))?;
    let Value::Number(line_start) = primary.get("line_start")? else {
        return None;
    };
    Some(Diagnostic {
        code: code.to_owned(),
        file: primary.get("file_name")?.as_str()?.to_owned(),
        line: line_start.parse().ok()?,
        message: message.get("message")?.as_str()?.to_owned(),
    })
}
