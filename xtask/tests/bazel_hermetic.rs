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
//! - `TMPDIR` is a symbolic link to a directory, as on macOS, so that a test that compares a path
//!   with the same path resolved fails before the merge;
//! - `crate_test.sh` gives a crate's test an empty `PATH`, and a doc test the base, and both as
//!   `TMPDIR` a symbolic link to a fresh, empty directory below `$TEST_TMPDIR` in place of the
//!   caller's, and a doc test that link as its `TEST_TMPDIR` too;
//! - on Linux, the build and a test that links get the pinned C toolchain, and no C toolchain of
//!   the host's is detected: `.bazelrc`, `MODULE.bazel` and `bazel/`, read as text;
//! - `cargo_package.bzl` gives the tests of the GUI apps, taskui and viewer, on Linux, the
//!   environment that loads the pinned lavapipe driver and fonts, and no other package's tests get
//!   it, and gives taskui's alone the path of the pinned git: read as text; their doc tests, which
//!   cannot get it, have nothing that rustdoc could run as a doc example: no fenced or indented
//!   code block in a line doc comment, no block doc comment, no attribute that sets `doc`;
//! - no Bazel test reads the host's environment (ADR-20261207-0215): every `*.bzl`, `BUILD.bazel`
//!   and `BUILD` file, every bazelrc (`.bazelrc` and `*.bazelrc`), the scripts in `bazel/` and
//!   below `.github/`, the `justfile`, the workflows and the composite actions, read as text, hold
//!   no `env_inherit`, no tag that lets a test leave the sandbox or a cache, no `local = True`, no
//!   `PATH` set in Starlark, no `--test_env`, `--action_env` or `--host_action_env` that passes a
//!   host variable through or names `PATH` or `HOME`, no `--test_tag_filters` without
//!   `-run_by_wrapper`, no strategy flag set to `local` or `standalone`, no
//!   `--modify_execution_info` that adds a banned tag, no `--incompatible_strict_action_env` turned
//!   off, no macro named `sh_test`, `rust_test` or `rust_doc_test`, no test-rule-named macro that
//!   forwards to `native.<its name>`, and no test that runs no hermetic wrapper. `.bazelrc` keeps
//!   `test --test_tag_filters=-run_by_wrapper`, and a bazelrc's `import` or a `--bazelrc` flag
//!   names only a bazelrc the guard reads, or `.bazelrc.local`. The guard's checker is shown to
//!   fire on each of those forms, planted. It reads `docs/` and `.claude/` too, where Bazel would
//!   load a package as well, but not the agents' worktrees in `.claude/worktrees`.
//!
//! The guard reads text, so a form assembled from pieces gets past it: a tag or a flag built by
//! concatenation or `format`, a rule loaded under another name, a wrapper's label held in a
//! variable, a package reached through a link to a directory, which the guard does not follow.
//! Building one is a deliberate act, not an honest mistake (ADR-20261202-1638), so
//! these are known limits. A `rust_test` or `rust_doc_test` counts as wrapped when its file
//! also defines an `sh_test` that runs a wrapper; the guard does not check that this wrapper runs
//! that test. Flags that no checked-in file holds, typed on a command line or in a bazelrc of a
//! home directory or of the machine (`.bazelrc.local`, `~/.bazelrc`), are the machine's, not the
//! checkout's: the guard does not see them.
//!
//! The wrappers' tests run on Linux, with its pinned trees; on macOS the Bazel gate runs the
//! wrappers themselves (ADR-20261206-1406, point 5). The tests that read text run on both.

#[cfg(target_os = "linux")]
use std::ffi::OsString;
use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::{Command, Output};
#[cfg(target_os = "linux")]
use std::time::{Duration, SystemTime};
#[cfg(target_os = "linux")]
use std::{env, process};

/// The file that lists the base programs and builds the environment.
#[cfg(target_os = "linux")]
const HERMETIC: &str = "bazel/hermetic.sh";

/// The macro that defines each package's tests, and taskui's test environment.
const CARGO_PACKAGE: &str = "bazel/cargo_package.bzl";

/// The sources of taskui, whose doc comments hold no code block.
const TASKUI_SOURCES: &str = "apps/taskui/src";

/// The sources of viewer, whose doc comments hold no code block.
const VIEWER_SOURCES: &str = "apps/viewer/src";

/// The fake test, which serves as the test binary and the xtask binary alike. It lists one test,
/// and the test records where it ran, its arguments, a copy of its working directory, its
/// variables, where each program resolves and every cargo configuration cargo would read.
#[cfg(target_os = "linux")]
const FAKE_TEST: &str = r#"
if [[ "${1:-}" == --list ]]; then
  echo "copies: test"
  exit 0
fi
printf '%s\n' "$PWD" > "$TEST_TMPDIR/ran-in"
printf '%s\n' "$*" > "$TEST_TMPDIR/arguments"
cp -a "$PWD" "$TEST_TMPDIR/seen"
{
  for variable in PATH HOME TMPDIR RUSTUP_HOME CARGO_HOME RUSTC_WRAPPER NAMI_DECOY; do
    if [[ -v "$variable" ]]; then
      printf '%s=%s\n' "$variable" "${!variable}"
    fi
  done
  printf 'tmpdir-is-link=%s\n' "$([[ -L "$TMPDIR" ]] && echo yes || echo no)"
  printf 'tmpdir-resolved=%s\n' "$(cd "$TMPDIR" && pwd -P)"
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

/// The fake crate test, for an empty `PATH`: only bash's builtins. It records its `PATH`, where
/// `sed` resolves, its `TEST_TMPDIR` and `TMPDIR`, where that leads, and whether it is a link to
/// an empty directory. It lists the directory first, as a doc test's record goes into it.
#[cfg(target_os = "linux")]
const FAKE_CRATE_TEST: &str = r#"
shopt -s dotglob
entries=("${TMPDIR-}"/*)
listed="$([[ -e "${entries[0]}" ]] && echo some || echo none)"
printf 'PATH=%s\nprogram:sed=%s\n' "$PATH" "$(command -v sed)" > "$TEST_TMPDIR/record"
printf 'TMPDIR=%s\n' "${TMPDIR-}" >> "$TEST_TMPDIR/record"
printf 'TEST_TMPDIR=%s\n' "$TEST_TMPDIR" >> "$TEST_TMPDIR/record"
printf 'tmpdir-is-link=%s\n' "$([[ -L "${TMPDIR-}" ]] && echo yes || echo no)" \
  >> "$TEST_TMPDIR/record"
printf 'tmpdir-resolved=%s\n' "$(cd "${TMPDIR-}" && pwd -P)" >> "$TEST_TMPDIR/record"
printf 'tmpdir-is-directory=%s\n' "$([[ -d "${TMPDIR-}" ]] && echo yes || echo no)" \
  >> "$TEST_TMPDIR/record"
printf 'tmpdir-entries=%s\n' "$listed" >> "$TEST_TMPDIR/record"
"#;

/// The fake test binary, the fake xtask binary and the fake crate test, relative to the
/// runfiles.
#[cfg(target_os = "linux")]
const TEST_BINARY: &str = "xtask/fake_test";
#[cfg(target_os = "linux")]
const XTASK_BINARY: &str = "xtask/xtask";
#[cfg(target_os = "linux")]
const CRATE_TEST: &str = "crate/fake_test";

/// The declared data of the fake runfiles tree, besides `bazel/hermetic.sh`, which links to the
/// checkout's. Bazel's runfiles are symlinks: `linked/data.txt` links to a file and `tree` to a
/// directory outside the tree, whose `tree/deep` is read-only.
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
const MODIFIED_SECONDS: u64 = 1_000_000_000;

/// The most directories a walk of a scratch tree visits.
const WALK_DIRECTORIES_MAX: u32 = 64;

/// The fake toolchain in the fake rustup home.
#[cfg(target_os = "linux")]
const TOOLCHAIN: &str = "1.0.0-x86_64-unknown-linux-gnu";

// Goal: both wrappers copy every declared file, dereferenced and with its mode and time, and run
// the fake test in the copy below the scratch parent, with no program on `PATH` but links to the
// base programs.
#[test]
#[cfg(target_os = "linux")]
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
// variables reach the test; `HOME` is empty, below `$TEST_TMPDIR`; `TMPDIR` is a symbolic
// link to a directory.
#[test]
#[cfg(target_os = "linux")]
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
    let tmpdir = record.value("TMPDIR").expect("TMPDIR is set");
    assert_eq!(record.value("tmpdir-is-link"), Some("yes"), "TMPDIR {tmpdir} is a link");
    let resolved = record.value("tmpdir-resolved").expect("TMPDIR resolves");
    assert!(!resolved.is_empty(), "TMPDIR {tmpdir} resolves to a directory");
    assert_ne!(resolved, tmpdir, "TMPDIR resolves to another path than its own");
    fake.remove();
}

// Goal: cargo, rustfmt and rustup are the pinned rustup, cargo-nextest the pinned nextest; the
// homes lie below the wrapper's scratch directory, the rustup home holds the pinned toolchain,
// and the caller's RUSTC_WRAPPER and homes do not reach the test.
#[test]
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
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

// Goal: every Rust link on Linux, the build's and a linking test's, uses the pinned C toolchain
// and no other (ADR-20261206-1406, point 4): `.bazelrc` turns rules_cc's detection of the host's
// toolchain off on Linux and registers no toolchain of its own, `MODULE.bazel` registers
// rules_rust's toolchains and one C toolchain, whose tools lie in the repository of pinned
// Ubuntu packages that `bazel/debs.bzl`'s `deb_c_toolchain` makes, and `xtask_test(cc = True)`
// passes that repository's gcc as `--cc`, not rules_cc's `$(CC)`. Method: read the files as
// text.
#[test]
fn cc_comes_from_the_pinned_c_toolchain() {
    let root = xtask::workspace_root();
    let read = |path: &str| {
        fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let bazelrc = read(".bazelrc");
    let detection_off = bazelrc
        .lines()
        .filter(|line| {
            let command = line.split_whitespace().next().unwrap_or_default();
            ["common", "build", "common:linux", "build:linux"].contains(&command)
        })
        .any(|line| {
            let values = flag_values(line, "--repo_env");
            values.iter().any(|value| value == "BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1")
        });
    assert!(
        detection_off,
        ".bazelrc turns rules_cc's detection of the host's C toolchain off on Linux: \
         `common:linux --repo_env=BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1`"
    );
    let lines = bazelrc.lines().filter(|line| !line.trim_start().starts_with('#'));
    let options = lines.collect::<Vec<_>>().join("\n");
    let extra = flag_values(&options, "--extra_toolchains");
    assert!(extra.is_empty(), ".bazelrc registers no toolchain beside MODULE.bazel's: {extra:?}");
    let module = read("MODULE.bazel");
    for wanted in [
        r#"deb_c_toolchain = use_repo_rule("//bazel:debs.bzl", "deb_c_toolchain")"#,
        "deb_c_toolchain(\n    name = \"c_toolchain\",",
    ] {
        assert!(module.contains(wanted), "MODULE.bazel holds `{wanted}`");
    }
    assert_eq!(
        registered_toolchains(&module),
        ["@rust_toolchains//:all", "//bazel:c_toolchain"],
        "MODULE.bazel registers rules_rust's toolchains and the pinned C toolchain, and no other \
         C toolchain; a new toolchain of another kind joins this list"
    );
    let build = read("bazel/BUILD.bazel");
    let toolchain = build
        .split("\ntoolchain(\n")
        .skip(1)
        .find(|call| call.contains("    name = \"c_toolchain\",\n"))
        .expect("bazel/BUILD.bazel defines the toolchain `c_toolchain`");
    let call = toolchain.split("\n)").next().unwrap_or_default();
    for wanted in [
        r#"toolchain = "@c_toolchain//:cc_toolchain","#,
        r#"toolchain_type = "@bazel_tools//tools/cpp:toolchain_type","#,
    ] {
        assert!(call.contains(wanted), "the C toolchain is @c_toolchain's: {wanted}: {call}");
    }
    let xtask = read("bazel/xtask.bzl");
    let compiler = r#"_LINUX_CC = "@c_toolchain//:bin/gcc""#;
    assert!(xtask.contains(compiler), "the Linux `cc` is the pinned gcc: `{compiler}`");
    let option = r#"["--cc", "$(rootpath {})".format(_LINUX_CC)]"#;
    assert!(xtask.contains(option), "a test that links gets it as `--cc`: `{option}`");
    let code = xtask.lines().filter(|line| !line.trim_start().starts_with('#'));
    let reads_cc = code.filter(|line| line.contains("$(CC)")).collect::<Vec<_>>();
    assert!(reads_cc.is_empty(), "no test gets rules_cc's `$(CC)` as `--cc`: {reads_cc:?}");
}

/// The labels that `module`, a `MODULE.bazel`, registers with `register_toolchains`, in order.
/// Comment lines are not read; a label may be in double or single quotes.
fn registered_toolchains(module: &str) -> Vec<String> {
    let lines: Vec<&str> =
        module.lines().filter(|line| !line.trim_start().starts_with('#')).collect();
    let code = lines.join("\n");
    let mut labels = Vec::new();
    for (start, _) in code.match_indices("register_toolchains(") {
        let call = &code[start..];
        let arguments = call.split_once(')').map_or(call, |(inside, _)| inside);
        let quoted = arguments.split(['"', '\'']).skip(1).step_by(2);
        labels.extend(quoted.map(str::to_owned));
    }
    assert!(!code.is_empty(), "MODULE.bazel holds code");
    assert!(labels.iter().all(|label| label.contains("//")), "each is a label: {labels:?}");
    labels
}

// Goal: a crate's test runs with the empty `PATH`, a doc test with the base's.
#[test]
#[cfg(target_os = "linux")]
fn crate_tests_get_an_empty_path_and_doc_tests_the_base() {
    let fake = Fake::new("crate");
    for (mode, sed) in [("empty", false), ("base", true)] {
        let arguments = ["--path", mode, "--", CRATE_TEST].iter().map(OsString::from).collect();
        let test = fake.call("crate_test.sh", mode, arguments);
        let _output = fake.run_ok(&test);
        let test_tmpdir = &test.test_tmpdir;
        let record = Record::read(&crate_test_tmpdir(&test, mode));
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

/// The `TEST_TMPDIR` that `crate_test.sh` gives the test of `call` in `mode`: Bazel's for a
/// crate's test, and for a doc test the link that is its `TMPDIR`.
#[cfg(target_os = "linux")]
fn crate_test_tmpdir(call: &Call, mode: &str) -> PathBuf {
    assert!(matches!(mode, "empty" | "base"), "a mode of crate_test.sh: {mode}");
    assert!(call.test_tmpdir.is_dir(), "the wrapper ran: {}", call.test_tmpdir.display());
    if mode == "base" { call.test_tmpdir.join("tmp") } else { call.test_tmpdir.clone() }
}

// Goal: a crate's test, and a doc test's runner, get as `TMPDIR` a symbolic link to a fresh,
// empty directory below `$TEST_TMPDIR` in place of the one Bazel gives them, the client's,
// which no key holds (ADR-20261217-0423): a client's `TMPDIR` does not reach the test, and one
// that compares a path below it with the same path resolved fails before the merge. A doc
// test's runner gives its examples `TEST_TMPDIR` as their `TMPDIR`, so that is the link too.
#[test]
#[cfg(target_os = "linux")]
fn crate_tests_get_a_fresh_tmpdir_below_test_tmpdir() {
    let fake = Fake::new("crate-tmpdir");
    let host_tmpdir = fake.scratch.join("host-tmp");
    fs::create_dir_all(&host_tmpdir).expect("the scratch directory is writable");
    write(&host_tmpdir.join("host-file"), "the host's\n", 0o644);
    for mode in ["empty", "base"] {
        let arguments = ["--path", mode, "--", CRATE_TEST].iter().map(OsString::from).collect();
        let mut test = fake.call("crate_test.sh", mode, arguments);
        test.environment.push(("TMPDIR", host_tmpdir.as_os_str().to_owned()));
        let _output = fake.run_ok(&test);
        let given = crate_test_tmpdir(&test, mode);
        let record = Record::read(&given);
        let tmpdir = test.test_tmpdir.join("tmp");
        let expected = tmpdir.to_string_lossy();
        assert_eq!(record.value("TMPDIR"), Some(expected.as_ref()), "the {mode} TMPDIR");
        let test_tmpdir = given.to_string_lossy();
        let recorded = record.value("TEST_TMPDIR");
        assert_eq!(recorded, Some(test_tmpdir.as_ref()), "the {mode} TEST_TMPDIR");
        assert_eq!(record.value("tmpdir-is-link"), Some("yes"), "{mode}: it is a link");
        let real = fs::canonicalize(test.test_tmpdir.join("real-tmp"))
            .expect("the wrapper makes the directory");
        let resolved = real.to_string_lossy();
        let leads_to = record.value("tmpdir-resolved");
        assert_eq!(leads_to, Some(resolved.as_ref()), "{mode}: where the link leads");
        assert_eq!(record.value("tmpdir-is-directory"), Some("yes"), "{mode}: it is a directory");
        assert_eq!(record.value("tmpdir-entries"), Some("none"), "{mode}: it starts empty");
    }
    fake.remove();
}

// Goal: `crate_test.sh --needs <variable>` starts the test only when each variable it names
// names a readable file; unset, empty, naming a missing file or a directory, it fails, naming
// the variable, also when it is the second of two, so that a taskui test fails early instead of
// reading the host's fonts or driver, or finding no driver.
#[test]
#[cfg(target_os = "linux")]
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

// Goal: on Linux, the unit, binary unit and integration tests of the GUI apps, taskui and
// viewer, and no other package's, get exactly the environment that loads the pinned lavapipe
// driver and fonts (their doc tests cannot: rules_rust's runner clears the environment), every
// path in it in the pinned tree or one that does not exist. taskui's, and not viewer's, also
// get the pinned git, on Linux and macOS: its tree, and one variable that names it. It reads
// `bazel/cargo_package.bzl` as text: under cargo, the trees themselves do not exist.
#[test]
fn the_gui_apps_tests_get_only_the_pinned_driver_and_fonts() {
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
            "    if name not in [\"taskui\", \"viewer\"]:\n",
            "        return struct(env = None, needs = [], data = [], toolchains = [])",
        ),
        "        file = by_host(TASKUI_LIBRARY, None),\n        variable = \"TASKUI_LIBRARY_DIR\",",
        "        env = by_host(TASKUI_TEST_ENV, {}),",
        "        needs = by_host(TASKUI_NEEDS, []),",
        "TASKUI_NEEDS = [\"--needs\", \"FONTCONFIG_FILE\", \"--needs\", \"VK_DRIVER_FILES\"]",
    ];
    for line in gated {
        assert_eq!(source.matches(line).count(), 1, "taskui and viewer only, Linux only: {line}");
    }
    let uses: Vec<&str> = source
        .lines()
        .filter(|line| line.contains("TASKUI_TEST_ENV") && !line.trim_start().starts_with('#'))
        .collect();
    assert_eq!(uses.len(), 2, "TASKUI_TEST_ENV is defined and used once: {uses:?}");
    assert_only_taskui_gets_the_pinned_git(&source);
    assert_tests_get_the_pinned_tools(&source);
    let doc_test = "        wrapped_test(name + \"_doc_test\", \"base\")\n";
    assert_eq!(
        source.matches(doc_test).count(),
        1,
        "the doc test gets none of the pinned tools, a known limit (bazel/README.md); \
         when it gets them, this line changes: {doc_test}"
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
    assert_no_doc_example(TASKUI_SOURCES, "taskui");
}

// Goal: viewer has no doc example, for the reason taskui has none (`taskui_has_no_doc_example`):
// its doc test cannot get the pinned driver and fonts either. `viewer-core` renders with no
// driver, so its doc examples may stay.
#[test]
fn viewer_has_no_doc_example() {
    assert_no_doc_example(VIEWER_SOURCES, "viewer");
}

/// Fails unless no line of the Rust files below `sources`, the source directory of the app
/// `app`, may hold a doc example (`may_hold_doc_example`), and `sources` holds `lib.rs`.
fn assert_no_doc_example(sources: &str, app: &str) {
    let source = xtask::workspace_root().join(sources);
    let files = files_below(&source);
    assert!(files.iter().any(|file| file == "lib.rs"), "{} holds lib.rs", source.display());
    let mut examples = Vec::new();
    let rust = |file: &&String| Path::new(file.as_str()).extension().is_some_and(|ext| ext == "rs");
    for file in files.iter().filter(rust) {
        for (index, line) in read(&source.join(file)).lines().enumerate() {
            if may_hold_doc_example(line) {
                examples.push(format!("{sources}/{file}:{}", index + 1));
            }
        }
    }
    assert!(
        examples.is_empty(),
        "{app}'s doc comments may hold doc examples, which rustdoc runs: {examples:?}. \
         Under Bazel its doc test cannot get the pinned lavapipe driver and fonts, so an example \
         would render with the host's; give the doc test the pinned ones first (a known limit, \
         bazel/README.md), or write the example as a unit test"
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

// Goal: no Bazel test reads the host's environment (ADR-20261207-0215). No rule passes a host
// variable or `PATH` to a test, no tag lets a test leave the sandbox or a cache, no flag passes a
// host variable through, and every test runs through a hermetic wrapper.
#[test]
fn no_test_reads_the_host_environment() {
    let files = guarded_files(&xtask::workspace_root());
    let required = [
        ".bazelrc",
        "BUILD.bazel",
        CARGO_PACKAGE,
        "bazel/xtask.bzl",
        "bazel/checks.bzl",
        "bazel/bazel.sh",
        "bazel/check.sh",
        "xtask/BUILD.bazel",
        ".github/workflows/ci.yml",
        ".github/actions/setup/action.yml",
        ".github/actions/bazel-macos/action.yml",
    ];
    for path in required {
        assert!(files.iter().any(|(file, _)| file == path), "the guard reads {path}");
    }
    let findings = host_environment_findings(&files);
    assert!(
        findings.is_empty(),
        "a Bazel test could read the host's environment (ADR-20261207-0215); run it through a \
         wrapper in bazel/ and give it what it needs as declared data: {findings:#?}"
    );
}

// Goal: no test is tagged `no-remote`, taskui's and the rustup tests included: every result can
// be cached anywhere, since it depends only on declared inputs and the base.
#[test]
fn no_test_is_tagged_no_remote() {
    let files = guarded_files(&xtask::workspace_root());
    for path in [CARGO_PACKAGE, "bazel/xtask.bzl", "apps/taskui/BUILD.bazel"] {
        assert!(files.iter().any(|(file, _)| file == path), "the guard reads {path}");
    }
    let tagged: Vec<&str> = files
        .iter()
        .filter(|(path, text)| is_starlark(path) && text.contains("no-remote"))
        .map(|(path, _)| path.as_str())
        .collect();
    assert!(tagged.is_empty(), "these files tag a test `no-remote`: {tagged:?}");
}

/// Planted texts, one per form the guard refuses: its path, its text, and a piece of the finding
/// it must report. The banned tags are planted in `the_guard_fires_on_every_banned_form`.
const PLANTED: &[(&str, &str, &str)] = &[
    ("BUILD.bazel", "sh_test(name = \"t\", srcs = [\"t.sh\"])", "runs no hermetic wrapper"),
    ("a.bzl", "    native.sh_test(\n        name = name,\n    )", "runs no hermetic wrapper"),
    ("BUILD.bazel", "cc_test(name = \"t\", srcs = [\"t.cc\"])", "the test rule `cc_test`"),
    ("a.bzl", "my_test = rule(implementation = _impl, test = True)", "test = True"),
    ("BUILD.bazel", "rust_test(name = \"t_bin\", srcs = [\"t.rs\"])", "run_by_wrapper"),
    ("BUILD.bazel", "rust_doc_test(name = \"t_bin\", crate = \":t\")", "manual"),
    ("BUILD.bazel", "rust_test(name = \"t_bin\", tags = [\"run_by_wrapper\"])", "no wrapper"),
    ("BUILD.bazel", "rust_doc_test(name = \"t_bin\", tags = [\"manual\"])", "no wrapper"),
    (
        "BUILD.bazel",
        "cargo_package(name = \"c\", test_env = {\"PATH\": \"/usr/bin:/bin\"})",
        "PATH",
    ),
    ("a.bzl", "    env = dict(PATH = \"/usr/bin:/bin\")", "PATH"),
    ("a.bzl", "sh_test(srcs = [\"//bazel:crate_test.sh\"], env = {\"PATH\": \"/bin\"})", "PATH"),
    ("BUILD.bazel", "sh_test(name = \"t\", env_inherit = [\"HOME\"])", "env_inherit"),
    ("BUILD.bazel", "sh_test(name = \"t\", local = True)", "local = True"),
    ("BUILD.bazel", "rust_test_suite(name = \"t\", srcs = glob([\"tests/*.rs\"]))", "suite"),
    ("a.bzl", "def sh_test(**kwargs):\n    native.sh_test(**kwargs)", "shadows"),
    ("a.bzl", "def cc_test(name):\n    native.cc_test(name = name)", "shadows"),
    ("a.bzl", "def rust_test(name):\n    _rust_test(name = name)", "shadows"),
    ("BUILD.bazel", "sh_test (name = \"t\", srcs = [\"t.sh\"])", "runs no hermetic wrapper"),
    ("a/BUILD", "sh_test(name = \"t\", srcs = [\"t.sh\"])", "runs no hermetic wrapper"),
    ("bazel/a/BUILD", "sh_test(name = \"t\", env_inherit = [\"HOME\"])", "env_inherit"),
    ("bazel/ci.bazelrc", "test --test_env=PATH=/usr/bin", "sets `PATH`"),
    ("bazel/ci.bazelrc", "build --action_env=HOME", "passes the host's `HOME`"),
    ("bazel/ci.bazelrc", "build --host_action_env=CC", "passes the host's `CC`"),
    ("bazel/ci.bazelrc", "test --test_env USER", "passes the host's `USER`"),
    ("bazel/ci.bazelrc", "test:ci --test_env=HOME=/tmp", "sets `HOME`"),
    ("bazel/bazel.sh", "echo \"build --action_env=LANG\" >> \"$rc\"", "passes the host's `LANG`"),
    (".github/workflows/ci.yml", "      - run: bazel test --test_env=TERM //...", "`TERM`"),
    (".github/actions/setup/action.yml", "      run: bazel test \"--action_env=PATH\"", "`PATH`"),
    (".github/scripts/a.sh", "bazel test --test_env=USER //...", "`USER`"),
    ("justfile", "    bazel test --action_env=HOME //...", "`HOME`"),
    (".bazelrc", "build --disk_cache=/tmp/cache", "no `test --test_tag_filters"),
    ("bazel/ci.bazelrc", "test:ci --test_tag_filters=-slow", "lacks `-run_by_wrapper`"),
    (
        ".github/workflows/ci.yml",
        "      - run: bazel test --test_tag_filters=-flaky //...",
        "lacks",
    ),
    ("bazel/ci.bazelrc", "build --spawn_strategy=local", "outside the sandbox"),
    ("bazel/ci.bazelrc", "build --spawn_strategy=worker,sandboxed,local", "outside the sandbox"),
    ("bazel/ci.bazelrc", "build --strategy=TestRunner=local", "outside the sandbox"),
    ("bazel/ci.bazelrc", "build --strategy_regexp=.*=standalone", "outside the sandbox"),
    ("bazel/ci.bazelrc", "test --test_strategy=standalone", "outside the sandbox"),
    ("bazel/ci.bazelrc", "build --noincompatible_strict_action_env", "strict_action_env"),
    ("bazel/ci.bazelrc", "build --incompatible_strict_action_env=false", "strict_action_env"),
    ("bazel/ci.bazelrc", "import %workspace%/bazel/ci.rc", "which the guard does not read"),
    ("bazel/ci.bazelrc", "try-import /etc/bazel.bazelrc", "outside the checkout"),
    (
        ".github/workflows/ci.yml",
        "      - run: bazel --bazelrc=.bazelrc.ci test //...",
        "`--bazelrc=.bazelrc.ci`",
    ),
    ("justfile", "    bazel --bazelrc /etc/ci.rc test //...", "`--bazelrc=/etc/ci.rc`"),
    ("bazel/a.sh", "bazel --bazelrc=\"$HOME/.bazelrc.local\" test //...", "`--bazelrc=$HOME"),
    ("bazel/ci.bazelrc", "build --modify_execution_info=TestRunner=+no-remote", "no-remote"),
    ("bazel/ci.bazelrc", "build --modify_execution_info=.*=+requires-network", "network"),
];

/// A clean text for each kind of file the guard reads (`*.bzl`, `BUILD`, `BUILD.bazel`, the root
/// `.bazelrc`, another `*.bazelrc`, a script in `bazel/` and below `.github/`, the `justfile`, a
/// workflow and a composite action): tests wrapped as `xtask_test` and `cargo_package` wrap
/// them, with a variable of their own, and flags that set a value or a sandboxed strategy.
const CLEAN: &[(&str, &str)] = &[
    ("bazel/a.bzl", CLEAN_STARLARK),
    ("a/BUILD", CLEAN_STARLARK),
    ("a/BUILD.bazel", "rust_library(name = \"a\", srcs = glob([\"src/**/*.rs\"]))"),
    (".bazelrc", CLEAN_BAZELRC),
    ("bazel/ci.bazelrc", "build:ci --disk_cache=/tmp/cache\ntest:ci --test_env=TZ=UTC\n"),
    ("bazel/a.sh", "bazel test --test_env=LANG=C.UTF-8 --spawn_strategy=sandboxed //..."),
    ("bazel/ratchet.sh", "startup=(--bazelrc=\"$BUILD_WORKSPACE_DIRECTORY/.bazelrc.local\")"),
    ("bazel/b.bazelrc", "build --modify_execution_info=GoLink=-requires-network"),
    (".github/scripts/a.sh", "bazel test --strategy=TestRunner=sandboxed //..."),
    ("justfile", "check:\n    bazel/check.sh\n"),
    (".github/actions/setup/action.yml", "      run: bazel test --test_env=CI=true //..."),
    (
        ".github/workflows/ci.yml",
        "      - run: bazel test --test_tag_filters=-run_by_wrapper //...",
    ),
];

/// A root `.bazelrc` as the checkout's: the filter that keeps compiled tests to their wrappers, a
/// variable with a value, the strict action environment, the sandbox, and the machine-local file.
const CLEAN_BAZELRC: &str = "# --test_env=PATH, in a comment
build --incompatible_strict_action_env
build --spawn_strategy=sandboxed
test --test_tag_filters=-run_by_wrapper
test:ci --test_tag_filters=-run_by_wrapper,-slow
test --test_env=LANG=C.UTF-8
try-import %workspace%/.bazelrc.local
";

/// Tests wrapped as `xtask_test` and `cargo_package` wrap them: compiled tests tagged
/// `run_by_wrapper`, a doc test `manual`, and the `sh_test`s that run them, one with a variable,
/// and a macro that forwards to a native rule that is not a test rule.
const CLEAN_STARLARK: &str = r#"
def wrapped_test(name, env = {}):
    sh_test(
        name = name,
        srcs = ["//bazel:crate_test.sh"],
        args = ["--path", "empty", "--", "$(rootpath :{}_bin)".format(name)],
        data = [":" + name + "_bin", HERMETIC],
        env = env,
    )

def xtask_test(name, binary):
    sh_test(
        name = name,
        srcs = ["//bazel:xtask_test.sh"],
        args = hermetic_options() + ["$(rootpath :{})".format(binary)],
        data = [":" + binary] + PINNED_TOOLS,
        tags = ["cpu:4"],
    )

def crate_tests(name):
    rust_test(name = name + "_unit_test_bin", crate = ":" + name, tags = [RUN_BY_WRAPPER])
    wrapped_test(name + "_unit_test", env = {"VK_DRIVER_FILES": "$(rootpath :icd.json)"})
    rust_doc_test(name = name + "_doc_test_bin", crate = ":" + name, tags = ["manual"])
    wrapped_test(name + "_doc_test")

def filegroup(**kwargs):
    native.filegroup(**kwargs)
"#;

// Goal: the guard's checker reports each form it refuses, planted alone in a text where nothing
// else is wrong, and nothing on clean texts, so that a checker that found nothing could not pass
// `no_test_reads_the_host_environment` on today's tree.
#[test]
fn the_guard_fires_on_every_banned_form() {
    let wrapper = "sh_test(name = \"w\", srcs = [\"//bazel:crate_test.sh\"])\n";
    let tags: Vec<(String, String)> = BANNED_TAGS
        .iter()
        .map(|tag| {
            (format!("{wrapper}sh_test(name = \"t\", tags = [\"{tag}\"])"), format!("`{tag}`"))
        })
        .collect();
    let planted = PLANTED
        .iter()
        .map(|(path, text, expected)| (*path, (*text).to_owned(), (*expected).to_owned()))
        .chain(tags.into_iter().map(|(text, expected)| ("BUILD.bazel", text, expected)));
    for (path, text, expected) in planted {
        assert!(is_guarded(path), "the guard reads a file at {path}");
        let findings = host_environment_findings(&[(path.to_owned(), text.clone())]);
        assert!(
            findings.iter().any(|finding| finding.contains(&expected)),
            "{path}: {text:?} should be reported as {expected:?}, but the findings are {findings:?}"
        );
    }
    for (path, text) in CLEAN {
        assert!(is_guarded(path), "the guard reads a file at {path}");
        let findings = host_environment_findings(&[((*path).to_owned(), (*text).to_owned())]);
        assert!(findings.is_empty(), "{path}: {text:?} is clean, but: {findings:?}");
    }
    // A plain call of a test rule's name is a call of the build's macro, judged in the macro's
    // body, only in a file that defines that macro or loads it from the very `.bzl` file that
    // defines it. A call with no `load`, with another repository's, or with a `load` from a `.bzl`
    // file that only passes the rule on is the rule, and so is every `native.<name>(` call, also in
    // a file that loads the macro. A `def cc_test` that does not forward to `native.cc_test`
    // changes nothing.
    let load = |label: &str| format!("load(\"{label}\", \"cc_test\")\n");
    let cases = [
        ("BUILD.bazel", String::new(), true),
        ("BUILD.bazel", load("@rules_cc//cc:defs.bzl"), true),
        ("BUILD.bazel", load("//bazel:rules.bzl"), true),
        ("BUILD.bazel", load(":a.bzl"), true),
        ("BUILD.bazel", load("//bazel:a.bzl"), false),
        ("BUILD.bazel", load("@//bazel:a.bzl"), false),
        ("BUILD.bazel", load("@@//bazel:a.bzl"), false),
        ("bazel/BUILD.bazel", load(":a.bzl"), false),
        ("bazel/b.bzl", format!("{}def b(name):\n    native.", load("//bazel:a.bzl")), true),
    ];
    for (path, head, is_rule) in cases {
        let files = [
            ("bazel/a.bzl".to_owned(), "def cc_test(name):\n    _gen(name = name)".to_owned()),
            ("bazel/rules.bzl".to_owned(), REEXPORT.to_owned()),
            (path.to_owned(), format!("{head}cc_test(name = \"t\", srcs = [\"t.cc\"])")),
        ];
        let found = host_environment_findings(&files);
        let rule = format!("{path}: the test rule `cc_test`");
        let reported = found.iter().any(|finding| finding.starts_with(&rule));
        assert_eq!(reported, is_rule, "{path} after {head:?}: the findings are {found:?}");
        assert!(is_rule || found.is_empty(), "a macro's call is judged in its body: {found:?}");
    }
    // A `native.<name>(` call is the rule in a file that does not take the name either.
    let shadowed = [
        ("a.bzl".to_owned(), "def cc_test(name):\n    my_rule(name = name)".to_owned()),
        ("b.bzl".to_owned(), "def b(name):\n    native.cc_test (name = name)".to_owned()),
    ];
    let found = host_environment_findings(&shadowed);
    let native = "b.bzl: the test rule `cc_test`";
    assert!(found.iter().any(|finding| finding.starts_with(native)), "{found:?}");
}

/// A `.bzl` file that passes the real `cc_test` on, as Bazel lets one: loaded under another
/// name and assigned, since a file cannot load what another file only loaded.
const REEXPORT: &str = r#"load("@rules_cc//cc:defs.bzl", _cc_test = "cc_test")
cc_test = _cc_test
"#;

// Goal: a `.bzl` file that only loads the build's own macro and passes it on defines no macro, so
// a plain call loaded from it is judged as the rule and reported (ADR-20261216-0158, point 2).
#[test]
fn a_hub_of_the_builds_own_macro_is_the_rule() {
    let files = [
        ("bazel/a.bzl".to_owned(), "def cc_test(name):\n    _gen(name = name)".to_owned()),
        ("bazel/hub.bzl".to_owned(), OWN_REEXPORT.to_owned()),
        (
            "BUILD.bazel".to_owned(),
            "load(\"//bazel:hub.bzl\", \"cc_test\")\ncc_test(name = \"t\", srcs = [\"t.cc\"])"
                .to_owned(),
        ),
    ];
    let found = host_environment_findings(&files);
    assert!(
        !found.iter().any(|finding| finding.starts_with("bazel/")),
        "the macro and the hub are clean, but the findings are {found:?}"
    );
    let rule = "BUILD.bazel: the test rule `cc_test`";
    assert!(
        found.iter().any(|finding| finding.starts_with(rule)),
        "a call loaded from a hub of the build's macro is the rule, but the findings are {found:?}"
    );
}

/// A `.bzl` file that passes the build's own `cc_test` macro on: loaded from the file that
/// defines it, under another name, and assigned.
const OWN_REEXPORT: &str = r#"load("//bazel:a.bzl", _cc_test = "cc_test")
cc_test = _cc_test
"#;

// Goal: the guard walks into `docs/` and `.claude/`, where Bazel would load a package too, and
// skips the agents' worktrees, git's directory, Bazel's links, cargo's outputs, the local tools
// and mutants' outputs.
#[test]
fn the_guard_walks_docs_and_claude_but_not_worktrees() {
    let walked =
        ["docs", "docs/design", ".claude", ".claude/skills", ".github/actions/bazel-macos"];
    let skipped = [
        ".claude/worktrees",
        ".git",
        ".bazel",
        "target",
        "lints/target",
        "bazel-out",
        "tools-local",
        "mutants.out",
        "mutants.out.old",
    ];
    for relative in walked {
        assert!(is_walked(relative), "the guard walks into {relative}");
    }
    for relative in skipped {
        assert!(!is_walked(relative), "the guard skips {relative}");
    }
}

/// The hermetic wrappers in `bazel/`, one of which is the `srcs` of every `sh_test`
/// (ADR-20261206-1406, point 1).
const WRAPPERS: &[&str] = &[
    "//bazel:crate_test.sh",
    "//bazel:xtask_test.sh",
    "//bazel:checkout_test.sh",
    "//bazel/deny:deny_test.sh",
];

/// The tags that run a test outside the sandbox, give it the network, or keep its result out of
/// a cache, so that it could depend on the host.
const BANNED_TAGS: &[&str] = &[
    "no-remote",
    "no-remote-exec",
    "no-remote-cache",
    "no-cache",
    "external",
    "local",
    "no-sandbox",
    "requires-network",
];

/// The flags that give a test or an action a variable: none may pass a host one through.
const ENV_FLAGS: &[&str] = &["--test_env", "--action_env", "--host_action_env"];

/// The test rules whose calls the guard judges by their arguments; no macro may take their names.
const JUDGED_RULES: &[&str] = &["sh_test", "rust_test", "rust_doc_test"];

/// The variables that name the checkout's root, in a `--bazelrc` path: `bazel run`'s, as
/// `bazel/ratchet.sh` uses it, and GitHub Actions'.
const ROOT_VARIABLES: &[&str] = &[
    "$BUILD_WORKSPACE_DIRECTORY",
    "${BUILD_WORKSPACE_DIRECTORY}",
    "$GITHUB_WORKSPACE",
    "${GITHUB_WORKSPACE}",
];

/// The flags that choose where a spawn runs: none may choose `local` or `standalone`.
const STRATEGY_FLAGS: &[&str] =
    &["--spawn_strategy", "--strategy", "--strategy_regexp", "--test_strategy"];

/// The most directories `guarded_files` walks.
const GUARD_DIRECTORIES_MAX: u32 = 1024;

/// Whether `path` is a Starlark file of the build: a `*.bzl`, `BUILD.bazel` or `BUILD` file, in
/// any directory.
fn is_starlark(path: &str) -> bool {
    let file = Path::new(path);
    file.extension().is_some_and(|extension| extension == "bzl")
        || file.file_name().is_some_and(|name| name == "BUILD.bazel" || name == "BUILD")
}

/// Whether `path` is a bazelrc of the checkout: `.bazelrc`, or any `*.bazelrc` it may import.
/// `.bazelrc.local` is not: it is machine-local, written by `bazel/bazel.sh`.
fn is_bazelrc(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".bazelrc"))
}

/// Whether the guard reads `path`: a Starlark file, a bazelrc, every script (`*.sh`) in `bazel/`
/// and below `.github/` (`bazel.sh` with what it writes into `.bazelrc.local`), the `justfile`,
/// a workflow, or a composite action, whose `run:` steps can pass flags too.
fn is_guarded(path: &str) -> bool {
    let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let extension = Path::new(path).extension().and_then(|extension| extension.to_str());
    let yaml = matches!(extension, Some("yml" | "yaml"));
    let script = extension == Some("sh");
    is_starlark(path)
        || is_bazelrc(path)
        || path == "justfile"
        || ((path.starts_with("bazel/") || path.starts_with(".github/")) && script)
        || (path.starts_with(".github/workflows/") && yaml)
        || (path.starts_with(".github/actions/") && (name == "action.yml" || name == "action.yaml"))
}

/// Whether the guard walks into the directory at `relative`, a path from the root: not into a
/// directory named `.git`, `.bazel`, `target` or `tools-local`, nor into the agents' worktrees
/// (`.claude/worktrees`), nor at the root into one whose name starts with `bazel-` or
/// `mutants.out`.
fn is_walked(relative: &str) -> bool {
    assert!(!relative.is_empty(), "the root itself is always walked");
    assert!(!relative.starts_with('/'), "{relative} is relative to the root");
    let name = relative.rsplit('/').next().unwrap_or(relative);
    let at_root = !relative.contains('/');
    !([".git", ".bazel", "target", "tools-local"].contains(&name)
        || (at_root && ["bazel-", "mutants.out"].iter().any(|start| name.starts_with(start)))
        || relative == ".claude/worktrees")
}

/// The files of the checkout below `root` that the guard reads, as sorted (path, text) pairs. It
/// leaves out a directory named `.git`, `.bazel`, `target` or `tools-local`, at any depth (git's
/// directory, Bazel's convenience links, cargo's outputs, also those of `lints/`), the agents'
/// worktrees (`.claude/worktrees`), which are other checkouts, and at the root a directory whose
/// name starts with `bazel-` (Bazel's links under its default prefix) or `mutants.out`. It reads
/// `docs/` and `.claude/`, where Bazel loads a package too. Under Bazel its data is
/// `//:checkout`, which leaves out the other names at the root only (and `target` also in
/// `lints/` and `apps/taskui/`, through `.bazelignore` and `all_files`), so a checked-in one
/// below the root may be read, and the guard reads more there than under cargo, never fewer.
/// Below the root, a directory named `bazel-*`, such as `.github/actions/bazel-macos`, is read.
/// It follows no link to a directory, so that it stays in the checkout.
fn guarded_files(root: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    for _ in 0..GUARD_DIRECTORIES_MAX {
        let Some(directory) = directories.pop() else { break };
        for listed in fs::read_dir(&directory).expect("the directory is readable") {
            let entry = listed.expect("the entry is readable");
            let path = entry.path();
            let relative = path.strip_prefix(root).expect("below the root").to_string_lossy();
            let is_directory = entry.file_type().expect("the entry has a type").is_dir();
            if is_directory && is_walked(&relative) {
                directories.push(path.clone());
            }
            if !is_directory && is_guarded(&relative) {
                files.push((relative.into_owned(), read(&path)));
            }
        }
    }
    assert!(directories.is_empty(), "more than {GUARD_DIRECTORIES_MAX} directories to walk");
    files.sort();
    files
}

/// What in `files`, (path, text) pairs, could let a Bazel test read the host's environment, one
/// finding per form, each naming its file. Whole-line comments are not read.
fn host_environment_findings(files: &[(String, String)]) -> Vec<String> {
    let uncommented = |text: &str| -> String {
        let lines = text.lines().filter(|line| !line.trim_start().starts_with('#'));
        lines.collect::<Vec<_>>().join("\n")
    };
    let starlark: Vec<(&str, String)> = files
        .iter()
        .filter(|(path, _)| is_starlark(path))
        .map(|(path, text)| (path.as_str(), uncommented(text)))
        .collect();
    let definitions: Vec<(&str, Vec<&str>)> =
        starlark.iter().map(|(path, code)| (*path, defined(code))).collect();
    let mut findings = Vec::new();
    for (path, text) in files {
        let code = uncommented(text);
        let mut found = flag_findings(&code);
        if is_starlark(path) {
            found.extend(starlark_findings(path, &code, &definitions));
        }
        if is_bazelrc(path) {
            found.extend(bazelrc_findings(path, &code, files));
        }
        for value in flag_values(&code, "--bazelrc") {
            if !is_read_rc(&value, files) {
                found.push(format!(
                    "`--bazelrc={value}` reads a file the guard does not read; name it `*.bazelrc`"
                ));
            }
        }
        findings.extend(found.into_iter().map(|finding| format!("{path}: {finding}")));
    }
    findings
}

/// Whether a bazelrc that a `--bazelrc` flag or an `import` names, `named`, is one the guard
/// reads: a file of `files`, below the checkout's root, or the machine-local `.bazelrc.local`
/// there, which `bazel/bazel.sh` writes and the guard reads. A name is relative to the root, or
/// starts with `%workspace%/` or a variable that names the root (`ROOT_VARIABLES`); any other
/// variable, such as `$HOME`, names a file outside the checkout.
fn is_read_rc(named: &str, files: &[(String, String)]) -> bool {
    assert!(files.iter().all(|(path, _)| !path.starts_with('/')), "paths are relative");
    let relative = match named.split_once('/') {
        Some((first, rest)) if first == "%workspace%" || ROOT_VARIABLES.contains(&first) => rest,
        _ if named.starts_with('$') || named.starts_with('/') => return false,
        _ => named.strip_prefix("./").unwrap_or(named),
    };
    relative == ".bazelrc.local" || files.iter().any(|(path, _)| path == relative)
}

/// The flags of `code` that undo the hermetic environment: an env flag that passes a host
/// variable through to a test or an action (a name without a value), or that names `PATH` or
/// `HOME`, with or without a value; a `--test_tag_filters` without `-run_by_wrapper`, which lets
/// `bazel test` run a compiled test without its wrapper; a strategy flag that runs spawns
/// `local` or `standalone`, outside the sandbox; a `--modify_execution_info` that adds a banned
/// tag; and turning `--incompatible_strict_action_env` off, which hands every action the
/// client's `PATH`.
fn flag_findings(code: &str) -> Vec<String> {
    assert!(code.lines().all(|line| !line.trim_start().starts_with('#')), "comments are removed");
    let mut findings = Vec::new();
    for flag in ENV_FLAGS {
        for value in flag_values(code, flag) {
            match value.split_once('=') {
                None => findings.push(format!("`{flag}` passes the host's `{value}` through")),
                Some((name, _)) if name == "PATH" || name == "HOME" => {
                    findings.push(format!("`{flag}` sets `{name}`"));
                }
                Some(_) => {}
            }
        }
    }
    for value in flag_values(code, "--test_tag_filters") {
        if !value.split(',').any(|tag| tag == "-run_by_wrapper") {
            findings.push(format!(
                "`--test_tag_filters={value}` lacks `-run_by_wrapper`, so `bazel test` would run \
                 a compiled test without its wrapper"
            ));
        }
    }
    for flag in STRATEGY_FLAGS {
        for value in flag_values(code, flag) {
            let strategies = value.rsplit_once('=').map_or(value.as_str(), |(_, after)| after);
            if strategies.split(',').any(|strategy| ["local", "standalone"].contains(&strategy)) {
                findings.push(format!("`{flag}={value}` runs outside the sandbox"));
            }
        }
    }
    // `<mnemonic regex>=+<key>`, comma-separated: a `+` adds the key, as a tag would.
    for value in flag_values(code, "--modify_execution_info") {
        let added = value.split(',').filter_map(|entry| entry.rsplit_once("=+"));
        for (_, key) in added.filter(|(_, key)| BANNED_TAGS.contains(key)) {
            findings.push(format!("`--modify_execution_info` gives spawns the tag `{key}`"));
        }
    }
    let strict = flag_values(code, "--incompatible_strict_action_env");
    let off = strict.iter().any(|value| ["false", "0", "no"].contains(&value.as_str()));
    if off || !flag_values(code, "--noincompatible_strict_action_env").is_empty() {
        findings.push("turning off `--incompatible_strict_action_env` passes `PATH`".to_owned());
    }
    findings
}

/// The values that `code` gives `flag`: after a `=`, after spaces, or empty when the flag stands
/// alone. A longer flag that starts with `flag` (`--strategy_regexp` for `--strategy`) is not it.
fn flag_values(code: &str, flag: &str) -> Vec<String> {
    let token = |text: &str| -> String {
        let start = text.trim_start_matches([' ', '\t', '"', '\'']);
        let end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | ';');
        start.chars().take_while(|c| !end(*c)).collect()
    };
    let mut values = Vec::new();
    for (start, _) in code.match_indices(flag) {
        let rest = &code[start + flag.len()..];
        if let Some(value) = rest.strip_prefix('=') {
            values.push(token(value));
        } else if rest.starts_with([' ', '\t']) {
            values.push(token(rest));
        } else if rest.is_empty() || rest.starts_with(['\n', '"', '\'', '\\', ';']) {
            values.push(String::new());
        } else {
            // A longer flag, such as `--strategy_regexp` for `--strategy`.
        }
    }
    assert!(flag.starts_with("--"), "{flag} starts with --");
    assert!(!flag.contains('='), "{flag} is a flag's name, without a value");
    values
}

/// The findings of a bazelrc, `path`, beyond its flags: the root `.bazelrc` must keep a
/// `test --test_tag_filters` with `-run_by_wrapper`, and each `import` or `try-import` must name a
/// file below `%workspace%` that `files` holds, or `.bazelrc.local`, which `bazel/bazel.sh` writes
/// and the guard reads there.
fn bazelrc_findings(path: &str, code: &str, files: &[(String, String)]) -> Vec<String> {
    assert!(is_bazelrc(path), "{path} is a bazelrc");
    let mut findings = Vec::new();
    let filters = code.lines().any(|line| {
        line.split_whitespace().next() == Some("test")
            && flag_values(line, "--test_tag_filters")
                .iter()
                .any(|value| value.split(',').any(|tag| tag == "-run_by_wrapper"))
    });
    if path == ".bazelrc" && !filters {
        findings.push(
            "no `test --test_tag_filters=-run_by_wrapper`, so `bazel test` would run every \
             compiled test without its wrapper"
                .to_owned(),
        );
    }
    for line in code.lines() {
        let mut words = line.split_whitespace();
        let Some(command @ ("import" | "try-import")) = words.next() else { continue };
        let target = words.next().unwrap_or_default();
        if !target.starts_with("%workspace%/") {
            findings.push(format!("`{command}` reads {target}, outside the checkout"));
        } else if !is_read_rc(target, files) {
            findings.push(format!(
                "`{command}` reads {target}, which the guard does not read; name it `*.bazelrc`"
            ));
        } else {
            // A bazelrc the guard reads, or `.bazelrc.local`.
        }
    }
    findings
}

/// The forms of a Starlark file's `code` that let a test read the host: `env_inherit`, a banned
/// tag, `local = True`, a `PATH` set in an `env`, a custom test rule, a macro named `sh_test`,
/// `rust_test` or `rust_doc_test`, a test-rule-named macro that forwards to `native.<its name>`,
/// and a test that runs no hermetic wrapper. `definitions` are the functions each of the
/// build's Starlark files defines: a plain call of one that `code`, the file at `path`, defines,
/// or loads from the very `.bzl` file that defines it, is judged in the macro's body; any other
/// call of a test rule's name, and every `native.<name>` call, is judged where it is made, as the
/// rule.
fn starlark_findings(path: &str, code: &str, definitions: &[(&str, Vec<&str>)]) -> Vec<String> {
    assert!(code.lines().all(|line| !line.trim_start().starts_with('#')), "comments are removed");
    let mut findings = Vec::new();
    let calls = calls(code);
    let own = own_macros(path, code, definitions);
    let is_test_rule = |name: &str| name.ends_with("_test") || name.ends_with("_test_suite");
    for name in defined(code) {
        let forwards = calls.iter().any(|(called, _, native)| *native && *called == name);
        if JUDGED_RULES.contains(&name) || (is_test_rule(name) && forwards) {
            findings.push(format!(
                "the macro `{name}` shadows the rule of that name, so the guard cannot tell \
                 their calls apart; give it a name of its own"
            ));
        }
    }
    if code.contains("env_inherit") {
        findings.push("`env_inherit` passes host variables to a test".to_owned());
    }
    for tag in BANNED_TAGS {
        if code.contains(&format!("\"{tag}\"")) || code.contains(&format!("'{tag}'")) {
            findings.push(format!("the tag `{tag}` lets a test depend on the host"));
        }
    }
    if assigns(code, "local", Some("True")) {
        findings.push("`local = True` runs a test outside the sandbox".to_owned());
    }
    if code.contains("\"PATH\"") || code.contains("'PATH'") || assigns(code, "PATH", None) {
        findings.push("a test's `PATH` is set in Starlark; the wrappers set it".to_owned());
    }
    if assigns(code, "test", Some("True")) {
        findings.push("a custom test rule (`test = True`) runs no hermetic wrapper".to_owned());
    }
    let wrapped = calls.iter().any(|(name, args, _)| *name == "sh_test" && runs_a_wrapper(args));
    for (name, args, native) in calls {
        // A test rule's name ends in `_test`, or in `_test_suite`, as rules_rust's
        // `rust_test_suite`, which creates a `rust_test` per file; the native `test_suite` only
        // groups tests. A plain call of a macro this file defines, or loads from the very `.bzl`
        // file that defines it, is judged in the macro's body; any other call of a test rule's
        // name, and every `native.<name>(` call, is the rule itself, whatever macro takes its
        // name.
        if !is_test_rule(name) || (!native && own.contains(&name)) {
            continue;
        }
        let (needed, tagged) = match name {
            "sh_test" => {
                if !runs_a_wrapper(args) {
                    findings.push("an `sh_test` that runs no hermetic wrapper".to_owned());
                }
                continue;
            }
            "rust_test" => ("run_by_wrapper", args.contains("RUN_BY_WRAPPER")),
            "rust_doc_test" => ("manual", false),
            _ => {
                findings.push(format!("the test rule `{name}`, which runs no hermetic wrapper"));
                continue;
            }
        };
        if !tagged && !args.contains(&format!("\"{needed}\"")) {
            findings.push(format!("a `{name}` not tagged `{needed}`, which `bazel test` runs"));
        }
        if !wrapped {
            findings.push(format!("a `{name}` in a file with no wrapper `sh_test` to run it"));
        }
    }
    findings
}

/// Whether an `sh_test`'s arguments `args` make one of the hermetic wrappers its only source.
fn runs_a_wrapper(args: &str) -> bool {
    WRAPPERS.iter().any(|wrapper| args.contains(&format!("srcs = [\"{wrapper}\"]")))
}

/// Whether `code` assigns the whole word `word`, as a keyword argument or a variable, and, if
/// `value` is given, a value that starts with it.
fn assigns(code: &str, word: &str, value: Option<&str>) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices(word).any(|(start, _)| {
        let whole = !code[..start].chars().next_back().is_some_and(ident);
        let after = code[start + word.len()..].trim_start();
        let assigned = after.strip_prefix('=').filter(|rest| !rest.starts_with('='));
        whole
            && assigned.is_some_and(|rest| {
                value.is_none_or(|prefix| rest.trim_start().starts_with(prefix))
            })
    })
}

/// The names under which a plain call in `code`, the file at `path`, is a call of one of the
/// build's own macros: the functions `code` defines, and those it loads from a `.bzl` file of
/// this repository that itself defines them (`definitions`), under the name the `load` gives
/// them. A name that a `.bzl` file only loads and passes on is not its macro.
fn own_macros<'code>(
    path: &str,
    code: &'code str,
    definitions: &[(&str, Vec<&str>)],
) -> Vec<&'code str> {
    assert!(is_starlark(path), "only a Starlark file has macros: {path}");
    let unquoted = |text: &'code str| text.trim().trim_matches(['"', '\'']);
    let mut own = defined(code);
    for (name, args, native) in calls(code) {
        if name != "load" || native {
            continue;
        }
        let mut items = args.split(',').map(str::trim).filter(|item| !item.is_empty());
        let loaded = loaded_path(unquoted(items.next().unwrap_or_default()), path);
        let Some(names) = definitions.iter().find(|(file, _)| Some(*file) == loaded.as_deref())
        else {
            continue;
        };
        for item in items {
            let (alias, symbol) = item.split_once('=').unwrap_or((item, item));
            if names.1.contains(&unquoted(symbol)) {
                own.push(unquoted(alias));
            }
        }
    }
    assert!(own.iter().all(|name| !name.is_empty()), "every own macro has a name: {own:?}");
    own
}

/// The path from the root of the `.bzl` file that a `load` `label` in the file at `from` names,
/// if the label is this repository's: `//pkg:name.bzl` (also `@//` or `@@//`) is `pkg/name.bzl`,
/// and `:name.bzl` is `name.bzl` in `from`'s directory. Another repository's label is `None`.
/// Bazel resolves `:` against the file's package, the nearest directory above it with a `BUILD`
/// file, which differs from its directory only for a `.bzl` file in a directory with no `BUILD`
/// file; none exists, so this is a known limit.
fn loaded_path(label: &str, from: &str) -> Option<String> {
    let absolute = ["@@//", "@//", "//"].iter().find_map(|prefix| label.strip_prefix(prefix));
    let (package, name) = match absolute {
        Some(rest) => rest.split_once(':')?,
        None => {
            (from.rsplit_once('/').map_or("", |(directory, _)| directory), label.strip_prefix(':')?)
        }
    };
    let path = if package.is_empty() { name.to_owned() } else { format!("{package}/{name}") };
    assert!(!path.starts_with('/'), "a loaded path is relative to the root: {path}");
    assert!(is_starlark(from), "only a Starlark file loads: {from}");
    Some(path)
}

/// The functions that Starlark `code` defines with `def`.
fn defined(code: &str) -> Vec<&str> {
    let names: Vec<&str> = code
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("def "))
        .filter_map(|rest| rest.split_once('(').map(|(name, _)| name.trim()))
        .collect();
    assert!(names.iter().all(|name| !name.is_empty()), "every def names its function");
    names
}

/// The calls in Starlark `code`, as (name, arguments, native) triples: each name before a `(`,
/// the last part of a dotted one (`native.sh_test`), with the text up to its matching `)`, or to
/// the end, and whether it is called as `native.<name>`. A `def` is not a call.
fn calls(code: &str) -> Vec<(&str, &str, bool)> {
    // A `(` in a comment would read as a call.
    assert!(code.lines().all(|line| !line.trim_start().starts_with('#')), "comments are removed");
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    for (open, _) in code.match_indices('(') {
        // Starlark allows spaces between a name and its `(`.
        let before = code[..open].trim_end_matches([' ', '\t']);
        let start = before
            .char_indices()
            .rev()
            .find(|(_, c)| !ident(*c))
            .map_or(0, |(index, c)| index + c.len_utf8());
        let name = &before[start..];
        let keyword = before[..start].trim_end().rsplit(|c: char| !ident(c)).next();
        if name.is_empty() || keyword == Some("def") {
            continue;
        }
        // The `(` at `open` counts first, so the depth is 1 or more before any `)`.
        let mut depth = 0_u32;
        let close = code[open..]
            .char_indices()
            .find_map(|(index, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(open + index)
            })
            .unwrap_or(code.len());
        let native = before[..start].trim_end().ends_with("native.");
        found.push((name, &code[open + 1..close], native));
    }
    found
}

/// Asserts that `_with_git` adds the variable `NAMI_TEST_GIT`, which names the MARKER file of the
/// host's pinned git, to the tests' environment, that MARKER and its tree to their data, and
/// nothing else, and that taskui's tests alone go through it.
fn assert_only_taskui_gets_the_pinned_git(source: &str) {
    let once = [
        "\nTEST_GIT = \"NAMI_TEST_GIT\"\n",
        "\nTEST_GIT_LINUX = \"@test_tools\"\n",
        "\nTEST_GIT_MACOS = \"@test_tools_macos\"\n",
        "\n    return _with_git(tools) if name == \"taskui\" else tools\n\n",
    ];
    for line in once {
        assert_eq!(source.matches(line).count(), 1, "taskui alone gets the pinned git: {line}");
    }
    assert_eq!(source.matches("_with_git(").count(), 2, "`_with_git` is defined and called once");
    let (_, after) = source.split_once("\ndef _with_git(tools):\n").expect("its definition");
    let (function, _) = after.split_once("\ndef ").expect("a function follows it");
    let (_, code) = function.rsplit_once("    \"\"\"\n").expect("it has a docstring");
    let expected = r#"    marker = "$(rootpath {}//:MARKER)"
    return struct(
        env = tools.env | by_host(
            {TEST_GIT: marker.format(TEST_GIT_LINUX)},
            {TEST_GIT: marker.format(TEST_GIT_MACOS)},
        ),
        needs = tools.needs,
        data = tools.data + by_host(
            [TEST_GIT_LINUX + "//:MARKER", TEST_GIT_LINUX + "//:tree"],
            [TEST_GIT_MACOS + "//:MARKER", TEST_GIT_MACOS + "//:tree"],
        ),
        toolchains = tools.toolchains,
    )
"#;
    assert_eq!(code, expected, "`_with_git` adds the pinned git's path and tree, and no more");
}

/// Asserts that `cargo_package` hands `_pinned_test_tools`'s environment, `--needs`, data and
/// toolchains to the wrappers of the unit tests, the binary's unit tests and the integration
/// tests, and that `wrapped_test` passes `--needs` to `crate_test.sh`.
fn assert_tests_get_the_pinned_tools(source: &str) {
    let wiring = [
        ("    pinned = _pinned_test_tools(name)\n", 1),
        ("    test_env = pinned.env or test_env\n", 1),
        ("env = test_env,\n", 2),
        ("env = (pinned.env or {}) | binary,\n", 1),
        ("needs = pinned.needs,\n", 3),
        ("data = pinned.data,\n", 2),
        ("data = pinned.data + ([\":\" + name] if has_bin else []),\n", 1),
        ("toolchains = pinned.toolchains,\n", 3),
        ("args = [\"--path\", path] + needs + [\"--\", ", 1),
    ];
    for (line, count) in wiring {
        assert_eq!(source.matches(line).count(), count, "the tests get the pinned tools: {line}");
    }
}

/// The fake runfiles tree, base programs and pinned trees, below a scratch directory.
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
struct Trees {
    /// The MARKER file of the fake `@test_tools`.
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

#[cfg(target_os = "linux")]
impl Fake {
    /// A fresh fake below a scratch directory named for `name` and this process. Its path is
    /// resolved, as the fake test records `$PWD`, so that a link in `TMPDIR` does not differ.
    fn new(name: &str) -> Self {
        let named = env::temp_dir().join(format!("nami-bazel-hermetic-{name}-{}", process::id()));
        remove(&named);
        fs::create_dir_all(&named).expect("the scratch directory is writable");
        let scratch = canonical(&named);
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
#[cfg(target_os = "linux")]
fn fake_trees(directory: &Path, bash: &Path) -> Trees {
    let script = |path: &Path| {
        write(path, &format!("#!{}\necho fake\n", bash.display()), 0o755);
        path.to_path_buf()
    };
    let tools = directory.join("test_tools/MARKER");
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
#[cfg(target_os = "linux")]
struct Record {
    /// The lines, split at their first `=`.
    entries: Vec<(String, String)>,
}

#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
fn assert_ran_below(test_tmpdir: &Path, parent: &Path) {
    let ran_in = PathBuf::from(read(&test_tmpdir.join("ran-in")).trim_end());
    assert!(ran_in.ends_with("checkout"), "the test runs in the copy: {}", ran_in.display());
    let scratch = ran_in.parent().expect("the copy has a parent");
    assert_eq!(scratch.parent(), Some(parent), "the scratch directory is below its parent");
    assert!(!scratch.exists(), "the wrapper removes its scratch directory");
}

/// The programs that `HERMETIC_BASE` in `bazel/hermetic.sh` lists on Linux: the common list, and
/// the line that adds Linux's own.
#[cfg(target_os = "linux")]
fn base_list() -> Vec<String> {
    let mut programs = Vec::new();
    for opening in ["HERMETIC_BASE=(", "Linux) HERMETIC_BASE+=("] {
        programs.extend(hermetic_list(opening));
    }
    assert!(programs.iter().any(|program| program == "bash"), "bash is in the base");
    assert!(!programs.iter().any(|program| program == "cpio"), "cpio is not in the base");
    programs
}

/// The words of the shell array in `bazel/hermetic.sh` that starts at the first `opening`, up to
/// its `)`, over as many lines as it spans: one of `HERMETIC_BASE`'s lists of programs, such as
/// the common list `HERMETIC_BASE=(`.
#[cfg(target_os = "linux")]
fn hermetic_list(opening: &str) -> Vec<String> {
    let script = read(&xtask::workspace_root().join("bazel/hermetic.sh"));
    let start = script.find(opening).unwrap_or_else(|| panic!("hermetic.sh has {opening}"));
    let rest = &script[start + opening.len()..];
    let end = rest.find(')').expect("the list ends");
    let words: Vec<String> = rest[..end].split_whitespace().map(str::to_owned).collect();
    assert!(!words.is_empty(), "the list that starts at {opening} names programs");
    words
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
#[cfg(target_os = "linux")]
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

/// Writes `contents` to `path` with the fixed modification time, then gives it `mode`. A child
/// `sh` writes it, and this process opens it only for reading, so that it never holds the file
/// open for writing: under libtest, a thread that forks meanwhile hands the descriptor to its
/// child until that child's `exec`, and running a program written so then fails with "Text file
/// busy".
/// `contents` goes to `sh` as one argument, which Linux caps at 128 KiB.
#[cfg(target_os = "linux")]
fn write(path: &Path, contents: &str, mode: u32) {
    let parent = path.parent().expect("a file below the scratch directory");
    fs::create_dir_all(parent).expect("the scratch directory is writable");
    let status = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh", contents])
        .arg(path)
        .status()
        .expect("sh runs, given a text under 128 KiB, Linux's cap on one argument");
    assert!(status.success(), "sh writes {}: {status}", path.display());
    let file = fs::File::open(path).expect("the scratch file opens");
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
#[cfg(target_os = "linux")]
fn canonical(given: impl AsRef<Path>) -> PathBuf {
    let path = given.as_ref();
    assert!(path.is_absolute(), "{} is absolute", path.display());
    fs::canonicalize(path).unwrap_or_else(|error| panic!("{} resolves: {error}", path.display()))
}

/// A wrapper's standard output and error.
#[cfg(target_os = "linux")]
fn text(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!("{stdout}{stderr}")
}

/// The fixed modification time of every file of the fake tree.
#[cfg(target_os = "linux")]
fn modified() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(MODIFIED_SECONDS)
}

/// Asserts that `checkout` holds exactly the files `expected` and `bazel/hermetic.sh`, each a
/// regular file with the contents and mode of its runfile, and, but for hermetic.sh, the fixed
/// modification time.
#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
fn remove(directory: &Path) {
    if !directory.exists() {
        return;
    }
    let status = Command::new("chmod").arg("-R").arg("u+w").arg(directory).status();
    assert!(status.expect("chmod starts").success(), "{} is made writable", directory.display());
    fs::remove_dir_all(directory).expect("the scratch directory is removable");
    assert!(!directory.exists(), "{} is removed", directory.display());
}
