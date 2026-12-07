//! Bazel's test wrappers in `bazel/` give each test program the hermetic environment of
//! `bazel/hermetic.sh` (ADR-20261206-1406). This runs them under cargo on a fake runfiles tree,
//! with fake pinned trees and a script as the test, which records what it sees:
//!
//! - `xtask_test.sh` and `checkout_test.sh` copy the declared data into a fresh scratch directory
//!   below the scratch parent they are given, dereferenced and with the files' modes and times, and
//!   leave out their binaries; a declared link that points nowhere fails;
//! - the test's `PATH` is one directory below `$TEST_TMPDIR`, holding the base programs that
//!   `HERMETIC_BASE` lists for Linux, found on the caller's `PATH`, and the pinned tools; nothing
//!   of the caller's `PATH` or environment reaches it;
//! - rustup's and cargo's homes lie below the scratch directory, and the wrapper fails, naming the
//!   file, when a cargo configuration lies above it;
//! - `crate_test.sh` gives a crate's test an empty `PATH`, and a doc test the base;
//! - `cargo_package.bzl` gives taskui's tests, on Linux, the environment that loads the pinned
//!   lavapipe driver and fonts, and no other package's tests get it: read as text; taskui's doc
//!   test, which cannot get it, has nothing that rustdoc could run as a doc example: no fenced or
//!   indented code block in a line doc comment, no block doc comment, no attribute that sets `doc`.
//!
//! This test runs on Linux, with its pinned trees. On macOS the Bazel gate runs the wrappers
//! themselves (ADR-20261206-1406, point 5).
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};
use std::{env, fs, process};

/// The file that lists the base programs and builds the environment.
const HERMETIC: &str = "bazel/hermetic.sh";

/// The macro that defines each package's tests, and taskui's test environment.
const CARGO_PACKAGE: &str = "bazel/cargo_package.bzl";

/// The sources of taskui, whose doc comments hold no code block.
const TASKUI_SOURCES: &str = "apps/taskui/src";

/// The fake test, which serves as the test binary and the xtask binary alike. It lists one test,
/// and the test records where it ran, its arguments, a copy of its working directory, its
/// variables, where each program resolves and every cargo configuration cargo would read.
const FAKE_TEST: &str = r#"
if [[ "${1:-}" == --list ]]; then
  echo "copies: test"
  exit 0
fi
printf '%s\n' "$PWD" > "$TEST_TMPDIR/ran-in"
printf '%s\n' "$*" > "$TEST_TMPDIR/arguments"
cp -a "$PWD" "$TEST_TMPDIR/seen"
{
  for variable in PATH HOME RUSTUP_HOME CARGO_HOME RUSTC_WRAPPER NAMI_DECOY; do
    if [[ -v "$variable" ]]; then
      printf '%s=%s\n' "$variable" "${!variable}"
    fi
  done
  for program in git openssl bash cpio cargo rustfmt rustup cargo-nextest; do
    printf 'program:%s=%s\n' "$program" "$(command -v "$program")"
  done
  directory="$PWD"
  while [[ "$directory" != / ]]; do
    directory="$(dirname "$directory")"
    for name in "${directory%/}/.cargo/config" "${directory%/}/.cargo/config.toml" \
      "$CARGO_HOME/config" "$CARGO_HOME/config.toml"; do
      if [[ -e "$name" ]]; then
        printf 'cargo-configuration=%s\n' "$name"
      fi
    done
  done
  printf 'home-entries=%s\n' "$(ls -A "$HOME" | wc -l)"
  for toolchain in "$RUSTUP_HOME"/toolchains/*; do
    printf 'toolchain=%s\n' "$(readlink -f "$toolchain")"
  done
} > "$TEST_TMPDIR/record"
echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
"#;

/// The fake crate test, for an empty `PATH`: only bash's builtins.
const FAKE_CRATE_TEST: &str = r#"
printf 'PATH=%s\nprogram:sed=%s\n' "$PATH" "$(command -v sed)" > "$TEST_TMPDIR/record"
"#;

/// The fake test binary, the fake xtask binary and the fake crate test, relative to the
/// runfiles.
const TEST_BINARY: &str = "xtask/fake_test";
const XTASK_BINARY: &str = "xtask/xtask";
const CRATE_TEST: &str = "crate/fake_test";

/// The declared data of the fake runfiles tree, besides `bazel/hermetic.sh`, which links to the
/// checkout's. Bazel's runfiles are symlinks: `linked/data.txt` links to a file and `tree` to a
/// directory outside the tree, whose `tree/deep` is read-only.
const DECLARED: &[&str] = &[
    "Cargo.toml",
    "bazel/run.sh",
    "docs/a file.md",
    "docs/read-only.md",
    "linked/data.txt",
    "tree/deep/file.txt",
    "tree/deep/other.txt",
    "xtask/Cargo.toml",
];

/// Every file of the fake tree but `bazel/hermetic.sh` has this modification time, long past.
const MODIFIED_SECONDS: u64 = 1_000_000_000;

/// The most directories a walk of a scratch tree visits.
const WALK_DIRECTORIES_MAX: u32 = 64;

/// The fake toolchain in the fake rustup home.
const TOOLCHAIN: &str = "1.0.0-x86_64-unknown-linux-gnu";

// Goal: both wrappers copy every declared file, dereferenced and with its mode and time, and run
// the fake test in the copy below the scratch parent, with no program on `PATH` but links to the
// base programs.
#[test]
fn the_wrappers_copy_with_only_the_base_programs() {
    let fake = Fake::new("copy");
    let parent = fake.scratch_parent("parent");
    let test =
        fake.call("xtask_test.sh", "xtask", fake.arguments(&parent, &[TEST_BINARY, XTASK_BINARY]));
    let output = fake.run_ok(&test);
    assert!(output.contains("test result: ok. 1 passed; 0 failed"), "the fake test ran: {output}");
    let mut declared = DECLARED.to_vec();
    // `xtask_test.sh` leaves out both binaries, `checkout_test.sh` only the tool it runs.
    declared.push(CRATE_TEST);
    assert_copied(&fake.runfiles, &test.test_tmpdir.join("seen"), &declared);
    assert_ran_below(&test.test_tmpdir, &parent);

    let positional = [XTASK_BINARY, "tidy", "--part", "sources"];
    let tool = fake.call("checkout_test.sh", "checkout", fake.arguments(&parent, &positional));
    let _output = fake.run_ok(&tool);
    declared.push(TEST_BINARY);
    assert_copied(&fake.runfiles, &tool.test_tmpdir.join("seen"), &declared);
    assert_ran_below(&tool.test_tmpdir, &parent);
    let recorded = read(&tool.test_tmpdir.join("arguments"));
    assert_eq!(recorded.trim_end(), "tidy --part sources", "the tool gets its arguments");
    fake.remove();
}

// Goal: the test's `PATH` is exactly the wrapper's one directory below `$TEST_TMPDIR`: git
// resolves into the pinned tree, bash to the base's, and neither the caller's decoys nor its
// variables reach the test; `HOME` is empty, below `$TEST_TMPDIR`.
#[test]
fn a_test_sees_only_the_pinned_tools_and_the_base() {
    let fake = Fake::new("pinned");
    let decoys = fake.scratch.join("decoys");
    for program in ["git", "openssl", "cpio", "bash"] {
        fake.script(&decoys.join(program), "echo decoy");
    }
    let path = env::join_paths([&fake.base, &decoys]).expect("the PATH joins");
    let parent = fake.scratch_parent("parent");
    let mut test =
        fake.call("xtask_test.sh", "xtask", fake.arguments(&parent, &[TEST_BINARY, XTASK_BINARY]));
    test.environment = vec![("PATH", path), ("NAMI_DECOY", OsString::from("from the caller"))];
    let _output = fake.run_ok(&test);
    let test_tmpdir = &test.test_tmpdir;
    let record = Record::read(test_tmpdir);

    let bin = test_tmpdir.join("bin");
    assert_eq!(record.value("PATH"), Some(bin.to_string_lossy().as_ref()), "one directory");
    assert_eq!(record.value("NAMI_DECOY"), None, "no variable of the caller reaches the test");
    assert_eq!(canonical(record.program("git")), canonical(&fake.trees.git), "the pinned git");
    let base_bash = fake.base.join("bash");
    assert_eq!(canonical(record.program("bash")), canonical(&base_bash), "the base's bash");
    for missing in ["openssl", "cpio"] {
        assert_eq!(record.program(missing), "", "{missing} resolves nowhere");
    }
    let home = Path::new(record.value("HOME").expect("HOME is set"));
    assert!(home.starts_with(test_tmpdir), "HOME {} is below TEST_TMPDIR", home.display());
    assert_eq!(record.value("home-entries"), Some("0"), "HOME is empty");
    fake.remove();
}

// Goal: cargo, rustfmt and rustup are the pinned rustup, cargo-nextest the pinned nextest; the
// homes lie below the wrapper's scratch directory, the rustup home holds the pinned toolchain,
// and the caller's RUSTC_WRAPPER and homes do not reach the test.
#[test]
fn rust_tools_come_from_the_pinned_toolchains() {
    let fake = Fake::new("rust");
    let parent = fake.scratch_parent("parent");
    let mut test =
        fake.call("xtask_test.sh", "xtask", fake.arguments(&parent, &[TEST_BINARY, XTASK_BINARY]));
    test.environment = vec![
        ("RUSTC_WRAPPER", OsString::from("/nonexistent/sccache")),
        ("CARGO_HOME", OsString::from("/nonexistent/cargo-home")),
        ("RUSTUP_HOME", OsString::from("/nonexistent/rustup-home")),
    ];
    let _output = fake.run_ok(&test);
    let record = Record::read(&test.test_tmpdir);

    for proxy in ["cargo", "rustfmt", "rustup"] {
        let found = canonical(record.program(proxy));
        assert_eq!(found, canonical(&fake.trees.rustup), "{proxy} is the pinned rustup");
    }
    let nextest = canonical(record.program("cargo-nextest"));
    assert_eq!(nextest, canonical(&fake.trees.nextest), "cargo-nextest is the pinned one");
    assert_eq!(record.value("RUSTC_WRAPPER"), None, "the caller's RUSTC_WRAPPER is unset");
    let ran_in = PathBuf::from(read(&test.test_tmpdir.join("ran-in")).trim_end());
    let scratch = ran_in.parent().expect("the copy lies in the scratch directory");
    assert!(scratch.starts_with(&parent), "the scratch directory is below its parent");
    for home in ["CARGO_HOME", "RUSTUP_HOME"] {
        let value = Path::new(record.value(home).expect("the home is set"));
        assert!(value.starts_with(scratch), "{home} {} is below the scratch", value.display());
    }
    // The rustup home holds exactly the pinned toolchain, linked to its tree.
    let toolchain = canonical(&fake.trees.toolchain);
    let toolchains = record.values("toolchain");
    assert_eq!(toolchains, vec![toolchain.to_string_lossy().as_ref()], "the pinned toolchain");
    assert!(!scratch.exists(), "the wrapper removes its scratch directory at the end");
    fake.remove();
}

// Goal: a cargo configuration above `HOME` and `TEST_TMPDIR` never reaches the test, which runs
// below its own scratch parent; and a scratch parent below such a configuration fails, naming it.
// Nothing is written outside this test's own scratch directory.
#[test]
fn no_cargo_configuration_from_the_host_reaches_a_test() {
    let fake = Fake::new("configuration");
    let host = fake.scratch.join("host");
    let configuration = host.join(".cargo/config.toml");
    write(&configuration, "[build]\nrustc-wrapper = \"/nonexistent/sccache\"\n", 0o644);
    let parent = fake.scratch_parent("parent");
    let mut test =
        fake.call("xtask_test.sh", "xtask", fake.arguments(&parent, &[TEST_BINARY, XTASK_BINARY]));
    test.test_tmpdir = host.join("test-tmpdir");
    test.environment = vec![("HOME", host.join("home").into_os_string())];
    let _output = fake.run_ok(&test);
    let record = Record::read(&test.test_tmpdir);
    assert_eq!(record.values("cargo-configuration"), Vec::<&str>::new(), "no configuration");

    let inside = host.join("parent");
    fs::create_dir_all(&inside).expect("the scratch parent is writable");
    let mut below =
        fake.call("xtask_test.sh", "below", fake.arguments(&inside, &[TEST_BINARY, XTASK_BINARY]));
    below.test_tmpdir = host.join("refused");
    let refused = fake.run(&below);
    assert!(!refused.status.success(), "a configuration above the scratch directory fails");
    let named = configuration.to_string_lossy();
    assert!(text(&refused).contains(named.as_ref()), "it names {named}: {}", text(&refused));
    let left = fs::read_dir(&inside).expect("the parent is readable").count();
    assert_eq!(left, 0, "the refused scratch directory is removed");
    fake.remove();
}

// Goal: a declared file whose link points nowhere fails both wrappers, naming it, instead of
// being left out of the copy.
#[test]
fn a_declared_link_that_points_nowhere_fails() {
    let fake = Fake::new("dangling");
    let gone = fake.runfiles.join("docs/gone.md");
    symlink(fake.scratch.join("missing.md"), &gone).expect("a dangling link");
    assert!(!gone.exists(), "the link points nowhere");
    let parent = fake.scratch_parent("parent");
    let runs = [
        ("xtask_test.sh", vec![TEST_BINARY, XTASK_BINARY]),
        ("checkout_test.sh", vec![XTASK_BINARY, "tidy"]),
    ];
    for (wrapper, positional) in runs {
        let output = fake.run(&fake.call(wrapper, wrapper, fake.arguments(&parent, &positional)));
        assert!(!output.status.success(), "{wrapper} fails on a dangling link");
        let said = text(&output);
        assert!(said.contains("docs/gone.md"), "{wrapper} names the link: {said}");
    }
    fake.remove();
}

// Goal: a C compiler (`--cc`) that is no file, or a file that cannot be run, fails the wrapper,
// naming it, instead of leaving a `cc` that points nowhere or cannot run.
#[test]
fn a_compiler_that_is_missing_fails() {
    let fake = Fake::new("cc");
    let parent = fake.scratch_parent("parent");
    let missing = fake.scratch.join("missing-cc");
    assert!(!missing.exists(), "the compiler is missing");
    let unrunnable = fake.scratch.join("unrunnable-cc");
    write(&unrunnable, "#!/bin/sh\n", 0o644);
    for (name, compiler) in [("missing", &missing), ("unrunnable", &unrunnable)] {
        let mut arguments: Vec<OsString> = vec!["--cc".into(), compiler.into()];
        arguments.extend(fake.arguments(&parent, &[TEST_BINARY, XTASK_BINARY]));
        let output = fake.run(&fake.call("xtask_test.sh", name, arguments));
        assert!(!output.status.success(), "the wrapper fails on a {name} compiler");
        let said = text(&output);
        assert!(said.contains(&*compiler.to_string_lossy()), "it names the compiler: {said}");
    }
    fake.remove();
}

// Goal: a crate's test runs with the empty `PATH`, a doc test with the base's.
#[test]
fn crate_tests_get_an_empty_path_and_doc_tests_the_base() {
    let fake = Fake::new("crate");
    for (mode, sed) in [("empty", false), ("base", true)] {
        let arguments = ["--path", mode, "--", CRATE_TEST].iter().map(OsString::from).collect();
        let test = fake.call("crate_test.sh", mode, arguments);
        let _output = fake.run_ok(&test);
        let test_tmpdir = &test.test_tmpdir;
        let record = Record::read(test_tmpdir);
        let expected = if sed {
            test_tmpdir.join("bin").to_string_lossy().into_owned()
        } else {
            String::new()
        };
        assert_eq!(record.value("PATH"), Some(expected.as_str()), "the {mode} PATH");
        let found = record.program("sed");
        assert_eq!(!found.is_empty(), sed, "sed is found only on the base's PATH: {found:?}");
    }
    fake.remove();
}

// Goal: `crate_test.sh --needs <variable>` starts the test only when each variable it names
// names a readable file; unset, empty, naming a missing file or a directory, it fails, naming
// the variable, also when it is the second of two, so that a taskui test fails early instead of
// reading the host's fonts or driver, or finding no driver.
#[test]
fn a_needed_file_that_is_missing_fails_the_test() {
    let fake = Fake::new("needs");
    let fonts = fake.scratch.join("fonts.conf");
    write(&fonts, "<fontconfig/>\n", 0o644);
    let driver = fake.scratch.join("lvp_icd.json");
    write(&driver, "{}\n", 0o644);
    let present = |path: &Path| Some(path.as_os_str().to_owned());
    let missing = present(&fake.scratch.join("missing.conf"));
    let cases = [
        ("unset", None, present(&driver), Some("FONTCONFIG_FILE")),
        ("empty", Some(OsString::new()), present(&driver), Some("FONTCONFIG_FILE")),
        ("missing", missing.clone(), present(&driver), Some("FONTCONFIG_FILE")),
        ("directory", present(&fake.scratch), present(&driver), Some("FONTCONFIG_FILE")),
        ("second", present(&fonts), missing, Some("VK_DRIVER_FILES")),
        ("present", present(&fonts), present(&driver), None),
    ];
    let needs = ["--needs", "FONTCONFIG_FILE", "--needs", "VK_DRIVER_FILES"];
    let arguments: Vec<OsString> = ["--path", "empty"]
        .iter()
        .chain(&needs)
        .chain(&["--", CRATE_TEST])
        .map(OsString::from)
        .collect();
    for (name, fonts_file, driver_file, failing) in cases {
        let mut call = fake.call("crate_test.sh", name, arguments.clone());
        for (variable, value) in [("FONTCONFIG_FILE", fonts_file), ("VK_DRIVER_FILES", driver_file)]
        {
            if let Some(file) = value {
                call.environment.push((variable, file));
            }
        }
        let output = fake.run(&call);
        let said = text(&output);
        let ran = call.test_tmpdir.join("record").exists();
        assert_eq!(output.status.success(), failing.is_none(), "{name}: {said}");
        assert_eq!(ran, failing.is_none(), "the test starts only with its files: {name}");
        if let Some(variable) = failing {
            assert!(said.contains(variable), "{name}: it names {variable}: {said}");
        }
    }
    fake.remove();
}

// Goal: on Linux, taskui's unit, binary unit and integration tests, and no other package's, get
// exactly the environment that loads the pinned lavapipe driver and fonts (its doc test cannot:
// rules_rust's runner clears the environment), every path in it in the pinned tree or one that
// does not exist. It reads `bazel/cargo_package.bzl` as text: under cargo, the tree itself
// does not exist.
#[test]
fn taskui_tests_get_only_the_pinned_driver_and_fonts() {
    let source = read(&xtask::workspace_root().join(CARGO_PACKAGE));
    let lvp_icd = "$(rootpath @taskui_tools//:root/lvp_icd.json)";
    let pairs = [
        ("LD_LIBRARY_PATH", "$(TASKUI_LIBRARY_DIR)"),
        ("VK_DRIVER_FILES", lvp_icd),
        ("VK_ICD_FILENAMES", lvp_icd),
        ("VK_LOADER_LAYERS_DISABLE", "~implicit~"),
        ("VK_LAYER_PATH", "/nonexistent"),
        ("XDG_DATA_DIRS", "/nonexistent"),
        ("XDG_CONFIG_DIRS", "/nonexistent"),
        ("__EGL_VENDOR_LIBRARY_FILENAMES", "/nonexistent"),
        ("MESA_SHADER_CACHE_DISABLE", "true"),
        ("FONTCONFIG_FILE", "$(rootpath @taskui_tools//:root/fonts.conf)"),
    ];
    let expected: Vec<(String, String)> =
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    assert_eq!(string_dict(&source, "TASKUI_TEST_ENV = {"), expected, "taskui's test env");
    let library = "TASKUI_LIBRARY = \"@taskui_tools//:root/usr/lib/x86_64-linux-gnu/";
    assert!(source.contains(library), "the library directory is the tree's: {library}");
    let gated = [
        concat!(
            "    if name != \"taskui\":\n",
            "        return struct(env = None, needs = [], data = [], toolchains = [])",
        ),
        "        file = by_host(TASKUI_LIBRARY, None),\n        variable = \"TASKUI_LIBRARY_DIR\",",
        "        env = by_host(TASKUI_TEST_ENV, {}),",
        "        needs = by_host(TASKUI_NEEDS, []),",
        "TASKUI_NEEDS = [\"--needs\", \"FONTCONFIG_FILE\", \"--needs\", \"VK_DRIVER_FILES\"]",
    ];
    for line in gated {
        assert_eq!(source.matches(line).count(), 1, "taskui only, Linux only: {line}");
    }
    let uses: Vec<&str> = source
        .lines()
        .filter(|line| line.contains("TASKUI_TEST_ENV") && !line.trim_start().starts_with('#'))
        .collect();
    assert_eq!(uses.len(), 2, "TASKUI_TEST_ENV is defined and used once: {uses:?}");
    assert_tests_get_the_pinned_tools(&source);
    let doc_test = "        wrapped_test(name + \"_doc_test\", \"base\")\n";
    assert_eq!(
        source.matches(doc_test).count(),
        1,
        "the doc test gets none of the pinned tools, a known gap (#625); when that closes, this \
         line changes: {doc_test}"
    );
}

// Goal: taskui has no doc example. Under Bazel its doc test cannot get the pinned driver and
// fonts, since rules_rust's runner clears the environment for rustdoc, so an example that
// rendered would use the host's. Until the doc test gets them, `apps/taskui/src` fails here
// when it holds what rustdoc could run as one: a fenced or indented code block in a line doc
// comment, a block doc comment, or an attribute that sets `doc`, also inside `cfg_attr` and
// split over lines, which this test cannot read into.
#[test]
fn taskui_has_no_doc_example() {
    let source = xtask::workspace_root().join(TASKUI_SOURCES);
    let files = files_below(&source);
    assert!(files.iter().any(|file| file == "lib.rs"), "{} holds lib.rs", source.display());
    let mut examples = Vec::new();
    let rust = |file: &&String| Path::new(file.as_str()).extension().is_some_and(|ext| ext == "rs");
    for file in files.iter().filter(rust) {
        for (index, line) in read(&source.join(file)).lines().enumerate() {
            if may_hold_doc_example(line) {
                examples.push(format!("{TASKUI_SOURCES}/{file}:{}", index + 1));
            }
        }
    }
    assert!(
        examples.is_empty(),
        "taskui's doc comments may hold doc examples, which rustdoc runs: {examples:?}. \
         Under Bazel its doc test cannot get the pinned lavapipe driver and fonts, so an example \
         would render with the host's; give the doc test the pinned ones first (#625), or write \
         the example as a unit test"
    );
}

/// True if `line` may start or hold a doc example: a line doc comment with a code fence, or
/// indented by four spaces or a tab past the one space after its marker, which Markdown reads as
/// code; a block doc comment, whose lines this test does not follow; or an attribute that sets
/// `doc`, whose text it does not read: a line that starts with `#[doc` or `#![doc`, or any line
/// that does not start with `//` and holds the word `doc` followed by `=`, `(` or the end of the
/// line, with or without whitespace between, as in `cfg_attr`, after code, or on any line of an
/// attribute split over several.
fn may_hold_doc_example(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("/**") || trimmed.starts_with("/*!") {
        return true;
    }
    if trimmed.starts_with("#[doc") || trimmed.starts_with("#![doc") {
        return true;
    }
    let Some(text) = trimmed.strip_prefix("///").or_else(|| trimmed.strip_prefix("//!")) else {
        let code = !trimmed.starts_with("//");
        return code
            && trimmed.match_indices("doc").any(|(start, word)| {
                let before = trimmed[..start].chars().next_back();
                let after = trimmed[start + word.len()..].trim_start();
                let whole = !before.is_some_and(|c| c.is_alphanumeric() || c == '_');
                whole && (after.is_empty() || after.starts_with('=') || after.starts_with('('))
            });
    };
    let body = text.strip_prefix(' ').unwrap_or(text);
    let indented = body.starts_with("    ") || body.starts_with('\t');
    indented || body.contains("```") || body.contains("~~~")
}

// Goal: `taskui_has_no_doc_example` fires on each form that rustdoc could run as a doc example,
// so that a helper that flagged nothing could not pass it on today's tree. It flags more than it
// needs to: any attribute whose name starts with `doc`, such as `#[doc(hidden)]`, and any line
// that does not start with `//` and holds the word `doc` before `=`, `(` or the end of the line,
// block and trailing comments included. It does not flag prose in `///`, `//` comments, the
// other attributes listed or words that only hold `doc`.
#[test]
fn the_doc_example_scan_finds_each_form() {
    let flagged = [
        "/// ```",
        "//! ```rust",
        "    /// ~~~",
        "///     let x = 1;",
        "//!\tlet x = 1;",
        "/** A block doc comment. */",
        "/*! A block doc comment. */",
        "#[doc = \"text\"]",
        "#![doc = include_str!(\"README.md\")]",
        "#[cfg_attr(not(docsrs), doc = \"text\")]",
        "#[doc(hidden)]",
        "    doc = \"text\"",
        "#[doc  = \"text\"]",
        "#[doc\t= \"text\"]",
        "#[doc (hidden)]",
        "#[doc",
        "    feature = \"x\", doc = \"text\",",
        "    cfg_attr(docsrs, doc(cfg(feature = \"x\"))),",
        "thread_local! { #[doc = \"text\"] static X: u8 = 0; }",
    ];
    for line in flagged {
        assert!(may_hold_doc_example(line), "should be flagged: {line:?}");
    }
    let passed = [
        "// ``` in a plain comment",
        "/// Prose with a `code span`.",
        "///   - a list item, indented by two",
        "///",
        "#[derive(Debug, Clone)]",
        "#[must_use]",
        "// doc = \"text\" in a plain comment",
        "let docs = undoc(1);",
    ];
    for line in passed {
        assert!(!may_hold_doc_example(line), "should not be flagged: {line:?}");
    }
}

/// Asserts that `cargo_package` hands `_pinned_test_tools`'s environment, `--needs`, data and
/// toolchains to the wrappers of the unit tests, the binary's unit tests and the integration
/// tests, and that `wrapped_test` passes `--needs` to `crate_test.sh`.
fn assert_tests_get_the_pinned_tools(source: &str) {
    let wiring = [
        ("    pinned = _pinned_test_tools(name)\n", 1),
        ("    test_env = pinned.env or test_env\n", 1),
        ("env = test_env,\n", 2),
        ("env = pinned.env or {},\n", 1),
        ("needs = pinned.needs,\n", 3),
        ("data = pinned.data,\n", 3),
        ("toolchains = pinned.toolchains,\n", 3),
        ("args = [\"--path\", path] + needs + [\"--\", ", 1),
    ];
    for (line, count) in wiring {
        assert_eq!(source.matches(line).count(), count, "the tests get the pinned tools: {line}");
    }
}

/// The fake runfiles tree, base programs and pinned trees, below a scratch directory.
struct Fake {
    /// The scratch directory that holds everything.
    scratch: PathBuf,
    /// The runfiles tree, where a wrapper starts.
    runfiles: PathBuf,
    /// The directory of links to the base programs: the caller's `PATH`.
    base: PathBuf,
    /// The fake pinned trees.
    trees: Trees,
    /// The bash that the fake scripts name in their `#!` line.
    bash: PathBuf,
}

/// One run of a wrapper.
struct Call {
    /// The wrapper's file name in `bazel/`.
    wrapper: &'static str,
    /// Its `TEST_TMPDIR`, which the run creates.
    test_tmpdir: PathBuf,
    /// Its arguments.
    arguments: Vec<OsString>,
    /// The caller's variables besides `TEST_TMPDIR`, `PATH` among them to replace the base's.
    environment: Vec<(&'static str, OsString)>,
}

/// The fake pinned trees that a wrapper's options name.
struct Trees {
    /// The ROOT marker of the fake `@test_tools`.
    tools: PathBuf,
    /// Its git.
    git: PathBuf,
    /// The ROOT marker of the fake `@rustup_toolchains`.
    toolchains: PathBuf,
    /// Its one toolchain's directory.
    toolchain: PathBuf,
    /// The fake rustup-init.
    rustup: PathBuf,
    /// The fake cargo-nextest.
    nextest: PathBuf,
}

impl Fake {
    /// A fresh fake below a scratch directory named for `name` and this process.
    fn new(name: &str) -> Self {
        let scratch = env::temp_dir().join(format!("nami-bazel-hermetic-{name}-{}", process::id()));
        remove(&scratch);
        let base = base_programs(&scratch.join("base"));
        let bash = canonical(base.join("bash"));
        let mut fake = Self {
            runfiles: scratch.join("runfiles"),
            trees: fake_trees(&scratch.join("trees"), &bash),
            scratch,
            base,
            bash,
        };
        fake.runfiles = fake.fake_runfiles();
        assert!(fake.runfiles.join(HERMETIC).is_file(), "the runfiles hold bazel/hermetic.sh");
        fake
    }

    /// A fresh scratch parent below the scratch directory.
    fn scratch_parent(&self, name: &str) -> PathBuf {
        let parent = self.scratch.join(name);
        fs::create_dir_all(&parent).expect("the scratch directory is writable");
        assert!(parent.is_absolute(), "a scratch parent is absolute");
        parent
    }

    /// The wrapper's options with the fake trees and `parent`, then `positional`.
    fn arguments(&self, parent: &Path, positional: &[&str]) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec!["--scratch-parent".into(), parent.into()];
        let trees = &self.trees;
        for (option, path) in [
            ("--tools", &trees.tools),
            ("--toolchains", &trees.toolchains),
            ("--rustup", &trees.rustup),
            ("--nextest", &trees.nextest),
        ] {
            assert!(path.is_file(), "{} exists", path.display());
            arguments.extend([option.into(), path.into()]);
        }
        arguments.push("--".into());
        arguments.extend(positional.iter().map(OsString::from));
        arguments
    }

    /// A run of `bazel/<wrapper>` with `arguments`, in the
    /// `TEST_TMPDIR` `<scratch>/<name>-tmpdir`, with no variable besides `PATH` and `TEST_TMPDIR`.
    fn call(&self, wrapper: &'static str, name: &str, arguments: Vec<OsString>) -> Call {
        let test_tmpdir = self.scratch.join(format!("{name}-tmpdir"));
        assert!(test_tmpdir.is_absolute(), "TEST_TMPDIR is absolute");
        assert!(!wrapper.contains('/'), "{wrapper} is a file name in bazel/");
        Call { wrapper, test_tmpdir, arguments, environment: Vec::new() }
    }

    /// Runs the call's wrapper in the runfiles, with the base programs as the only `PATH` unless
    /// its environment says otherwise, a fresh `TEST_TMPDIR` and nothing else in its environment.
    fn run(&self, call: &Call) -> Output {
        assert!(!call.test_tmpdir.exists(), "each run gets a fresh TEST_TMPDIR");
        fs::create_dir_all(&call.test_tmpdir).expect("the scratch directory is writable");
        let script = xtask::workspace_root().join("bazel").join(call.wrapper);
        assert!(script.is_file(), "{} exists", script.display());
        let mut command = Command::new(&script);
        let _: &mut Command = command
            .args(&call.arguments)
            .current_dir(&self.runfiles)
            .env_clear()
            .env("PATH", &self.base)
            .env("TEST_TMPDIR", &call.test_tmpdir);
        for (name, value) in &call.environment {
            let _: &mut Command = command.env(name, value);
        }
        command.output().expect("the wrapper starts")
    }

    /// Runs the call as `run` does and asserts that it passes. Returns its output.
    fn run_ok(&self, call: &Call) -> String {
        let output = self.run(call);
        assert!(output.status.success(), "{} failed: {}", call.wrapper, text(&output));
        text(&output)
    }

    /// The fake runfiles tree: the declared data, partly behind symlinks, `bazel/hermetic.sh`
    /// linked to the checkout's, and the binaries.
    fn fake_runfiles(&self) -> PathBuf {
        let runfiles = self.scratch.join("runfiles");
        let outside = self.scratch.join("outside");
        for relative in ["Cargo.toml", "xtask/Cargo.toml"] {
            write(&runfiles.join(relative), relative, 0o644);
        }
        // A mode that the usual umask, 022 or 002, would change: only a copy that keeps it passes.
        write(&runfiles.join("docs/a file.md"), "docs/a file.md", 0o666);
        write(&runfiles.join("bazel/run.sh"), "bazel/run.sh", 0o755);
        write(&runfiles.join("docs/read-only.md"), "docs/read-only.md", 0o444);
        symlink(xtask::workspace_root().join(HERMETIC), runfiles.join(HERMETIC))
            .expect("a link to the checkout's hermetic.sh");
        for (relative, body) in
            [(TEST_BINARY, FAKE_TEST), (XTASK_BINARY, FAKE_TEST), (CRATE_TEST, FAKE_CRATE_TEST)]
        {
            self.script(&runfiles.join(relative), body);
        }
        write(&outside.join("data.txt"), "linked/data.txt", 0o644);
        // Two files: `cp --parents` copies a directory's mode once its first file is in.
        for relative in ["tree/deep/file.txt", "tree/deep/other.txt"] {
            write(&outside.join(relative), relative, 0o644);
        }
        fs::set_permissions(outside.join("tree/deep"), fs::Permissions::from_mode(0o555))
            .expect("the directory's mode can be set");
        fs::create_dir_all(runfiles.join("linked")).expect("the scratch directory is writable");
        symlink(outside.join("data.txt"), runfiles.join("linked/data.txt")).expect("a file link");
        symlink(outside.join("tree"), runfiles.join("tree")).expect("a directory link");
        assert!(fs::symlink_metadata(runfiles.join("tree")).expect("tree").is_symlink(), "a link");
        let files = files_below(&runfiles).len();
        assert_eq!(files, DECLARED.len() + 4, "the data, hermetic.sh and the three binaries");
        runfiles
    }

    /// Writes an executable bash script with `body` to `path`.
    fn script(&self, path: &Path, body: &str) {
        let contents = format!("#!{}\n{body}", self.bash.display());
        write(path, &contents, 0o755);
        assert!(path.is_file(), "{} is written", path.display());
    }

    /// Removes the scratch directory.
    fn remove(&self) {
        remove(&self.scratch);
        assert!(!self.scratch.exists(), "the scratch directory is gone");
    }
}

/// Fake pinned trees below `directory`: a `@test_tools` with git, a `@rustup_toolchains` with one
/// toolchain, rustup-init and cargo-nextest, each a script that names `bash`.
fn fake_trees(directory: &Path, bash: &Path) -> Trees {
    let script = |path: &Path| {
        write(path, &format!("#!{}\necho fake\n", bash.display()), 0o755);
        path.to_path_buf()
    };
    let tools = directory.join("test_tools/ROOT");
    write(&tools, "fake\n", 0o644);
    let git = script(&directory.join("test_tools/root/usr/bin/git"));
    let toolchains = directory.join("rustup_toolchains/ROOT");
    write(&toolchains, "fake\n", 0o644);
    let settings = format!("version = \"12\"\ndefault_toolchain = \"{TOOLCHAIN}\"\n");
    write(&directory.join("rustup_toolchains/settings.toml"), &settings, 0o644);
    let toolchain = directory.join(format!("rustup_toolchains/toolchains/{TOOLCHAIN}"));
    let _cargo = script(&toolchain.join("bin/cargo"));
    let trees = Trees {
        tools,
        git,
        toolchains,
        toolchain,
        rustup: script(&directory.join("rustup/rustup-init")),
        nextest: script(&directory.join("nextest/cargo-nextest")),
    };
    assert!(trees.rustup.is_file(), "the fake rustup is written");
    assert!(trees.nextest.is_file(), "the fake nextest is written");
    trees
}

/// What the fake test recorded: `key=value` lines.
struct Record {
    /// The lines, split at their first `=`.
    entries: Vec<(String, String)>,
}

impl Record {
    /// Reads `$TEST_TMPDIR/record`.
    fn read(test_tmpdir: &Path) -> Self {
        let text = read(&test_tmpdir.join("record"));
        let entries: Vec<(String, String)> = text
            .lines()
            .map(|line| {
                let (key, value) = line.split_once('=').expect("a record line is key=value");
                (key.to_owned(), value.to_owned())
            })
            .collect();
        assert!(!entries.is_empty(), "the fake test recorded something");
        Self { entries }
    }

    /// The first value of `key`, if recorded.
    fn value(&self, key: &str) -> Option<&str> {
        let values = self.values(key);
        assert!(values.len() <= 1, "{key} is recorded once: {values:?}");
        values.first().copied()
    }

    /// Every value of `key`.
    fn values(&self, key: &str) -> Vec<&str> {
        let found: Vec<&str> = self
            .entries
            .iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
            .collect();
        assert!(found.iter().all(|value| !value.contains('\n')), "one line per value");
        found
    }

    /// Where `command -v` found `program`: empty when nowhere.
    fn program(&self, program: &str) -> &str {
        let recorded = self.value(&format!("program:{program}"));
        let found = recorded.unwrap_or_else(|| panic!("the fake test looked {program} up"));
        if !found.is_empty() {
            assert!(Path::new(found).is_absolute(), "{program} resolves to an absolute path");
        }
        found
    }
}

/// Asserts that the fake test ran in a copy below a scratch directory of `parent`, which the
/// wrapper removed at the end.
fn assert_ran_below(test_tmpdir: &Path, parent: &Path) {
    let ran_in = PathBuf::from(read(&test_tmpdir.join("ran-in")).trim_end());
    assert!(ran_in.ends_with("checkout"), "the test runs in the copy: {}", ran_in.display());
    let scratch = ran_in.parent().expect("the copy has a parent");
    assert_eq!(scratch.parent(), Some(parent), "the scratch directory is below its parent");
    assert!(!scratch.exists(), "the wrapper removes its scratch directory");
}

/// The programs that `HERMETIC_BASE` in `bazel/hermetic.sh` lists on Linux: the common list, and
/// the line that adds Linux's own.
fn base_list() -> Vec<String> {
    let script = read(&xtask::workspace_root().join(HERMETIC));
    let mut programs = Vec::new();
    for opening in ["HERMETIC_BASE=(", "Linux) HERMETIC_BASE+=("] {
        let start = script.find(opening).unwrap_or_else(|| panic!("hermetic.sh has {opening}"));
        let rest = &script[start + opening.len()..];
        let end = rest.find(')').expect("the list ends");
        programs.extend(rest[..end].split_whitespace().map(str::to_owned));
    }
    assert!(programs.iter().any(|program| program == "bash"), "bash is in the base");
    assert!(!programs.iter().any(|program| program == "cpio"), "cpio is not in the base");
    programs
}

/// The entries of the Starlark dict that starts with the line `opening` in `source`, in their
/// order: each a line `"NAME": "value",`, between comment lines, up to the line `}`.
fn string_dict(source: &str, opening: &str) -> Vec<(String, String)> {
    let start = source.find(&format!("\n{opening}\n")).unwrap_or_else(|| panic!("{opening}"));
    let body = &source[start + opening.len() + 2..];
    let end = body.find("\n}\n").unwrap_or_else(|| panic!("{opening} ends with a line `}}`"));
    let mut entries = Vec::new();
    for line in body[..end].lines().map(str::trim).filter(|line| !line.starts_with('#')) {
        let entry = line.strip_suffix(',').unwrap_or_else(|| panic!("{line} ends with a comma"));
        let (name, value) = entry.split_once(": ").unwrap_or_else(|| panic!("{line} is a pair"));
        let unquote = |text: &str| -> String {
            let inner = text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"'));
            inner.unwrap_or_else(|| panic!("{text} is a plain string, in {line}")).to_owned()
        };
        entries.push((unquote(name), unquote(value)));
    }
    assert!(!entries.is_empty(), "{opening} has entries");
    entries
}

/// A directory of links to the base programs, each found on this test's own `PATH`, for the
/// wrapper's `PATH`.
fn base_programs(directory: &Path) -> PathBuf {
    fs::create_dir_all(directory).expect("the scratch directory is writable");
    let path = env::var_os("PATH").expect("the test has a PATH");
    for program in base_list() {
        let found = env::split_paths(&path)
            .map(|entry| entry.join(&program))
            .find(|candidate| candidate.is_file());
        let target = found.unwrap_or_else(|| panic!("{program} is a base program; PATH lacks it"));
        symlink(&target, directory.join(&program)).expect("a link to a base program");
    }
    assert!(!directory.join("cpio").exists(), "cpio is not in the base");
    directory.to_path_buf()
}

/// Writes `contents` to `path` with the fixed modification time, then gives it `mode`.
fn write(path: &Path, contents: &str, mode: u32) {
    let parent = path.parent().expect("a file below the scratch directory");
    fs::create_dir_all(parent).expect("the scratch directory is writable");
    fs::write(path, contents).expect("the scratch file is writable");
    let file = fs::File::options().write(true).open(path).expect("the scratch file opens");
    file.set_modified(modified()).expect("the modification time can be set");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode can be set");
    assert_eq!(read(path), contents, "{}", path.display());
}

/// Reads a file that a wrapper or the fake test wrote.
fn read(path: &Path) -> String {
    let result = fs::read_to_string(path);
    let contents = result.unwrap_or_else(|error| panic!("{} is read: {error}", path.display()));
    assert!(!contents.contains('\0'), "{} is text", path.display());
    contents
}

/// The canonical path of `path`, every link resolved.
fn canonical(given: impl AsRef<Path>) -> PathBuf {
    let path = given.as_ref();
    assert!(path.is_absolute(), "{} is absolute", path.display());
    fs::canonicalize(path).unwrap_or_else(|error| panic!("{} resolves: {error}", path.display()))
}

/// A wrapper's standard output and error.
fn text(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!("{stdout}{stderr}")
}

/// The fixed modification time of every file of the fake tree.
fn modified() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(MODIFIED_SECONDS)
}

/// Asserts that `checkout` holds exactly the files `expected` and `bazel/hermetic.sh`, each a
/// regular file with the contents and mode of its runfile, and, but for hermetic.sh, the fixed
/// modification time.
fn assert_copied(runfiles: &Path, checkout: &Path, expected: &[&str]) {
    let mut wanted: Vec<String> = expected.iter().map(|relative| (*relative).to_owned()).collect();
    wanted.push(HERMETIC.to_owned());
    wanted.sort();
    assert_eq!(files_below(checkout), wanted, "the copy holds the declared data only");
    for relative in &wanted {
        let copy = checkout.join(relative);
        // No part of the path is a link, a directory link such as `tree` included.
        for part in Path::new(relative).ancestors().filter(|part| !part.as_os_str().is_empty()) {
            let entry = fs::symlink_metadata(checkout.join(part)).expect("the copied path exists");
            assert!(!entry.is_symlink(), "{} is copied, not linked", part.display());
        }
        let metadata = fs::symlink_metadata(&copy).expect("the copied file exists");
        assert!(metadata.is_file(), "{relative} is copied as a regular file");
        let source = fs::metadata(runfiles.join(relative)).expect("the runfile exists");
        let mode = |file: &fs::Metadata| file.permissions().mode() & 0o7777;
        assert_eq!(mode(&metadata), mode(&source), "{relative} keeps its mode");
        if relative != HERMETIC {
            let time = metadata.modified().expect("a modification time");
            assert_eq!(time, modified(), "{relative} keeps its modification time");
        }
        let contents = fs::read(&copy).expect("the copy is readable");
        assert_eq!(contents, fs::read(runfiles.join(relative)).expect("readable"), "{relative}");
    }
}

/// The files below `root`, symlinks followed, as sorted relative paths.
fn files_below(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    for _ in 0..WALK_DIRECTORIES_MAX {
        let Some(directory) = directories.pop() else { break };
        for entry in fs::read_dir(&directory).expect("the directory is readable") {
            let path = entry.expect("the entry is readable").path();
            if path.is_dir() {
                directories.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("below the root");
                files.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    assert!(
        directories.is_empty(),
        "{} has more than {WALK_DIRECTORIES_MAX} directories",
        root.display()
    );
    files.sort();
    files
}

/// Removes `directory` and everything below it, read-only directories included.
fn remove(directory: &Path) {
    if !directory.exists() {
        return;
    }
    let status = Command::new("chmod").arg("-R").arg("u+w").arg(directory).status();
    assert!(status.expect("chmod starts").success(), "{} is made writable", directory.display());
    fs::remove_dir_all(directory).expect("the scratch directory is removable");
    assert!(!directory.exists(), "{} is removed", directory.display());
}
