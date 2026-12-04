//! The key of a mutant's outcome: what decides it, as far as the mutated function shows.
//!
//! A key is the SHA-256 digest of these fields, each after its length:
//!
//! - the environment ([`environment`]): the recipe's version [`RECIPE`], the settings that the
//!   workflow runs cargo-mutants with (its arguments), and the fingerprint of each of the
//!   [`ENVIRONMENT_INPUTS`], as the ratchet takes it (ADR-20261204-1241);
//! - the mutated package's name and the text of its `Cargo.toml`;
//! - the mutated file's path, the function's name and return type, and the text of the lines that
//!   the function spans, its attributes and doc comments included;
//! - the mutation: its genre, its replacement, and its span, with lines counted from the function's
//!   first line, so that a function that only moved keeps its keys;
//! - how many mutants with the same fields come before it in the listing, so that equal fields give
//!   distinct keys. A listing in which two keys still collide is refused ([`mutants`]).
//!
//! A stored outcome stands in for a test, so the key is a digest that resists a collision made
//! on purpose, as the ratchet's outcome key is ([`crate::ratchet::digest`], ADR-20261204-1241).
//!
//! The tests that run against a mutant are not in the key: cargo-mutants runs the package's
//! whole suite against each mutant, and that suite and the files it reads change in most
//! merges, so a key on them would leave nothing to reuse. Nor is the rest of the package's code,
//! which the function calls or which calls it. The store's revalidation bounds what those changes
//! can hide ([`super::plan`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use std::{fmt, fs};

use crate::json::Value;
use crate::ratchet::digest::sha256;
use crate::ratchet::reuse::{self, field};

/// The version of the recipe; a change to what goes into a key changes it, and so every key.
pub(crate) const RECIPE: &str = "nami mutants key 1";

/// The inputs, relative to the root, that go into every key, in the form that
/// [`reuse::input_fingerprint`] takes (a directory ends in `/`): the configuration of cargo,
/// cargo-mutants (`.cargo/`) and nextest (`.config/`), the CI setup that pins the tools, the
/// locked dependencies, the workspace's manifest and the toolchain. They decide how every
/// mutant is built and tested.
///
/// The ratchet's inputs of the root workspace are the whole tree ([`reuse::inputs_of`],
/// ADR-20261204-1241), because xtask's tests read workflows, ADRs and fixtures; a key on them
/// would change in nearly every merge. The files the tests read belong with the tests, which
/// are not in the key either: the revalidation bounds what they change ([`super::plan`]).
pub(crate) const ENVIRONMENT_INPUTS: [&str; 6] = [
    ".cargo/",
    ".config/",
    ".github/actions/setup/",
    "Cargo.lock",
    "Cargo.toml",
    "rust-toolchain.toml",
];

/// The deepest directory of a mutated file below the root that is searched for its package's
/// `Cargo.toml`.
const DEPTH_MAX: u32 = 32;

/// A SHA-256 digest.
pub type Digest = [u8; 32];

/// The key of one mutant's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub Digest);

impl Key {
    /// A key whose last eight bytes are `number`, for tests that need distinct keys.
    #[cfg(test)]
    pub(crate) fn numbered(number: u64) -> Self {
        let mut digest = [0; 32];
        let (_, last) = digest.split_at_mut(24);
        last.copy_from_slice(&number.to_be_bytes());
        Self(digest)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for Key {
    type Err = String;

    /// Reads the 64 lowercase hexadecimal digits that [`Key`]'s `Display` writes.
    fn from_str(text: &str) -> Result<Self, String> {
        let digits =
            text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if !digits {
            return Err(format!("`{text}` is not a key of 64 lowercase hexadecimal digits"));
        }
        let mut digest = [0; 32];
        for (byte, bytes) in digest.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
            let pair = str::from_utf8(bytes).map_err(|error| format!("`{text}`: {error}"))?;
            *byte = u8::from_str_radix(pair, 16).map_err(|error| format!("`{text}`: {error}"))?;
        }
        let key = Self(digest);
        assert_eq!(key.to_string(), text, "a key reads back as it was written");
        Ok(key)
    }
}

/// One mutant of cargo-mutants' listing, with its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    /// The name that `cargo mutants --list` shows, `path:line:column: what`.
    pub name: String,
    /// The mutated file, relative to the workspace's root.
    pub file: String,
    /// The key of its outcome.
    pub key: Key,
    /// Whether cargo-mutants 27.1 tests it whatever `--re` says: a deletion of a field from a
    /// struct expression (genre `StructField`), which `--file` alone limits.
    pub unfiltered: bool,
}

/// The digest of the environment: [`RECIPE`], `settings` and the [`ENVIRONMENT_INPUTS`].
///
/// Each input below `root` counts by its fingerprint as the ratchet takes it
/// ([`reuse::input_fingerprint`]): a directory's tree, a file's bytes, or a marker for an input
/// that is absent.
///
/// # Errors
///
/// Returns an error if one of the inputs exists but cannot be read.
pub fn environment(root: &Path, settings: &str) -> Result<Digest, String> {
    assert!(!settings.trim().is_empty(), "the settings name cargo-mutants' arguments");
    let mut message = Vec::new();
    field(&mut message, RECIPE.as_bytes());
    field(&mut message, settings.as_bytes());
    let mut expected = 16 + RECIPE.len() + settings.len();
    for input in ENVIRONMENT_INPUTS {
        let fingerprint = reuse::input_fingerprint(root, input)?;
        field(&mut message, input.as_bytes());
        field(&mut message, fingerprint.as_bytes());
        expected += 16 + input.len() + fingerprint.len();
    }
    assert_eq!(
        message.len(),
        expected,
        "the recipe, the settings and each input's path and fingerprint, each after its length"
    );
    Ok(sha256(&message))
}

/// The string `key` of the JSON object `value`.
fn text<'v>(value: &'v Value, key: &str) -> Result<&'v str, String> {
    let found = value.get(key).and_then(Value::as_str);
    found.ok_or_else(|| format!("the field `{key}` is missing or not a string"))
}

/// The number `key` of the JSON object `value`, which must fit a `u32`.
fn number(value: &Value, key: &str) -> Result<u32, String> {
    let Some(Value::Number(digits)) = value.get(key) else {
        return Err(format!("the field `{key}` is missing or not a number"));
    };
    let parsed = digits.parse::<u32>().map_err(|error| format!("`{key}` {digits}: {error}"))?;
    assert_eq!(parsed.to_string(), *digits, "the number is written in its plain form");
    Ok(parsed)
}

/// A span's `(start line, start column, end line, end column)`.
fn span(value: &Value) -> Result<[u32; 4], String> {
    let span = value.get("span").ok_or("the field `span` is missing")?;
    let start = span.get("start").ok_or("the span has no `start`")?;
    let end = span.get("end").ok_or("the span has no `end`")?;
    let found = [
        number(start, "line")?,
        number(start, "column")?,
        number(end, "line")?,
        number(end, "column")?,
    ];
    if found[0] == 0 || found[2] < found[0] {
        return Err(format!("the span {found:?} does not run forward from line 1 or later"));
    }
    Ok(found)
}

/// The text of the lines `first` to `last` of `source`, counted from 1.
fn lines(source: &str, first: u32, last: u32) -> Result<String, String> {
    assert!(first >= 1 && first <= last, "the lines {first} to {last} run forward from line 1");
    let skip = usize::try_from(first - 1).expect("a line number fits usize");
    let take = usize::try_from(last - first + 1).expect("a line count fits usize");
    let found: Vec<&str> = source.lines().skip(skip).take(take).collect();
    if found.len() != take {
        return Err(format!("the file has no lines {first} to {last}"));
    }
    Ok(found.join("\n"))
}

/// The path below `root` of the `Cargo.toml` of the package that holds `file`, relative to
/// `root`: the nearest directory above it that has one.
fn package_manifest(root: &Path, file: &str) -> Result<PathBuf, String> {
    let mut directory = Path::new(file).parent();
    for _ in 0..DEPTH_MAX {
        let Some(current) = directory else {
            break;
        };
        let manifest = current.join("Cargo.toml");
        if root.join(&manifest).is_file() {
            assert!(manifest.is_relative(), "the manifest's path is below the root");
            return Ok(manifest);
        }
        directory = current.parent();
    }
    Err(format!("no Cargo.toml in the {DEPTH_MAX} directories above {file}"))
}

/// Cached reads of the workspace's files, so that each is read once per listing.
struct Files<'r> {
    /// The workspace's root.
    root: &'r Path,
    /// The text of each file read so far, sources and manifests, by its path below the root.
    texts: BTreeMap<PathBuf, String>,
}

impl Files<'_> {
    /// The text of the file `relative` below the root, which must not be empty: a file with
    /// mutants has code, and a package's manifest names the package.
    fn read(&mut self, relative: &Path) -> Result<&str, String> {
        assert!(relative.is_relative(), "{} is below the root", relative.display());
        if !self.texts.contains_key(relative) {
            let path = self.root.join(relative);
            let read = fs::read_to_string(&path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            if read.trim().is_empty() {
                return Err(format!("{} is empty", path.display()));
            }
            let _none = self.texts.insert(relative.to_path_buf(), read);
        }
        let found = self.texts.get(relative).expect("the file was just read");
        assert!(!found.trim().is_empty(), "only files with text are cached");
        Ok(found)
    }

    /// The text of the manifest of the package that holds `file`.
    fn manifest(&mut self, file: &str) -> Result<&str, String> {
        let manifest = package_manifest(self.root, file)?;
        let found = self.read(&manifest)?;
        if !found.lines().any(|line| line.trim() == "[package]") {
            return Err(format!("{} declares no [package]", manifest.display()));
        }
        Ok(found)
    }
}

/// The fields of the key of one entry of the listing, before its occurrence is counted.
fn base_message(
    files: &mut Files<'_>,
    entry: &Value,
    environment: &Digest,
) -> Result<Vec<u8>, String> {
    let file = text(entry, "file")?;
    let below_root =
        Path::new(file).components().all(|component| matches!(component, Component::Normal(_)));
    if !below_root {
        return Err(format!("the file `{file}` is not a plain path below the root"));
    }
    let function = entry.get("function").ok_or("the field `function` is missing")?;
    let [first, _, last, _] = span(function)?;
    let [start_line, start_column, end_line, end_column] = span(entry)?;
    if start_line < first || end_line > last {
        return Err(format!("the mutation's lines are outside its function's {first} to {last}"));
    }
    let mut message = Vec::new();
    field(&mut message, environment);
    field(&mut message, text(entry, "package")?.as_bytes());
    field(&mut message, files.manifest(file)?.as_bytes());
    field(&mut message, file.as_bytes());
    field(&mut message, text(function, "function_name")?.as_bytes());
    field(&mut message, text(function, "return_type")?.as_bytes());
    field(&mut message, lines(files.read(Path::new(file))?, first, last)?.as_bytes());
    field(&mut message, text(entry, "genre")?.as_bytes());
    field(&mut message, text(entry, "replacement")?.as_bytes());
    for position in [start_line - first, start_column, end_line - first, end_column] {
        field(&mut message, &position.to_be_bytes());
    }
    assert!(
        message.len() >= 13 * 8 + environment.len() + 4 * 4,
        "thirteen fields, each after its length: the environment, eight texts and four positions"
    );
    Ok(message)
}

/// The mutants of `listing`, the JSON array that `cargo mutants --list --json` prints for the
/// tree at `root`, each with its key under `environment`, in the listing's order.
///
/// # Errors
///
/// Returns an error if the listing is not an array of mutants as cargo-mutants 27 writes them,
/// a mutated file or its package's manifest cannot be read, or two mutants share a name or,
/// by a hash collision, a key: the plan and the record tell mutants apart by both.
pub fn mutants(root: &Path, listing: &Value, environment: Digest) -> Result<Vec<Mutant>, String> {
    let entries = listing.as_array().ok_or("the listing is not a JSON array")?;
    let mut files = Files { root, texts: BTreeMap::new() };
    let mut seen: BTreeMap<Digest, u32> = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut found = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = text(entry, "name")?;
        let mut message = base_message(&mut files, entry, &environment)
            .map_err(|error| format!("{name}: {error}"))?;
        let occurrence = seen.entry(sha256(&message)).or_insert(0);
        field(&mut message, &occurrence.to_be_bytes());
        let key = Key(sha256(&message));
        *occurrence += 1;
        if name.contains(['\t', '\n', '\r']) {
            return Err(format!("the mutant name `{name}` holds a tab or a line break"));
        }
        if !names.insert(name) || !keys.insert(key) {
            return Err(format!("the name `{name}` or its key {key} comes twice in the listing"));
        }
        let file = text(entry, "file")?.to_owned();
        let unfiltered = text(entry, "genre")? == "StructField";
        found.push(Mutant { name: name.to_owned(), file, key, unfiltered });
    }
    assert_eq!(found.len(), entries.len(), "one mutant per entry of the listing");
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::{fs, slice};

    use super::{ENVIRONMENT_INPUTS, Key, environment, mutants};
    use crate::json;
    use crate::tidy::scratch::Scratch;

    /// The source of `lib.rs` in the scratch workspace: one function on lines 3 to 5.
    const SOURCE: &str =
        "//! A crate.\n\n/// Adds.\npub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n";

    /// A workspace with a package `p` whose `src/lib.rs` is `source`.
    fn workspace(name: &str, source: &str) -> Scratch {
        let tree = Scratch::new(&format!("mutants-key-{name}"));
        tree.write("Cargo.toml", "[workspace]\n");
        tree.write("Cargo.lock", "lock\n");
        tree.write("p/Cargo.toml", "[package]\nname = \"p\"\n");
        tree.write("p/src/lib.rs", source);
        assert!(tree.root().join("p/src/lib.rs").is_file(), "the workspace has its source");
        tree
    }

    /// A listing entry for `p/src/lib.rs`, its function on the lines `function` and the
    /// mutation at the line and column `at`.
    fn entry(name: &str, function: (u32, u32), at: (u32, u32), replacement: &str) -> String {
        let (first, last) = function;
        let (line, column) = at;
        let function_span = span_json((first, 1), (last, 2));
        let span = span_json((line, column), (line, column + 1));
        format!(
            r#"{{"name": "{name}", "package": "p", "file": "p/src/lib.rs",
            "genre": "BinaryOperator", "replacement": "{replacement}",
            "function": {{"function_name": "add", "return_type": "-> u32",
              "span": {function_span}}},
            "span": {span}}}"#
        )
    }

    /// A span from `start` to `end`, each a line and a column, as cargo-mutants writes it.
    fn span_json(start: (u32, u32), end: (u32, u32)) -> String {
        let point =
            |(line, column): (u32, u32)| format!(r#"{{"line": {line}, "column": {column}}}"#);
        format!(r#"{{"start": {}, "end": {}}}"#, point(start), point(end))
    }

    /// The keys of the listing of `entries` in the workspace at `root`.
    fn keys(root: &Path, entries: &[String]) -> Vec<Key> {
        let listing = json::parse(&format!("[{}]", entries.join(","))).expect("valid JSON");
        let environment = environment(root, "cargo-mutants 27.1.0 --test-tool nextest")
            .expect("the environment is readable");
        let found = mutants(root, &listing, environment).expect("the listing is readable");
        assert_eq!(found.len(), entries.len(), "one mutant per entry");
        found.iter().map(|mutant| mutant.key).collect()
    }

    // Goal: keys round-trip through their text, and malformed text is refused.
    #[test]
    fn a_key_prints_and_reads_as_sixty_four_hexadecimal_digits() {
        let key = Key::numbered(0x00AB_CDEF_0123_4567);
        let text = format!("{}00abcdef01234567", "0".repeat(48));
        assert_eq!(key.to_string(), text);
        assert_eq!(text.parse::<Key>(), Ok(key));
        let upper = text.to_uppercase().replace('0', "F");
        let other = text.replace('7', "g");
        let long = format!("{text}0");
        for wrong in ["abc", &text[1..], &upper, &other, &long, ""] {
            assert!(wrong.parse::<Key>().is_err(), "`{wrong}` is not a key");
        }
    }

    // Goal: lines added above a function keep its keys; a changed body or doc comment does not.
    #[test]
    fn a_function_that_moves_keeps_its_keys_and_one_that_changes_does_not() {
        let first = workspace("moves", SOURCE);
        let mutant = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        let before = keys(first.root(), &[mutant]);
        let moved = workspace("moved", &format!("\n\n{SOURCE}"));
        let shifted = entry("p/src/lib.rs:7:7: replace + with -", (5, 8), (7, 7), "-");
        assert_eq!(keys(moved.root(), &[shifted]), before, "moving the function keeps its key");
        let changed = workspace("changed", &SOURCE.replace("a + b", "b + a"));
        let same_place = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        assert_ne!(keys(changed.root(), &[same_place]), before, "a changed body changes the key");
        let documented = workspace("documented", &SOURCE.replace("/// Adds.", "/// Sums."));
        let same_again = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        assert_ne!(keys(documented.root(), &[same_again]), before, "the doc comment is in the key");
    }

    // Goal: each environment file, the package manifest and the replacement change the key.
    #[test]
    fn the_mutation_and_the_environment_are_in_the_key() {
        let scratch = workspace("mutation", SOURCE);
        let minus = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        let times = entry("p/src/lib.rs:5:7: replace + with *", (3, 6), (5, 7), "*");
        let found = keys(scratch.root(), &[minus.clone(), times]);
        assert_ne!(found.first(), found.get(1), "another replacement is another key");
        for input in ENVIRONMENT_INPUTS {
            // A file inside a directory input, or the file input itself.
            let file =
                if input.ends_with('/') { format!("{input}probe") } else { input.to_owned() };
            let path = scratch.root().join(&file);
            let old = fs::read(&path).ok();
            fs::create_dir_all(path.parent().expect("a parent")).expect("writable");
            fs::write(&path, "changed\n").expect("writable");
            assert_ne!(
                keys(scratch.root(), slice::from_ref(&minus)).first(),
                found.first(),
                "{file} counts"
            );
            match old {
                Some(bytes) => fs::write(&path, bytes).expect("writable"),
                None if input.ends_with('/') => {
                    fs::remove_dir_all(scratch.root().join(input)).expect("removable");
                }
                None => fs::remove_file(&path).expect("removable"),
            }
            assert_eq!(
                keys(scratch.root(), slice::from_ref(&minus)).first(),
                found.first(),
                "{file} restored"
            );
        }
        fs::write(scratch.root().join("p/Cargo.toml"), "[package]\nname = \"q\"\n")
            .expect("writable");
        assert_ne!(
            keys(scratch.root(), &[minus]).first(),
            found.first(),
            "the package manifest counts"
        );
    }

    // Goal: every environment input is there in the workspace, as a directory or a file as its
    // form says, so a renamed file cannot drop out of the key as an absent input.
    #[test]
    fn every_environment_input_is_in_the_workspace() {
        let root = crate::workspace_root();
        assert!(ENVIRONMENT_INPUTS.is_sorted(), "keep the inputs sorted");
        for input in ENVIRONMENT_INPUTS {
            let path = root.join(input.trim_end_matches('/'));
            let kind = if input.ends_with('/') { path.is_dir() } else { path.is_file() };
            assert!(kind, "{input} is in the workspace as its form says");
        }
        assert!(
            !ENVIRONMENT_INPUTS.iter().any(|input| input.starts_with("xtask")),
            "the package's own code is keyed function by function, not as an environment input"
        );
    }

    // Goal: a mutation on its function's first or last line fits; one before the function, or a
    // function that starts on line 0, is refused.
    #[test]
    fn a_mutation_fits_its_function_up_to_its_first_and_last_lines() {
        let scratch = workspace("bounds", SOURCE);
        let environment = environment(scratch.root(), "settings").expect("readable");
        let fits = |one: &str| {
            let listing = json::parse(&format!("[{one}]")).expect("valid JSON");
            mutants(scratch.root(), &listing, environment).is_ok()
        };
        assert!(fits(&entry("p/src/lib.rs:3:1: x", (3, 6), (3, 1), "-")), "the first line");
        assert!(fits(&entry("p/src/lib.rs:6:1: x", (3, 6), (6, 1), "-")), "the last line");
        assert!(!fits(&entry("p/src/lib.rs:2:1: x", (3, 6), (2, 1), "-")), "before the function");
        assert!(!fits(&entry("p/src/lib.rs:5:7: x", (0, 6), (5, 7), "-")), "a function at line 0");
    }

    // Goal: two identical entries in one listing never share a key.
    #[test]
    fn equal_mutants_in_one_listing_get_distinct_keys() {
        let scratch = workspace("equal", SOURCE);
        let mutant = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        let twin = mutant.replace("replace + with -\"", "replace + with - (twin)\"");
        let found = keys(scratch.root(), &[mutant.clone(), twin]);
        assert_ne!(found.first(), found.get(1), "the second occurrence has a key of its own");
    }

    // Goal: entries that do not match the tree or the format are errors, not keys.
    #[test]
    fn a_listing_that_does_not_fit_the_tree_is_refused() {
        let scratch = workspace("refused", SOURCE);
        let environment = environment(scratch.root(), "settings").expect("readable");
        let outside = entry("p/src/lib.rs:9:7: replace + with -", (3, 6), (9, 7), "-");
        let beyond = entry("p/src/lib.rs:5:7: replace + with -", (3, 60), (5, 7), "-");
        let tabbed = entry(r"p/src/lib.rs:5:7:\treplace", (3, 6), (5, 7), "-");
        let plain = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        let absolute = plain.replace("\"file\": \"p/", "\"file\": \"/p/");
        let upward = plain.replace("\"file\": \"p/", "\"file\": \"../p/");
        let wrongs = [outside, beyond, tabbed, absolute, upward].map(|one| format!("[{one}]"));
        for wrong in ["{}".to_owned()].into_iter().chain(wrongs) {
            let listing = json::parse(&wrong).expect("valid JSON");
            assert!(mutants(scratch.root(), &listing, environment).is_err(), "refused: {wrong}");
        }
        let missing =
            entry("p/src/lib.rs:5:7: x", (3, 6), (5, 7), "-").replace("\"genre\"", "\"kind\"");
        let listing = json::parse(&format!("[{missing}]")).expect("valid JSON");
        assert!(
            mutants(scratch.root(), &listing, environment).is_err(),
            "a missing field is refused"
        );
        let same = entry("p/src/lib.rs:5:7: replace + with -", (3, 6), (5, 7), "-");
        let twice = json::parse(&format!("[{same}, {same}]")).expect("valid JSON");
        assert!(mutants(scratch.root(), &twice, environment).is_err(), "a name comes once");
        let single = json::parse(&format!("[{same}]")).expect("valid JSON");
        assert!(mutants(scratch.root(), &single, environment).is_ok(), "the entry itself fits");
        scratch.write("p/Cargo.toml", "[workspace]\n");
        assert!(
            mutants(scratch.root(), &single, environment).is_err(),
            "a manifest without [package]"
        );
    }
}
