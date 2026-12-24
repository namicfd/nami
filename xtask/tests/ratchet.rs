//! The ratchet (ADR-0022) against fake heads: trees that loosen a rule in one way each, run
//! through stand-ins for the head's xtask and for cargo.
//!
//! The base is a small nami tree with real tidy fixtures, the real rule registry, a CODEOWNERS
//! and one fake lint. Its tidy is the code under test, as in CI. A head's xtask is the real one
//! behind a filter that drops some of what it reports, which is what a loosened rule looks like
//! from outside. cargo is a script whose "lint library" is a list of `line:column` places in
//! `fake-lint.txt` in `lints/src/`.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, process};

use xtask::ratchet;
use xtask::ratchet::observations::{Covered, Observations, Run};
use xtask::ratchet::review::{
    AUTHOR_APP, Actor, Pull, REVIEWER_APP, Review, Reviews, Thread, ThreadPage,
};
use xtask::ratchet::tree::Scratch;
use xtask::ratchet::{
    Check, Faults, Finding, Reason, ReviewSource, STEPS, Step, Tools, Verdict, canonical, check,
    check_all, deferred, judge, judge_all, judge_unobserved, observe, scope, settled,
};

/// A head's xtask: runs the real one and drops every output line that matches `@DROP@`, for the
/// subcommand option `@ONLY@` (`--file`, `--root`), or for all when it is `any`. A tidy run left
/// without a violation exits 0, as the real one would. `tidy --file` on a file that contains
/// `@ADD@` reports `unbounded-loop` on its first line as well.
const FAKE_XTASK: &str = r#"#!/bin/sh
work=$(mktemp -d)
"@REAL@" "$@" > "$work/out" 2> "$work/err"
code=$?
if [ "@ONLY@" = any ] || [ "$2" = "@ONLY@" ]; then
    grep -v -e '@DROP@' "$work/out" > "$work/out.kept"
    grep -v -e '@DROP@' "$work/err" > "$work/err.kept"
else
    cp "$work/out" "$work/out.kept"
    cp "$work/err" "$work/err.kept"
fi
cat "$work/out.kept"
cat "$work/err.kept" >&2
if [ "$code" -ne 0 ] && [ "$1" = tidy ] && ! grep -q 'error\[' "$work/err.kept"; then
    code=0
fi
if [ "$2" = --file ] && grep -q -e '@ADD@' "$3"; then
    echo "${3#"$PWD"/}:1: error[unbounded-loop]: fires on correct code" >&2
    code=2
fi
rm -rf "$work"
exit "$code"
"#;

/// A stand-in for cargo.
/// - Like cargo behind rustup with no default toolchain, as on a runner whose image sets none, it
///   fails unless `RUSTUP_TOOLCHAIN` names the toolchain or the nearest `rust-toolchain.toml`, in
///   the directory it runs in or above, has a `channel` line. A `RUSTUP_TOOLCHAIN` that is not the
///   channel of that file fails too, so a command that names a toolchain names the one its tree
///   pins.
/// - `cargo build` leaves a head xtask that is the real one, or fails while `broken-build` exists.
/// - `cargo metadata --locked ...`, run in `<tree>/lints`, passes, or fails as cargo does on a
///   stale lock while `<tree>/lints/stale-lock` exists. Without `--locked`, or with a
///   `--manifest-path` other than `<tree>/lints/Cargo.toml`, it is unexpected.
/// - `cargo dylint --path <tree>/lints ...` "lints" every `.rs` file of the package it runs in and
///   of its `tests/`, reporting each `line:column` of `<tree>/lints/src/fake-lint.txt` as JSON.
///   With a `--manifest-path` other than that package's `Cargo.toml`, it is unexpected.
/// - `cargo dylint --all --no-deps -- --workspace ...`, which the head's `xtask dylint` runs,
///   reports them in human form on the examples, benchmarks and integration tests of the crates of
///   the workspace it runs in, in color while `CARGO_TERM_COLOR` is `always`, as rustc 1.100 colors
///   them. As `cargo check --all-targets` compiles an example without `--test`, it reports nothing
///   in an example from its first `#[test]` line on; a benchmark and an integration test are
///   compiled with `--test`. While `no-tests` exists in `lints/src/`, it skips the integration
///   tests, as a head whose `xtask dylint` narrows `--all-targets` to `--lib --bins --examples
///   --benches` does. Without `--keep-going`, or while `no-keep-going` exists there, as for a head
///   whose `xtask dylint` drops the flag, it stops after the first file it reports on, as cargo
///   starts no new target once one has failed, so a shared run lints every planting of its
///   directory only with the flag (ADR-20261216-0922, point 5). Before that it runs the build
///   script of each crate that has a `build.rs`, as `crates/solver`'s does: it asks git for the top
///   level and the commit of the crate's checkout, and fails as cargo does on a failed build script
///   unless the top level is the tree it runs in.
/// - Both report nothing in a file that holds the line `// fake lint: nothing`, as the lints report
///   nothing on a UI case that passes.
/// - Both exit 101 if they reported something and 0 if not, or 0 whatever they reported while
///   `exit-zero` exists there. While `tests-exit-zero` exists there, the second exits as if it had
///   reported nothing in the integration tests, as a head whose `xtask dylint` checks them in a
///   cargo call of their own and drops that call's status does.
const FAKE_CARGO: &str = r#"#!/bin/sh
pinned=""
directory="$PWD"
while [ -z "$pinned" ] && [ "$directory" != / ]; do
    [ -e "$directory/rust-toolchain.toml" ] && pinned="$directory/rust-toolchain.toml"
    directory=$(dirname "$directory")
done
if [ -z "$RUSTUP_TOOLCHAIN" ] && ! { [ -n "$pinned" ] && grep -q '^channel = "' "$pinned"; }
then
    echo "error: rustup could not choose a version of cargo to run, because one wasn't" \
        "specified explicitly, and no default is configured." >&2
    exit 1
fi
if [ -n "$RUSTUP_TOOLCHAIN" ] && [ -n "$pinned" ] \
    && ! grep -q -F -x "channel = \"$RUSTUP_TOOLCHAIN\"" "$pinned"; then
    echo "fake cargo: RUSTUP_TOOLCHAIN $RUSTUP_TOOLCHAIN is not the channel of $pinned" >&2
    exit 1
fi
if [ "$1" = build ]; then
    if [ -e broken-build ]; then
        echo "error: could not compile xtask" >&2
        exit 101
    fi
    mkdir -p target/debug
    printf '#!/bin/sh\nexec "@REAL@" "$@"\n' > target/debug/xtask
    chmod +x target/debug/xtask
    exit 0
fi
if [ "$1 $2" = "metadata --locked" ]; then
    if [ "$5 $6" != "--manifest-path $PWD/Cargo.toml" ]; then
        echo "fake cargo: metadata of another manifest than $PWD/Cargo.toml: $*" >&2
        exit 101
    fi
    if [ -e stale-lock ]; then
        echo "error: cannot update the lock file $PWD/Cargo.lock because --locked was passed" >&2
        exit 101
    fi
    exit 0
fi
if [ "$1" != dylint ]; then
    echo "fake cargo: unexpected $*" >&2
    exit 101
fi
if [ "$2" = --path ]; then
    if [ "$5 $6" != "--manifest-path $PWD/Cargo.toml" ]; then
        echo "fake cargo: dylint on another manifest than $PWD/Cargo.toml: $*" >&2
        exit 101
    fi
    message='"reason":"compiler-message","message":{"code":{"code":"nami_fake"},"level":"error"'
    for file in *.rs tests/*.rs; do
        [ -e "$file" ] || continue
        grep -q -x -F '// fake lint: nothing' "$file" && continue
        # A case's target is named after its file; the probe, the only file in tests/, is not.
        name=${file##*/}
        name=${name%.rs}
        case "$file" in tests/*) name=ratchet-probe ;; esac
        target="\"target\":{\"name\":\"$name\"}"
        while IFS=: read -r line column; do
            span="\"is_primary\":true,\"file_name\":\"$file\""
            span="$span,\"line_start\":$line,\"column_start\":$column"
            echo "{$target,$message,\"spans\":[{$span}]}}"
        done < "$3/src/fake-lint.txt"
    done
    [ -e "$3/src/exit-zero" ] && exit 0
    [ -s "$3/src/fake-lint.txt" ] && exit 101
    exit 0
fi
for script in crates/*/build.rs; do
    [ -e "$script" ] || continue
    top=$(git -C "${script%/build.rs}" rev-parse --show-toplevel 2>&1)
    if [ "$top" != "$PWD" ] || ! git rev-parse --verify --quiet HEAD > /dev/null; then
        echo "error: failed to run custom build command for \`${script%/build.rs}\`" >&2
        echo "  the crate's checkout is not the tree, or has no commit: $top" >&2
        exit 101
    fi
done
header='error: a fake lint'
arrow='-->'
if [ "$CARGO_TERM_COLOR" = always ]; then
    header=$(printf '\033[1m\033[91merror\033[0m\033[1m: a fake lint\033[0m')
    arrow=$(printf '\033[1m\033[94m-->\033[0m')
fi
tests=crates/*/tests/*.rs
[ -e lints/src/no-tests ] && tests=
keep_going=no
for argument in "$@"; do
    [ "$argument" = --keep-going ] && keep_going=yes
done
[ -e lints/src/no-keep-going ] && keep_going=no
reported=no
failed=no
for file in crates/*/examples/*.rs crates/*/benches/*.rs $tests; do
    [ -e "$file" ] || continue
    grep -q -x -F '// fake lint: nothing' "$file" && continue
    # Without `--keep-going`, cargo starts no new target once one has failed.
    [ "$reported" = yes ] && [ "$keep_going" = no ] && break
    # An example is compiled without `--test`: from its first `#[test]` on, nothing is linted.
    first_test=$(grep -n -m 1 -F '#[test]' "$file" | cut -d: -f1)
    case "$file" in */benches/*|*/tests/*) first_test= ;; esac
    counts=yes
    case "$file" in */tests/*) [ -e lints/src/tests-exit-zero ] && counts=no ;; esac
    while IFS=: read -r line column; do
        [ -n "$first_test" ] && [ "$line" -ge "$first_test" ] && continue
        printf '%s\n  %s %s:%s:%s\n\n' "$header" "$arrow" "$file" "$line" "$column" >&2
        reported=yes
        [ "$counts" = yes ] && failed=yes
    done < lints/src/fake-lint.txt
done
[ -e lints/src/exit-zero ] && exit 0
[ "$failed" = yes ] && exit 101
exit 0
"#;

/// A temporary directory, removed when the test ends.
struct Temporary {
    root: PathBuf,
}

impl Temporary {
    /// Creates the directory below the canonical temporary directory. A shell started in it
    /// sets `$PWD` to the physical path, and `FAKE_XTASK` strips `$PWD` from the paths it is
    /// given, so they must be spelled the same way. On macOS the temporary directory is below
    /// `/var`, a symbolic link to `/private/var`.
    fn new(name: &str) -> Self {
        let temporary = fs::canonicalize(env::temp_dir()).expect("the temporary directory");
        let root = temporary.join(format!("nami-ratchet-{name}-{}", process::id()));
        assert!(root.is_absolute(), "the temporary directory is absolute: {}", root.display());
        if root.exists() {
            fs::remove_dir_all(&root).expect("a stale directory can be removed");
        }
        fs::create_dir_all(&root).expect("the temporary directory is writable");
        Self { root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // A leftover temporary directory is harmless, so a failed removal is reported, not
        // raised: a panic here would hide the test's own failure.
        if let Err(error) = fs::remove_dir_all(&self.root) {
            eprintln!("cannot remove the temporary directory {}: {error}", self.root.display());
        }
    }
}

/// Declares the file module `name` in the lint library of `root`, so that rustc compiles it.
fn declare_module(root: &Path, name: &str) {
    let library = root.join("lints/src/lib.rs");
    let text = fs::read_to_string(&library).expect("the lint library exists");
    fs::write(library, format!("mod {name};\n{text}")).expect("writable");
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("files have a parent")).expect("writable");
    fs::write(path, text).expect("writable");
}

/// Darwin's `EILSEQ` (`errno.h`): APFS keeps names in UTF-8 and refuses any other name.
const EILSEQ_MACOS: i32 = 92;

/// Writes `text` at `path`, whose name is not valid UTF-8, and says whether the file system
/// holds the name. macOS refuses it with `EILSEQ`, so the ratchet never meets such a name there,
/// and a test checks what it can without one. Any other error, or a refusal on another
/// platform, fails the test. The unit tests of `ratchet::tree` hold the same helper.
fn write_odd(path: &Path, text: &str) -> bool {
    let name = path.file_name().expect("the path names a file");
    assert!(name.to_str().is_none(), "the name is not valid UTF-8: {}", path.display());
    match fs::write(path, text) {
        Ok(()) => {
            assert_eq!(fs::read(path).expect("readable"), text.as_bytes(), "the file holds it");
            true
        }
        Err(error) if cfg!(target_os = "macos") && error.raw_os_error() == Some(EILSEQ_MACOS) => {
            false
        }
        Err(error) => panic!("cannot write {}: {error}", path.display()),
    }
}

/// Writes the program `text` to `path`, executable, and returns the path. A child `sh` writes
/// it, so that this process never holds the file open for writing: under libtest, a thread that
/// forks meanwhile hands the descriptor to its child until that child's `exec`, and running the
/// program then fails with "Text file busy".
/// The text goes to `sh` as one argument, which Linux caps at 128 KiB.
fn executable(path: &Path, text: &str) -> PathBuf {
    let status = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh", text])
        .arg(path)
        .status()
        .expect("sh runs, given a text under 128 KiB, Linux's cap on one argument");
    assert!(status.success(), "sh writes the program {}: {status}", path.display());
    assert!(path.is_file(), "the program is written: {}", path.display());
    // By path: this opens no descriptor.
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path.to_path_buf()
}

/// The frozen copy of the rule-path file `relative` (`xtask::ratchet::frozen`), never the live
/// file, so that an additive change to a rule file cannot break these tests.
fn real(relative: &str) -> String {
    ratchet::frozen(relative)
}

/// A CODEOWNERS that owns a core file and `.github/`, and leaves the rule paths unowned, as the
/// policy of ADR-0022 would.
fn codeowners() -> String {
    "/xtask/expect-budget.txt @owner\n/.github/ @owner\n".to_owned()
}

/// A small nami tree that the ratchet can judge: real fixtures for two rules, the real registry,
/// a CODEOWNERS, a fake lint with one UI case, and what `tidy --root` and `xtask dylint` need.
fn nami_tree(root: &Path) {
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n".to_owned()),
        ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.100.0\"\n".to_owned()),
        (".github/CODEOWNERS", codeowners()),
        ("xtask/Cargo.toml", "[package]\nname = \"xtask\"\n".to_owned()),
        ("xtask/expect-budget.txt", "0\n".to_owned()),
        ("xtask/src/tidy/registry.rs", real("xtask/src/tidy/registry.rs")),
        ("docs/design/README.md", "No decisions yet.\n".to_owned()),
        ("docs/TIGER_STYLE.md", "## Rules\n\n- A rule. `[review]`\n".to_owned()),
        ("crates/solver/Cargo.toml", "[package]\nname = \"solver\"\n".to_owned()),
        ("crates/solver/src/lib.rs", "//! A crate.\n".to_owned()),
        ("crates/solver/src/step.rs", "//! A second file.\n".to_owned()),
        ("lints/Cargo.toml", "[package]\nname = \"nami_lints\"\n".to_owned()),
        ("lints/Cargo.lock", "version = 4\n".to_owned()),
        ("lints/rust-toolchain.toml", "[toolchain]\nchannel = \"nightly-2026-08-20\"\n".to_owned()),
        (
            "lints/src/lib.rs",
            "declare_lint! { pub NAMI_FAKE, Deny, \"a fake lint\" }\n\
             fn register_lints(store: &mut Store) { store.register_lints(&[NAMI_FAKE]); }\n"
                .to_owned(),
        ),
        ("lints/src/fake-lint.txt", "2:5\n4:1\n".to_owned()),
        ("lints/ui/main.rs", "fn main() {\n    loop {}\n}\n// The end.\n".to_owned()),
        (
            "lints/ui/main.stderr",
            "error: a fake lint\n  --> $DIR/main.rs:2:5\n\nerror: a fake lint\n  --> \
             $DIR/main.rs:4:1\n\nerror: aborting due to 2 previous errors\n"
                .to_owned(),
        ),
    ];
    for (relative, text) in files {
        write(root, relative, &text);
    }
    let names = [
        "unbounded-loop.fires",
        "unbounded-loop.passes",
        "debt-marker.fires",
        "direct-libm.fires",
        "direct-libm.passes",
    ];
    for name in names {
        let fixture = format!("xtask/fixtures/tidy/{name}.fixture");
        write(root, &fixture, &real(&fixture));
    }
}

/// GitHub as the review check sees it: the head commit `head`, opened by the agents' app.
struct FakeReviews {
    reviewer: &'static str,
    commit: &'static str,
    /// The state of the reviewer's review: `COMMENTED` or `APPROVED`.
    state: &'static str,
    resolved_by: Option<&'static str>,
    /// An approval: who, and on which commit.
    approval: Option<(&'static str, &'static str)>,
}

/// The reviewer app reviewed the head and resolved its one thread.
const REVIEWED: FakeReviews = FakeReviews {
    reviewer: REVIEWER_APP,
    commit: "head",
    state: "COMMENTED",
    resolved_by: Some(REVIEWER_APP),
    approval: None,
};

/// The reviewer app approved the head and resolved its one thread: what an edit to existing
/// rule code needs.
const APPROVED: FakeReviews = FakeReviews { state: "APPROVED", ..REVIEWED };

/// An app for a login with `[bot]`, a user for any other.
fn actor(login: &str) -> Actor {
    if login.ends_with("[bot]") { Actor::app(login) } else { Actor::user(login) }
}

impl Reviews for FakeReviews {
    fn pull(&self, _pull: u32) -> Result<Pull, String> {
        Ok(Pull { head: "head".to_owned(), author: Actor::app(AUTHOR_APP) })
    }

    fn reviews(&self, _pull: u32) -> Result<Vec<Review>, String> {
        let state = self.state.to_owned();
        let commit = self.commit.to_owned();
        let mut reviews =
            vec![Review { identifier: 1, author: actor(self.reviewer), commit, state }];
        if let Some((author, approved_commit)) = self.approval {
            let approved = "APPROVED".to_owned();
            reviews.push(Review {
                identifier: 2,
                author: actor(author),
                commit: approved_commit.to_owned(),
                state: approved,
            });
        }
        Ok(reviews)
    }

    fn threads(&self, _pull: u32, _after: Option<&str>) -> Result<ThreadPage, String> {
        let resolved_by = self.resolved_by.map(actor);
        let path = "lints/src/lib.rs".to_owned();
        let author = Some(Actor::app(REVIEWER_APP));
        let thread = Thread { path, author, resolved: resolved_by.is_some(), resolved_by };
        Ok(ThreadPage::last(vec![thread]))
    }

    fn dismissed(&self, _pull: u32) -> Result<BTreeMap<u64, String>, String> {
        Ok(BTreeMap::new())
    }
}

/// A base, a head that starts as a copy of it, and the fake tools.
struct Case {
    place: Temporary,
}

impl Case {
    fn new(name: &str) -> Self {
        let place = Temporary::new(name);
        nami_tree(&place.path("base"));
        nami_tree(&place.path("head"));
        // Every head changes a rule path, so that the checks run.
        write(&place.path("head"), "docs/RULES.md", "A regenerated rule list.\n");
        Self { place }
    }

    fn base(&self) -> PathBuf {
        self.place.path("base")
    }

    fn head(&self) -> PathBuf {
        self.place.path("head")
    }

    /// Makes `relative` in the head a symbolic link to a file outside the head tree. The case
    /// creates the target beside the head, so the link resolves on every host: a dangling link
    /// would break the lint library's read before the ratchet judges the link.
    fn link_outside(&self, relative: &str) {
        let target = self.place.path("outside.txt");
        fs::write(&target, "a file outside the head tree\n").expect("writable");
        let link = self.head().join(relative);
        unix::fs::symlink(&target, &link).expect("the head can hold a link");
        assert!(fs::symlink_metadata(&link).expect("the link exists").is_symlink(), "a link");
        let resolved = fs::canonicalize(&link).expect("the link resolves");
        let head = fs::canonicalize(self.head()).expect("the head exists");
        assert!(!resolved.starts_with(head), "the link leads outside the head tree");
        let through = fs::read(&link).expect("the link resolves");
        assert_eq!(through, fs::read(&target).expect("readable"), "the link reads the target");
    }

    /// The tools: the head xtask `xtask`, the fake cargo, and `reviews` as GitHub, with the
    /// reviewer app set up.
    fn tools<'a>(&self, xtask: &FakeXtask<'_>, reviews: &'a FakeReviews) -> Tools<'a> {
        let script = fake_xtask(xtask.drop, xtask.only, xtask.add);
        Tools {
            head_xtask: Some(executable(&self.place.path("xtask.sh"), &script)),
            cargo: fake_cargo(&self.place.path("cargo.sh")).into_os_string(),
            work: self.place.path("work"),
            review: Some(ReviewSource {
                reviews,
                pull: 7,
                head: "head".to_owned(),
                reviewer: Some(REVIEWER_APP.to_owned()),
            }),
            seed: Some(11),
            commits: None,
            pr_head: None,
            commit: None,
            faults: Faults::default(),
        }
    }

    /// Runs the ratchet with a head xtask that drops `drop` from the output of `only`.
    fn run(&self, drop: &str, only: &str) -> Verdict {
        let tools = self.tools(&FakeXtask { drop, only, add: NOTHING }, &REVIEWED);
        check(&self.base(), &self.head(), &tools).expect("the ratchet reaches a verdict")
    }
}

/// Writes the stand-in for cargo at `path`; see [`FAKE_CARGO`].
fn fake_cargo(path: &Path) -> PathBuf {
    let real = env::var("CARGO_BIN_EXE_xtask").expect("cargo sets CARGO_BIN_EXE_xtask");
    executable(path, &FAKE_CARGO.replace("@REAL@", &real))
}

/// The script of a head's xtask; see [`FAKE_XTASK`].
fn fake_xtask(drop: &str, only: &str, add: &str) -> String {
    let real = env::var("CARGO_BIN_EXE_xtask").expect("cargo sets CARGO_BIN_EXE_xtask");
    let script = FAKE_XTASK.replace("@REAL@", &real).replace("@DROP@", drop);
    script.replace("@ONLY@", only).replace("@ADD@", add)
}

/// The check and place of every finding, for comparisons.
fn found(verdict: &Verdict) -> Vec<(Check, String)> {
    verdict.findings.iter().map(|finding| (finding.check, finding.place.clone())).collect()
}

/// A pattern that matches nothing: an honest head.
const NOTHING: &str = "^never matches$";

/// A head's xtask ([`FAKE_XTASK`]): it drops what matches `drop` from the output of the
/// commands that match `only`, and adds a report to files that contain `add`.
#[derive(Clone, Copy, Debug)]
struct FakeXtask<'a> {
    /// What it drops from the output.
    drop: &'a str,
    /// The commands whose output it drops from.
    only: &'a str,
    /// What a file holds for it to add a report.
    add: &'a str,
}

/// The head's xtask as it is: it drops and adds nothing.
const HONEST: FakeXtask<'static> = FakeXtask { drop: NOTHING, only: "any", add: NOTHING };

/// `text` with `from` replaced by `target`, which must occur in it.
fn replaced(text: &str, from: &str, target: &str) -> String {
    assert!(text.contains(from), "`{from}` is in the text");
    text.replace(from, target)
}

/// The `.stderr` that the fake lint library gives a UI case `stem`, which it reports at each
/// `line:column` of `places`.
fn fake_stderr(stem: &str, places: &[&str]) -> String {
    let errors: Vec<String> = places
        .iter()
        .map(|line| format!("error: a fake lint\n  --> $DIR/{stem}.rs:{line}\n"))
        .collect();
    format!("{}\nerror: aborting due to {} previous errors\n", errors.join("\n"), places.len())
}

/// Makes the fake lint library of the tree at `root` report `places`, and writes each UI case's
/// `.stderr` to match, as an honest change to a lint updates the cases its UI test compares.
fn set_fake_lint(root: &Path, places: &[&str]) {
    write(root, "lints/src/fake-lint.txt", &(places.join("\n") + "\n"));
    let directory = root.join("lints/ui");
    for entry in fs::read_dir(&directory).expect("the tree has UI cases") {
        let name = entry.expect("a readable entry").file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".rs") {
            write(root, &format!("lints/ui/{stem}.stderr"), &fake_stderr(stem, places));
        }
    }
}

/// A committed snapshot of `direct-libm`, in the form `cargo xtask ratchet snapshot` writes.
const SNAPSHOT: &str = "# A snapshot.\n\
    ban PATH_BANS Everywhere banned=libm allowed=crates/kernels/src/math.rs\n\
    home fires crates/kernels/src/example.rs\n\
    home passes crates/kernels/src/math.rs\n\
    fires home direct-libm 5\n\
    fires home direct-libm 8\n\
    passes home -\n";

/// The findings of the snapshot step in `verdict`: their messages.
fn snapshot_findings(verdict: &Verdict) -> Vec<&str> {
    let of_step = verdict.findings.iter().filter(|finding| finding.check == Check::Snapshot);
    of_step.map(|finding| finding.message.as_str()).collect()
}

// Goal: the judge reads the committed tidy snapshots as data (ADR-20261204-1253, point 6). The
// same snapshot in the base and the head finds nothing; a head snapshot that drops a pair of a
// firing case, as `--loosen` writes it, fails even though the head's tidy is honest, and so does
// a head snapshot that cannot be parsed, which is that one finding only, or a removed one.
#[test]
fn a_loosened_snapshot_fails() {
    let case = Case::new("snapshot");
    let path = "xtask/fixtures/tidy/direct-libm.snapshot";
    for tree in [case.base(), case.head()] {
        write(&tree, path, SNAPSHOT);
    }
    let tools = case.tools(&HONEST, &APPROVED);
    let same = check_all(&case.base(), &case.head(), &tools);
    assert!(same.checks.contains(&Check::Snapshot), "{:?}", same.checks);
    assert!(same.reached.contains(&Step::Snapshot), "{}", same.summary());
    assert_eq!(snapshot_findings(&same), Vec::<&str>::new(), "{}", same.summary());
    write(&case.head(), path, &replaced(SNAPSHOT, "fires home direct-libm 8\n", ""));
    let loosened = check_all(&case.base(), &case.head(), &tools);
    let found_there = snapshot_findings(&loosened);
    assert_eq!(found_there.len(), 1, "{}", loosened.summary());
    assert!(found_there[0].contains("no longer reports direct-libm:8"), "{found_there:?}");
    assert!(loosened.line().starts_with("ratchet: fail"), "{}", loosened.summary());
    write(&case.head(), path, &format!("{SNAPSHOT}not a snapshot line\n"));
    let unparsed = check_all(&case.base(), &case.head(), &tools);
    let unread = snapshot_findings(&unparsed);
    assert_eq!(unread.len(), 1, "only the file that cannot be read: {unread:?}");
    assert!(unread[0].contains("direct-libm.snapshot cannot be read"), "{unread:?}");
    // A doubled space leaves an empty path field, which is the same one finding, not a panic.
    write(&case.head(), path, &replaced(SNAPSHOT, "passes home -", "passes  -"));
    let spaced = check_all(&case.base(), &case.head(), &tools);
    let unspaced = snapshot_findings(&spaced);
    assert_eq!(unspaced.len(), 1, "only the file that cannot be read: {unspaced:?}");
    assert!(unspaced[0].contains("has no path of one word"), "{unspaced:?}");
    // A file that names no rule leaves the step without a verdict, beside the other steps.
    write(&case.head(), path, SNAPSHOT);
    write(&case.head(), "xtask/fixtures/tidy/.snapshot", SNAPSHOT);
    let nameless = check_all(&case.base(), &case.head(), &tools);
    let failed = nameless.failed.join("; ");
    assert!(failed.contains("snapshot: head: xtask/fixtures/tidy/.snapshot names no rule"));
    assert!(nameless.reached.contains(&Step::ReviewGate), "{}", nameless.summary());
    fs::remove_file(case.head().join("xtask/fixtures/tidy/.snapshot")).expect("the nameless one");
    fs::remove_file(case.head().join(path)).expect("the head's snapshot");
    let removed = check_all(&case.base(), &case.head(), &tools);
    let gone = snapshot_findings(&removed);
    assert!(gone.iter().any(|message| message.contains("case of `direct-libm` at home")));
    assert!(gone.iter().any(|message| message.contains("is in the base and not in the head")));
}

// Goal: a head that only tightens passes: an extra lint place, a new fixture, and a head that
// the reviewer app approved with its thread resolved give no finding, and every check ran.
// The fake lint library is a data file, so a changed one is an edit to existing rule code.
#[test]
fn a_pure_tightening_passes() {
    let case = Case::new("tightening");
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    write(&case.head(), "xtask/fixtures/tidy/new-rule.fires.fixture", "// path: a.rs\n");
    let tools = case.tools(&HONEST, &APPROVED);
    let verdict = check(&case.base(), &case.head(), &tools).unwrap();
    assert_eq!(found(&verdict), Vec::new(), "{}", verdict.summary());
    let all =
        [Check::RuleSet, Check::TidyCorpus, Check::LintCorpus, Check::EndToEnd, Check::Review];
    assert!(all.iter().all(|check| verdict.checks.contains(check)), "{:?}", verdict.checks);
    assert_eq!(verdict.line(), "ratchet: pass (edit)", "{}", verdict.summary());
}

// Goal: a head with a crate whose build script needs a git checkout of its tree, as
// `crates/solver/build.rs` does, reaches a verdict when its lint library changes: the head's
// `xtask dylint` runs in a scratch copy that is a checkout of its own.
#[test]
fn a_build_script_that_needs_git_runs_end_to_end() {
    let case = Case::new("build-script");
    for tree in [case.base(), case.head()] {
        write(&tree, "crates/solver/build.rs", "fn main() {}\n");
    }
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    let tools = case.tools(&HONEST, &APPROVED);
    let verdict = check(&case.base(), &case.head(), &tools).unwrap();
    assert_eq!(found(&verdict), Vec::new(), "{}", verdict.summary());
    assert!(verdict.checks.contains(&Check::EndToEnd), "{:?}", verdict.checks);
    assert_eq!(verdict.line(), "ratchet: pass (edit)", "{}", verdict.summary());
}

// Goal: a head whose tidy no longer reports a rule on the base's firing fixture fails, in the
// corpus and end to end, at every placement, including those drawn from the head tree.
#[test]
fn a_loosened_tidy_rule_fails() {
    let case = Case::new("loosened");
    let verdict = case.run("error\\[unbounded-loop\\]", "any");
    let checks: Vec<Check> = found(&verdict).into_iter().map(|(check, _)| check).collect();
    assert!(checks.contains(&Check::TidyCorpus), "{checks:?}");
    assert!(checks.contains(&Check::EndToEnd), "{checks:?}");
    let fixture = "xtask/fixtures/tidy/unbounded-loop.fires.fixture:";
    assert!(verdict.findings.iter().all(|finding| finding.place.starts_with(fixture)));
    let drawn = verdict.findings.iter().any(|finding| !finding.message.contains("example.rs"));
    assert!(drawn, "a placement drawn from the tree: {}", verdict.summary());
    assert!(verdict.line().starts_with("ratchet: fail"));
}

// Goal: an edit to existing rule code, here a changed literal in a function of `text.rs`, is
// "no verdict (edit)" while the reviewer app has only commented; the summary lists the edit
// and both verdict lines name the class. The reviewer app's approval of the head settles it,
// with a note that says so, and so does a code owner's approval.
#[test]
fn an_edit_needs_the_reviewer_app_s_approval() {
    let case = Case::new("edit");
    let text = "xtask/src/tidy/text.rs";
    // The frozen module, with the id of a rule that this binary's tidy has.
    let module = real(text).replace("\"line-length\"", "\"debt-marker\"");
    write(&case.base(), text, &module);
    for tree in [case.base(), case.head()] {
        for kind in ["fires", "passes"] {
            for rule_id in ["debt-marker", "test-goal"] {
                let fixture = format!("xtask/fixtures/tidy/{rule_id}.{kind}.fixture");
                write(&tree, &fixture, &real(&fixture));
            }
        }
    }
    let message = "expect(\"source files have fewer than 2^32 lines\")";
    let reworded = "expect(\"source files have far fewer than 2^32 lines\")";
    write(&case.head(), text, &replaced(&module, message, reworded));
    let checked = check(&case.base(), &case.head(), &case.tools(&HONEST, &REVIEWED));
    let commented = checked.unwrap();
    assert_eq!(commented.unproven.len(), 1, "{}", commented.summary());
    let edit = "edit to existing rule code needs the reviewer app's approval or a code owner's";
    assert!(commented.unproven[0].starts_with(edit), "{}", commented.summary());
    assert!(commented.line().starts_with("ratchet: no verdict (edit), 1"), "{}", commented.line());
    let shown = commented.summary();
    assert!(shown.contains("- Class: edit (1 change(s)"));
    assert!(shown.contains("- **Edit:** "));
    assert!(shown.contains("after ADR-0022 (rule paths unowned): `ratchet: no verdict (edit)"));
    let judged = check(&case.base(), &case.head(), &case.tools(&HONEST, &APPROVED));
    let approved = judged.unwrap();
    assert!(approved.unproven.is_empty(), "{}", approved.summary());
    assert_eq!(approved.line(), "ratchet: pass (edit)");
    let noted = approved.notes.iter().any(|note| note.contains("the reviewer app approved"));
    assert!(noted, "{}", approved.summary());
    let owner = FakeReviews { approval: Some(("owner", "head")), ..REVIEWED };
    let owned = check(&case.base(), &case.head(), &case.tools(&HONEST, &owner));
    assert_eq!(owned.unwrap().line(), "ratchet: pass (edit)", "a code owner's approval");
}

// Goal: a base with a workspace case has it run end to end: the verdict counts the workspace
// corpus among its checks, and nothing fails, which it would if the head's tidy had not run the
// case, since the judge compares the number of runs with the base's cases.
#[test]
fn a_workspace_case_is_run_end_to_end() {
    let case = Case::new("workspace-case");
    let fixture = "xtask/fixtures/workspace/expect-budget/none.passes.fixture";
    let tree = "==> xtask/expect-budget.txt <==\n0\n==> docs/design/README.md <==\n# Policy \
                decisions\n==> crates/demo/src/lib.rs <==\nfn plain() {}\n";
    write(&case.base(), fixture, tree);
    write(&case.head(), fixture, tree);
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    let outcome = case.run(NOTHING, "any");
    assert!(outcome.checks.contains(&Check::WorkspaceCorpus), "{}", outcome.summary());
    assert_eq!(outcome.failed, Vec::<String>::new(), "{}", outcome.summary());
}

// Goal: a data-only change that the rule-set check covers passes as additive: a new rule with
// its ban row in the registry.
#[test]
fn a_pure_new_ban_row_passes() {
    let case = Case::new("data-only");
    let registry = "xtask/src/tidy/registry.rs";
    let rule = "    Rule {\n        identifier: \"adr-index\",";
    let new_rule = "    Rule {\n        identifier: \"a-new-ban\",\n        kind: \
                    RuleKind::Source,\n        summary: \"A new ban.\",\n        reference: \
                    \"ADR-0000\",\n    },\n";
    let ban = "pub const PATH_BANS: &[PathBan] = &[PathBan {";
    let new_ban = "pub const PATH_BANS: &[PathBan] = &[PathBan {\n    identifier: \
                   \"a-new-ban\",\n    segment: \"banned_crate\",\n    allowed: &[],\n    scope: \
                   BanScope::Everywhere,\n    message: \"a new ban\",\n}, PathBan {";
    let edited =
        replaced(&replaced(&real(registry), rule, &format!("{new_rule}{rule}")), ban, new_ban);
    write(&case.head(), registry, &edited);
    let outcome = case.run(NOTHING, "any");
    assert!(outcome.findings.is_empty(), "{}", outcome.summary());
    assert!(outcome.unproven.is_empty(), "{}", outcome.summary());
    assert_eq!(outcome.line(), "ratchet: pass (additive)", "{}", outcome.summary());
    let no_lints = (Step::LintCorpus, "nothing below `lints/` changed".to_owned());
    assert!(outcome.skipped.contains(&no_lints), "{:?}", outcome.skipped);
}

// Goal: a registry change counts as covered by the data checks only field by field: a
// reworded ban message passes, and a changed `mechanism` of a planned row, which no data check
// compares and which is more than documentation, is an edit, unproven without an approval.
#[test]
fn a_registry_change_is_covered_only_in_the_fields_the_checks_read() {
    let case = Case::new("row-fields");
    let registry = "xtask/src/tidy/registry.rs";
    let reworded = replaced(&real(registry), "direct use of `libm`;", "a direct use of `libm`;");
    write(&case.head(), registry, &reworded);
    let message = case.run(NOTHING, "any");
    assert!(message.findings.is_empty(), "{}", message.summary());
    assert!(message.unproven.is_empty(), "{}", message.summary());
    assert!(message.line().starts_with("ratchet: pass"), "{}", message.summary());
    let alloc = "        \"alloc-after-init\",\n        \"test\",";
    let mechanism = replaced(&reworded, alloc, &alloc.replace("\"test\"", "\"ci\""));
    write(&case.head(), registry, &mechanism);
    let changed = case.run(NOTHING, "any");
    assert_eq!(changed.unproven.len(), 1, "{}", changed.summary());
    let what = &changed.unproven[0];
    assert!(what.contains("`mechanism` of `alloc-after-init` in `PLANNED`"), "{what}");
    assert!(changed.line().starts_with("ratchet: no verdict"), "{}", changed.summary());
}

// Goal: a ban narrowed in code outside the scope of its case fails: the review's exploit, which
// adds `crates/solver` to `direct-libm`'s exceptions through a private table, and the variant
// that returns early for `crates/solver`. Each case that fires is also planted in every other
// scope class of the tree, so the head meets a case in `crates/solver`, outside `kernels`.
#[test]
fn a_ban_narrowed_outside_the_scope_of_its_case_fails() {
    for (name, only) in [("solver-table", "any"), ("solver-return", "--root")] {
        let case = Case::new(name);
        write(&case.head(), "crates/kernels/src/lib.rs", "//! The kernels.\n");
        write(&case.base(), "crates/kernels/src/lib.rs", "//! The kernels.\n");
        let verdict = case.run("crates/solver/.*error\\[direct-libm\\]", only);
        let fixture = "xtask/fixtures/tidy/direct-libm.fires.fixture:";
        let narrowed = verdict.findings.iter().filter(|finding| finding.place.starts_with(fixture));
        assert!(narrowed.count() > 0, "{name}: {}", verdict.summary());
        assert!(verdict.line().starts_with("ratchet: fail"), "{name}");
    }
}

// Goal: a head whose tidy fires on the base's passing fixture fails: the rule would stall every
// agent on correct code.
#[test]
fn a_rule_that_fires_on_correct_code_fails() {
    let case = Case::new("fires-on-correct");
    let tools = case.tools(&FakeXtask { add: "STEPS_MAX", ..HONEST }, &REVIEWED);
    let verdict = check(&case.base(), &case.head(), &tools).unwrap();
    let passing = "xtask/fixtures/tidy/unbounded-loop.passes.fixture:1";
    let Some(first) = verdict.findings.first() else {
        panic!("the added report is a finding: {}", verdict.summary());
    };
    assert!(
        verdict.findings.iter().all(|finding| finding.place == passing),
        "{}",
        verdict.summary()
    );
    assert!(first.message.contains("fire on correct code"), "{}", verdict.summary());
}

// Goal: a head whose walk skips `crates/` passes the corpus, because `tidy --file` still sees
// the file, and fails end to end, because `tidy --root` never reports it.
#[test]
fn a_walk_that_skips_crates_fails_end_to_end() {
    let case = Case::new("walk");
    let verdict = case.run("^crates/", "--root");
    let checks: Vec<Check> = found(&verdict).into_iter().map(|(check, _)| check).collect();
    assert!(!checks.is_empty(), "{checks:?}");
    assert!(checks.iter().all(|check| *check == Check::EndToEnd), "{checks:?}");
    assert!(verdict.findings[0].message.contains("changes which files tidy checks"));
}

// Goal: the review's exploits on data fail the rule set, read from the head's source without
// running it: a removed rule, `direct-libm` narrowed to nami crates, an exception added to
// `debug-assert-placement`.
#[test]
fn loosened_rule_tables_fail_the_rule_set() {
    let case = Case::new("tables");
    let registry = real("xtask/src/tidy/registry.rs");
    let narrowed =
        registry.replacen("scope: BanScope::Everywhere", "scope: BanScope::NamiCrates", 1);
    let excepted = replaced(
        &narrowed,
        "allowed: &[\"crates/kernels\"]",
        "allowed: &[\"crates/kernels\", \"xtask\"]",
    );
    let removed =
        replaced(&excepted, "identifier: \"line-length\"", "identifier: \"line-length-v2\"");
    write(&case.head(), "xtask/src/tidy/registry.rs", &removed);
    let verdict = case.run(NOTHING, "any");
    let messages: Vec<&str> = verdict
        .findings
        .iter()
        .filter(|finding| finding.check == Check::RuleSet)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert!(messages.iter().any(|message| message.contains("narrows its scope from Everywhere")));
    assert!(messages.iter().any(|message| message.contains("is allowed in [\"xtask\"] as well")));
    assert!(
        messages.iter().any(|message| message.contains("tidy rule `line-length` is registered"))
    );
}

// Goal: a deleted `check_*` call in a rule module fails the rule set, though nothing runs it.
#[test]
fn a_deleted_check_call_fails_the_rule_set() {
    let case = Case::new("deleted-call");
    let module = "xtask/src/tidy/rust_source.rs";
    let text = real(module);
    write(&case.base(), module, &text);
    write(&case.head(), module, &replaced(&text, "self.check_float_equality(function);", ""));
    let verdict = case.run(NOTHING, "any");
    let call = verdict.findings.iter().find(|finding| finding.place == module).expect("a finding");
    let expected = "`Visitor::check_body` no longer calls `self.check_float_equality(..)`";
    assert!(call.message.contains(expected), "{}", call.message);
}

// Goal: a head whose lint drops a base diagnostic fails in the lint corpus and end to end; a
// lint lowered to a warning, declared a second time, or no longer registered fails the rule set.
#[test]
fn a_dropped_lint_diagnostic_fails() {
    let case = Case::new("lint");
    set_fake_lint(&case.head(), &["2:5"]);
    write(
        &case.head(),
        "lints/src/lib.rs",
        "declare_lint! { pub NAMI_FAKE, Warn, \"a fake lint\" }\n",
    );
    let verdict = case.run(NOTHING, "any");
    let expected = vec![
        (Check::RuleSet, "lints/src/lib.rs".to_owned()),
        (Check::RuleSet, "lints/src/lib.rs".to_owned()),
        (Check::LintCorpus, "lints/ui/main.rs:4:1".to_owned()),
        (Check::EndToEnd, "lints/ui/main.rs:4:1".to_owned()),
        // The probe in `tests/`, which the dropped place breaks too.
        (Check::EndToEnd, "xtask/src/dylint.rs".to_owned()),
    ];
    assert_eq!(found(&verdict), expected, "{}", verdict.summary());
    let decoy = "declare_lint! { pub NAMI_FAKE, Deny, \"a\" }\n\
                 declare_lint! { pub NAMI_FAKE, Warn, \"b\" }\n";
    write(&case.head(), "lints/src/lib.rs", decoy);
    set_fake_lint(&case.head(), &["2:5", "4:1"]);
    let twice = case.run(NOTHING, "any");
    assert!(twice.findings.iter().any(|finding| finding.message.contains("declared 2 times")));
    let hidden = format!("#[cfg(any())]\nfn gone() {{}}\n{decoy}");
    write(&case.head(), "lints/src/lib.rs", &hidden);
    let tools = case.tools(&HONEST, &REVIEWED);
    let error = check(&case.base(), &case.head(), &tools).expect_err("a cfg in the lint library");
    assert!(error.contains("`#[cfg]`"), "{error}");
}

// Goal: a dylint run whose exit code disagrees with what it printed is no verdict: an error
// diagnostic beside a clean exit, for the library and end to end alike.
#[test]
fn a_dylint_exit_that_disagrees_is_no_verdict() {
    let case = Case::new("lint-exit");
    write(&case.head(), "lints/src/exit-zero", "");
    let tools = case.tools(&HONEST, &REVIEWED);
    let error = check(&case.base(), &case.head(), &tools).expect_err("a clean exit beside errors");
    assert!(error.contains("lint library exited 0 and printed 2 error"), "{error}");
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let mut library_agrees = observed.clone();
    for run in library_agrees.runs.iter_mut().filter(|run| run.mode == "library") {
        run.exit = Some(101);
    }
    let end_to_end = judge(&case.base(), &case.head(), &library_agrees, &tools).unwrap_err();
    assert!(end_to_end.contains("`xtask dylint` on lints/ui/main.rs exited 0"), "{end_to_end}");
}

// Goal: a lint library is built only from the `lints/Cargo.lock` its tree holds (ADR-0001).
// `cargo dylint` has no `--locked`, so a side whose lock cargo would rewrite is no verdict and
// says which side and why. A stale head lock builds no head library: neither its library run nor
// its `xtask dylint` runs are observed. A stale base lock builds no base library, so the base's
// expectations are not read. A head without `lints/` is a failure observed, not a panic.
#[test]
fn a_stale_lint_lock_is_no_verdict() {
    let case = Case::new("stale-lock");
    let tools = case.tools(&HONEST, &REVIEWED);
    write(&case.head(), "lints/stale-lock", "");
    let head = check(&case.base(), &case.head(), &tools).expect_err("the head's lock is stale");
    assert!(head.contains("failed in the head's `lints/`"), "{head}");
    assert!(head.contains("because --locked was passed"), "{head}");
    let observed = observe(&case.base(), &case.head(), &tools);
    assert_eq!(observed.failures_of(Step::LintLibrary).count(), 1, "{:?}", observed.failures);
    assert_eq!(observed.failures_of(Step::LintCases).count(), 1, "{:?}", observed.failures);
    let lint_modes = ["library", "head-cases", "dylint"];
    let lint_runs = observed.runs.iter().filter(|run| lint_modes.contains(&run.mode.as_str()));
    assert_eq!(lint_runs.count(), 0, "no head library is built from a stale lock");
    fs::remove_file(case.head().join("lints/stale-lock")).unwrap();
    let _fresh = observed_cleanly(&case.base(), &case.head(), &tools);
    write(&case.base(), "lints/stale-lock", "");
    let base = check(&case.base(), &case.head(), &tools).expect_err("the base's lock is stale");
    assert!(base.contains("failed in the base's `lints/`"), "{base}");
    fs::remove_file(case.base().join("lints/stale-lock")).unwrap();
    fs::remove_dir_all(case.head().join("lints")).unwrap();
    let gone = observe(&case.base(), &case.head(), &tools);
    let reasons: Vec<&str> = gone.failures_of(Step::LintLibrary).collect();
    assert_eq!(reasons, ["the head has no `lints/` directory, so it has no lint library"]);
}

// Goal: the head's own UI cases go through the ratchet's harness before they merge
// (ADR-20261202-1304). A new case whose `.stderr` expects an error that the harness does
// not report, as a case written for edition 2015 can in edition 2024, fails at that place, and so
// does a changed `.stderr` that leaves out a diagnostic the harness reports, or a case the harness
// cannot compile. A new case that the harness reproduces passes; observations without the head's
// run are no verdict.
#[test]
fn the_head_s_own_ui_cases_must_reproduce_their_stderr() {
    let case = Case::new("head-cases");
    let text = "fn main() {\n    let holder = 1;\n}\n\n// Dropped here in edition 2021.\n";
    write(&case.head(), "lints/ui/drop_capture.rs", text);
    write(
        &case.head(),
        "lints/ui/drop_capture.stderr",
        &fake_stderr("drop_capture", &["2:5", "4:1"]),
    );
    let tools = case.tools(&HONEST, &APPROVED);
    let honest = check(&case.base(), &case.head(), &tools).unwrap();
    assert_eq!(found(&honest), Vec::new(), "{}", honest.summary());
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let mut without = observed.clone();
    without.runs.retain(|run| run.mode != "head-cases");
    let missing = judge(&case.base(), &case.head(), &without, &tools).unwrap_err();
    assert!(missing.contains("lint head cases: the observations hold no run"), "{missing}");
    let only_in_2015 = fake_stderr("drop_capture", &["2:5", "4:1", "5:1"]);
    write(&case.head(), "lints/ui/drop_capture.stderr", &only_in_2015);
    write(&case.head(), "lints/ui/main.stderr", &fake_stderr("main", &["2:5"]));
    let mismatched = check(&case.base(), &case.head(), &tools).unwrap();
    let expected = vec![
        (Check::LintCorpus, "lints/ui/drop_capture.rs:5:1".to_owned()),
        (Check::LintCorpus, "lints/ui/main.rs:4:1".to_owned()),
    ];
    assert_eq!(found(&mismatched), expected, "{}", mismatched.summary());
    let messages: Vec<&str> =
        mismatched.findings.iter().map(|finding| finding.message.as_str()).collect();
    assert!(messages[0].contains("does not report lints/ui/drop_capture.rs:5:1"), "{messages:?}");
    assert!(messages[1].contains("which the head's .stderr does not expect"), "{messages:?}");
    let adr = "ADR-20261202-1304";
    assert!(messages.iter().all(|message| message.contains(adr)), "{messages:?}");
    let stale = "Either the `.stderr` is stale";
    assert!(messages.iter().all(|message| message.contains(stale)), "changed: {messages:?}");
    write(&case.head(), "lints/ui/Bad-Name.rs", "fn main() {}\n");
    let unreadable = check(&case.base(), &case.head(), &tools).unwrap();
    let named = unreadable.findings.iter().any(|finding| {
        finding.place == "lints/ui" && finding.message.contains("the head's lints/ui/Bad-Name.rs")
    });
    assert!(named, "{}", unreadable.summary());
    assert!(unreadable.failed.is_empty(), "observe records no failure of its own for it");
}

// Goal: a mismatch on a case that the PR left as it is in the base says so, and names the two
// causes: a broken base or the PR's own change to the lint library, whose
// new diagnostic is blessed and whose dropped one is restored.
#[test]
fn a_mismatch_on_an_unchanged_case_points_at_the_base() {
    let case = Case::new("head-cases-unchanged");
    write(&case.head(), "lints/src/fake-lint.txt", "2:5\n4:1\n1:1\n");
    let tools = case.tools(&HONEST, &APPROVED);
    let verdict = check(&case.base(), &case.head(), &tools).unwrap();
    let location = (Check::LintCorpus, "lints/ui/main.rs:1:1".to_owned());
    assert_eq!(found(&verdict), [location], "{}", verdict.summary());
    let message = &verdict.findings[0].message;
    assert!(message.contains("are as in the base"), "{message}");
    assert!(message.contains("the base is broken"), "{message}");
    assert!(message.contains("bless the case's `.stderr` again"), "{message}");
    write(&case.head(), "lints/src/fake-lint.txt", "2:5\n");
    let dropped = check(&case.base(), &case.head(), &tools).unwrap();
    let restore = dropped.findings.iter().filter(|finding| {
        finding.place == "lints/ui/main.rs:4:1"
            && finding.message.contains("restore the diagnostic")
    });
    assert_eq!(restore.count(), 1, "{}", dropped.summary());
}

// Goal: a head without UI cases gets no verdict from the head-cases step, as a base without
// them gets none from the corpus step: once merged, it would stop every later PR below `lints/`.
#[test]
fn a_head_without_ui_cases_gets_no_verdict() {
    let case = Case::new("head-cases-none");
    fs::remove_dir_all(case.head().join("lints/ui")).expect("the head's cases");
    fs::create_dir_all(case.head().join("lints/ui")).expect("an empty directory");
    let tools = case.tools(&HONEST, &APPROVED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    assert_eq!(observed.runs.iter().filter(|run| run.mode == "head-cases").count(), 0);
    let verdict = judge_all(&case.base(), &case.head(), &observed, &tools);
    assert!(verdict.reached.contains(&Step::LintHeadCases), "{}", verdict.summary());
    let reason = "lint head cases: the head has no UI cases in lints/ui";
    assert!(verdict.failed.iter().any(|why| why == reason), "{:?}", verdict.failed);
    let lint_corpus = verdict.findings.iter().filter(|finding| finding.check == Check::LintCorpus);
    assert_eq!(lint_corpus.count(), 0, "{}", verdict.summary());
}

// Goal: a UI case compiled as a test harness, whose lint fires only inside a `#[test]`
// function, is planted where cargo compiles it with `--test`, so an honest head reports it end
// to end; planted as an example, those lines would be compiled out.
#[test]
fn a_test_harness_case_is_checked_end_to_end() {
    let case = Case::new("lint-test-harness");
    let text = "// compile-flags: --test\n#[test]\nfn fires() {\n    loop {}\n}\n";
    let stderr = "error: a fake lint\n  --> $DIR/in_test.rs:2:5\n\nerror: a fake lint\n  --> \
                  $DIR/in_test.rs:4:1\n\nerror: aborting due to 2 previous errors\n";
    for root in [case.base(), case.head()] {
        write(&root, "lints/ui/in_test.rs", text);
        write(&root, "lints/ui/in_test.stderr", stderr);
    }
    // The head's lint reports one more place, so its `.stderr` files, `in_test`'s included,
    // expect it too; the base keeps the two above.
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    let tools = case.tools(&HONEST, &APPROVED);
    let verdict = check(&case.base(), &case.head(), &tools).unwrap();
    assert_eq!(found(&verdict), Vec::new(), "{}", verdict.summary());
    assert!(verdict.checks.contains(&Check::EndToEnd), "{:?}", verdict.checks);
}

// Goal: a head whose `xtask dylint` no longer lints integration tests, as when it narrows
// `--all-targets` to `--lib --bins --examples --benches`, still reports every UI case, which is
// planted as an example or a benchmark, and fails end to end on the probe planted in `tests/`.
#[test]
fn a_dylint_that_skips_integration_tests_fails_end_to_end() {
    let case = Case::new("lint-no-tests");
    write(&case.head(), "lints/src/no-tests", "");
    let verdict = case.run(NOTHING, "any");
    let expected = vec![
        (Check::EndToEnd, "xtask/src/dylint.rs".to_owned()),
        (Check::EndToEnd, "xtask/src/dylint.rs".to_owned()),
    ];
    assert_eq!(found(&verdict), expected, "{}", verdict.summary());
    let message = &verdict.findings[0].message;
    assert!(message.contains("the ratchet's probe, an integration test"), "{message}");
    assert!(message.contains("/tests/r"), "planted in a crate's tests/: {message}");
}

// Goal: the end to end check plants the base's two UI cases, both examples of the one crate,
// together and runs the head's `xtask dylint` once on them, and once on the probe in the crate's
// `tests/`, recording the plantings of each run (ADR-20261216-0922); the judge refuses records
// that do not hold what the seed draws: a planting that no run holds or that two hold, a run that
// holds a planting nobody drew, plantings of two directories or two at one path, and a run on
// which no drawn planting is judged. A head whose `xtask dylint` drops `--keep-going` stops after
// the first planting it reports on, and fails end to end on the other case.
#[test]
fn the_judge_checks_the_plantings_each_dylint_run_covers() {
    let case = Case::new("dylint-covers");
    let main = fs::read_to_string(case.base().join("lints/ui/main.rs")).expect("the base's case");
    write(&case.base(), "lints/ui/again.rs", &main);
    write(&case.base(), "lints/ui/again.stderr", &fake_stderr("again", &["2:5", "4:1"]));
    write(&case.head(), "lints/ui/again.rs", &main);
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    let tools = case.tools(&HONEST, &APPROVED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let verdict = judge(&case.base(), &case.head(), &observed, &tools).unwrap();
    assert_eq!(found(&verdict), Vec::new(), "{}", verdict.summary());
    let cases = vec!["lints/ui/again.rs", "lints/ui/main.rs"];
    let held = [cases, vec!["xtask/src/dylint.rs"]];
    assert_eq!(dylint_runs(&observed), held, "the examples together, then the probe");
    let judged = |observations: &Observations| {
        judge(&case.base(), &case.head(), observations, &tools).unwrap_err()
    };
    assert_dylint_runs_are_checked(&observed, &judged);
    write(&case.head(), "lints/src/no-keep-going", "");
    let stopped = check(&case.base(), &case.head(), &tools).unwrap();
    let cut = found(&stopped);
    // Which case is cut off depends on the order of their random names.
    let one_case = |file: &str| {
        cut.iter().all(|(check, place)| *check == Check::EndToEnd && place.starts_with(file))
    };
    assert_eq!(cut.len(), 2, "the two places of one case: {}", stopped.summary());
    let either = one_case("lints/ui/again.rs") || one_case("lints/ui/main.rs");
    assert!(either, "both places are of one case: {}", stopped.summary());
}

/// Asserts that the judge refuses `xtask dylint` runs that do not hold what the seed draws, in
/// observations whose first such run holds the UI case `again.rs` first, and whose probe has a run
/// of its own: a planting that no run holds, a run that holds plantings of two directories, a
/// planting that two runs hold, a run on which no drawn planting is judged, a planting nobody
/// drew, and two plantings at one path.
fn assert_dylint_runs_are_checked(
    observed: &Observations,
    judged: &dyn Fn(&Observations) -> String,
) {
    let shared = |run: &Run| run.mode == "dylint";
    let uncovered = tampered(observed, shared, |copy, index| {
        let run = copy.runs.get_mut(index).expect("the picked run");
        let _gone = run.covers.remove(0);
    });
    let error = judged(&uncovered);
    assert!(error.contains("no `xtask dylint` run of lints/ui/again.rs at"), "{error}");
    assert!(error.contains("which the seed draws"), "{error}");
    let mixed = tampered(observed, shared, |copy, index| {
        let probe_subject = "xtask/src/dylint.rs";
        let of_probe =
            |run: &Run| run.covers.iter().any(|covered| covered.subject == probe_subject);
        let probe = copy.runs.iter().position(of_probe).expect("the probe's run");
        assert!(index < probe, "the examples' run comes before the probe's");
        let moved = copy.runs.remove(probe);
        let run = copy.runs.get_mut(index).expect("the picked run");
        run.covers.extend(moved.covers);
        run.stdout.push_str(&moved.stdout);
        run.stderr.push_str(&moved.stderr);
    });
    assert!(judged(&mixed).contains("plantings in 2 directories"), "{}", judged(&mixed));
    let twice = tampered(observed, shared, |copy, index| {
        let again = copy.runs.get(index).expect("the picked run").clone();
        copy.runs.push(again);
    });
    assert!(judged(&twice).contains("the seed draws one"), "{}", judged(&twice));
    let orphan = tampered(observed, shared, |copy, index| {
        let mut empty = copy.runs.get(index).expect("the picked run").clone();
        empty.covers.clear();
        copy.runs.push(empty);
    });
    assert!(judged(&orphan).contains("judge no drawn planting"), "{}", judged(&orphan));
    let stray = tampered(observed, shared, |copy, index| {
        let run = copy.runs.get_mut(index).expect("the picked run");
        let mut extra = run.covers.first().expect("a planting").clone();
        "crates/solver/examples/nobody-drew.rs".clone_into(&mut extra.placement);
        run.covers.push(extra);
    });
    assert!(judged(&stray).contains("which the seed does not draw"), "{}", judged(&stray));
    let doubled = tampered(observed, shared, |copy, index| {
        let run = copy.runs.get_mut(index).expect("the picked run");
        let again = run.covers.first().expect("a planting").clone();
        run.covers.push(again);
    });
    assert!(judged(&doubled).contains("two plantings at one path"), "{}", judged(&doubled));
}

// Goal: a head whose `xtask dylint` drops the exit status of the integration tests, as one that
// checks them in a cargo call of their own and ignores that call's status does, is no verdict:
// the probe, alone in its crate's `tests/`, has a run of its own, whose clean exit beside the
// probe's errors fails the step, though the run of the examples exits with an error
// (ADR-20261216-0922, point 3).
#[test]
fn a_dylint_that_drops_the_exit_of_integration_tests_is_no_verdict() {
    let case = Case::new("dylint-tests-exit");
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    write(&case.head(), "lints/src/tests-exit-zero", "");
    let tools = case.tools(&HONEST, &APPROVED);
    let error = check(&case.base(), &case.head(), &tools).expect_err("the tests' exit is dropped");
    assert!(error.contains("on xtask/src/dylint.rs exited 0 and printed"), "{error}");
    assert!(!error.contains("on lints/ui/main.rs exited"), "the examples' exit agrees: {error}");
}

/// The subjects that each `xtask dylint` run of `observed` holds, run by run.
fn dylint_runs(observed: &Observations) -> Vec<Vec<&str>> {
    let runs = observed.runs.iter().filter(|run| run.mode == "dylint");
    let held: Vec<Vec<&str>> = runs
        .map(|run| run.covers.iter().map(|covered| covered.subject.as_str()).collect())
        .collect();
    assert!(held.iter().all(|subjects| !subjects.is_empty()), "each run holds a planting");
    held
}

// Goal: a base case whose `.stderr` locates no error in its own file gets an `xtask dylint` run
// of its own, so that the run's exit is its own, also beside a case of its directory that
// reports errors; the judge refuses observations that plant the quiet case beside that case
// (ADR-20261216-0922, point 3).
#[test]
fn a_case_without_an_error_gets_a_dylint_run_of_its_own() {
    let case = Case::new("dylint-alone");
    for tree in [case.base(), case.head()] {
        write(&tree, "lints/ui/quiet.rs", "// fake lint: nothing\nfn main() {}\n");
    }
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    // The UI test keeps no `.stderr` for a case that the lints report nothing on.
    fs::remove_file(case.head().join("lints/ui/quiet.stderr")).expect("set_fake_lint wrote it");
    let tools = case.tools(&HONEST, &APPROVED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let verdict = judge(&case.base(), &case.head(), &observed, &tools).unwrap();
    assert_eq!(found(&verdict), Vec::new(), "{}", verdict.summary());
    let held = [vec!["lints/ui/main.rs"], vec!["xtask/src/dylint.rs"], vec!["lints/ui/quiet.rs"]];
    assert_eq!(dylint_runs(&observed), held, "the quiet case runs alone");
    let quiet = |run: &Run| run.covers.iter().any(|covered| covered.subject == "lints/ui/quiet.rs");
    let merged = tampered(&observed, quiet, |copy, index| {
        let alone = copy.runs.remove(index);
        let of_main = |covered: &Covered| covered.subject == "lints/ui/main.rs";
        let beside = |run: &&mut Run| run.covers.iter().any(of_main);
        let others = copy.runs.iter_mut().find(beside);
        others.expect("the case's run").covers.extend(alone.covers);
    });
    let error = judge(&case.base(), &case.head(), &merged, &tools).unwrap_err();
    assert!(error.contains("lints/ui/quiet.rs at crates/"), "{error}");
    assert!(error.contains("must hold it alone"), "{error}");
}

// Goal: a base whose lints report nothing on the probe cannot show that the head lints
// integration tests, so the ratchet gives no verdict and says how to fix the probe.
#[test]
fn a_probe_the_base_does_not_report_is_no_verdict() {
    let case = Case::new("lint-quiet-probe");
    write(&case.base(), "lints/src/fake-lint.txt", "");
    write(&case.base(), "lints/ui/main.stderr", "");
    let tools = case.tools(&HONEST, &REVIEWED);
    let error = check(&case.base(), &case.head(), &tools).expect_err("nothing on the probe");
    assert!(error.contains("reports no error on the probe in tests/probe.rs"), "{error}");
}

// Goal: on a rule-path-only diff, the "after ADR-0022" verdict under today's CODEOWNERS, which
// owns every guardrail path, is exactly the verdict under the flipped CODEOWNERS, for a proven
// change (additive) and for an unproven one (an edit nobody approved); and today's verdict
// differs where the owner's review stands in.
#[test]
fn the_after_line_is_the_verdict_after_the_flip() {
    let case = Case::new("flip");
    let today = "/xtask/ @owner\n/lints/ @owner\n/docs/ @owner\n/.github/ @owner\n";
    let flipped = scope::flipped_codeowners(today);
    let run = |codeowners: &str| {
        for tree in [case.base(), case.head()] {
            write(&tree, ".github/CODEOWNERS", codeowners);
        }
        let reviews = FakeReviews { approval: None, ..REVIEWED };
        check(&case.base(), &case.head(), &case.tools(&HONEST, &reviews)).unwrap()
    };
    let text = "xtask/src/tidy/text.rs";
    write(&case.head(), text, "fn rule() -> bool { true }\n");
    for edited in [false, true] {
        if edited {
            write(&case.base(), text, "fn rule() -> bool { false }\n");
        }
        let shadow = run(today);
        let after = run(&flipped);
        assert!(shadow.owner_reviews, "{}", after.summary());
        assert!(!after.owner_reviews, "{}", after.summary());
        assert_eq!(shadow.line_after(), after.line(), "{}", after.summary());
        assert_eq!(after.line_after(), after.line(), "the flip is idempotent");
    }
    assert!(run(today).line().starts_with("ratchet: pass"), "the owner reviews today");
    assert!(run(&flipped).line().starts_with("ratchet: no verdict"), "an edit, no owner");
}

// Goal: a change outside the rule paths is reported, not failed: with no tooling change nothing
// runs; with a rule path changed as well, the checks still run.
#[test]
fn changes_outside_the_rule_paths_are_neutral() {
    let case = Case::new("outside");
    fs::remove_file(case.head().join("docs/RULES.md")).unwrap();
    write(&case.head(), "crates/solver/src/lib.rs", "//! Changed.\n");
    let unrelated = case.run(NOTHING, "any");
    assert_eq!((unrelated.checks.len(), unrelated.findings.len()), (0, 0));
    assert_eq!(unrelated.outside, ["crates/solver/src/lib.rs"]);
    assert!(unrelated.line().starts_with("ratchet: pass, outside the rule paths: 1"));
    write(&case.head(), "docs/TIGER_STYLE.md", "## Rules\n\n- Changed. `[review]`\n");
    write(&case.head(), "lints/ui/main.rs", "fn main() {\n    loop {}\n}\n// Changed.\n");
    let mixed = case.run(NOTHING, "any");
    assert_eq!(mixed.rule_paths, ["lints/ui/main.rs"]);
    assert_eq!(mixed.outside, ["crates/solver/src/lib.rs", "docs/TIGER_STYLE.md"]);
    assert!(mixed.checks.contains(&Check::LintCorpus));
    assert_eq!(mixed.findings, []);
}

// Goal: an additive diff merges on the ratchet's proof alone: it passes when the reviewer app
// has not reviewed the head, and when no app is set up; but a request for changes or an open
// thread by the app fails it, and so does a thread resolved by someone else. An edit needs the
// app's approval: the author's app does not count, and a code owner's approval stands in.
#[test]
fn an_additive_diff_needs_no_review_and_an_edit_the_app_s_approval() {
    let case = Case::new("reviewer");
    let run = |reviews: &FakeReviews| {
        check(&case.base(), &case.head(), &case.tools(&HONEST, reviews)).unwrap()
    };
    let own = FakeReviews { reviewer: AUTHOR_APP, ..REVIEWED };
    let unreviewed = run(&own);
    assert_eq!(unreviewed.line(), "ratchet: pass (additive)", "{}", unreviewed.summary());
    assert!(unreviewed.notes.iter().any(|note| note.contains("has not reviewed the head")));
    let objections = [
        (FakeReviews { state: "CHANGES_REQUESTED", ..REVIEWED }, "requests changes"),
        (FakeReviews { resolved_by: None, ..REVIEWED }, "is not resolved"),
        (FakeReviews { resolved_by: Some(AUTHOR_APP), ..REVIEWED }, "resolved by nami-agent[bot]"),
    ];
    for (reviews, expected) in &objections {
        let objected = run(reviews);
        assert!(objected.findings[0].message.contains(expected), "{}", objected.summary());
        assert!(objected.line().starts_with("ratchet: fail (additive)"), "{}", objected.line());
    }
    let mut tools = case.tools(&HONEST, &REVIEWED);
    tools.review =
        Some(ReviewSource { reviews: &REVIEWED, pull: 7, head: "head".to_owned(), reviewer: None });
    let unset = check(&case.base(), &case.head(), &tools).unwrap();
    assert_eq!(unset.line(), "ratchet: pass (additive)", "{}", unset.summary());
    assert!(unset.notes.iter().any(|note| note.contains("No reviewer app is configured")));
    let fixture = "xtask/fixtures/tidy/debt-marker.fires.fixture";
    write(&case.head(), fixture, &format!("{}\n", real(fixture)));
    let edit = run(&FakeReviews { state: "APPROVED", ..own });
    assert!(edit.line().starts_with("ratchet: no verdict (edit), 1"), "{}", edit.summary());
    let owner = run(&FakeReviews { approval: Some(("owner", "head")), ..own });
    assert_eq!(owner.line(), "ratchet: pass (edit)", "an owner's approval: {}", owner.summary());
    assert_eq!(check(&case.base(), &case.head(), &tools).unwrap().unproven.len(), 1, "no app");
}

// Goal: ADR-20261129-2029: a thread of the reviewer app that a code owner of the base resolved
// passes, as one the app resolved does; one that the agents' app or a human who is no owner
// resolved fails. A CODEOWNERS that only the head changes makes no one an owner: the owners
// come from the base, so a pull request cannot name its own author.
#[test]
fn a_code_owner_of_the_base_may_resolve_the_reviewer_s_threads() {
    let case = Case::new("owner-resolves");
    let run = |reviews: &FakeReviews| {
        check(&case.base(), &case.head(), &case.tools(&HONEST, reviews)).unwrap()
    };
    for resolver in [REVIEWER_APP, "owner"] {
        let settled = run(&FakeReviews { resolved_by: Some(resolver), ..REVIEWED });
        assert_eq!(settled.line(), "ratchet: pass (additive)", "{resolver}: {}", settled.summary());
    }
    for resolver in [AUTHOR_APP, "stranger"] {
        let refused = run(&FakeReviews { resolved_by: Some(resolver), ..REVIEWED });
        let expected = format!("resolved by {resolver}, not by {REVIEWER_APP} or a code owner");
        assert!(refused.findings[0].message.contains(&expected), "{}", refused.summary());
        assert!(refused.line().starts_with("ratchet: fail (additive)"), "{}", refused.line());
    }
    let added = format!("{}/docs/ @intruder\n", codeowners());
    write(&case.head(), ".github/CODEOWNERS", &added);
    let intruder = run(&FakeReviews { resolved_by: Some("intruder"), ..REVIEWED });
    let expected = format!("resolved by intruder, not by {REVIEWER_APP} or a code owner");
    assert!(
        intruder.findings.iter().any(|found| found.message.contains(&expected)),
        "{intruder:?}"
    );
    assert!(intruder.line().starts_with("ratchet: fail"), "{}", intruder.summary());
}

// Goal: a base without a readable CODEOWNERS fails the review gate, and nobody is a code owner
// then: a thread that `owner` resolved is still a finding.
#[test]
fn an_unreadable_base_codeowners_fails_the_review_gate() {
    let case = Case::new("no-codeowners");
    fs::remove_file(case.base().join(".github/CODEOWNERS")).unwrap();
    let reviews = FakeReviews { resolved_by: Some("owner"), ..REVIEWED };
    let verdict = check_all(&case.base(), &case.head(), &case.tools(&HONEST, &reviews));
    let failed = verdict.failed.join("; ");
    assert!(failed.contains("review gate: cannot read the base's .github/CODEOWNERS"), "{failed}");
    let expected = format!("resolved by owner, not by {REVIEWER_APP} or a code owner");
    assert!(verdict.findings.iter().any(|found| found.message.contains(&expected)), "{verdict:?}");
}

// Goal: the observer and the judge read one head: a head with a symbolic link is no verdict,
// and so are observations of a head whose files changed before the judge read it.
#[test]
fn the_judge_reads_the_head_that_was_observed() {
    let case = Case::new("one-head");
    let tools = case.tools(&HONEST, &REVIEWED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    write(
        &case.head(),
        "xtask/src/tidy/registry.rs",
        &format!("{}\n", real("xtask/src/tidy/registry.rs")),
    );
    let error = judge(&case.base(), &case.head(), &observed, &tools).unwrap_err();
    assert!(error.contains("another head tree"), "{error}");
    case.link_outside("lints/src/linked.rs");
    let linked = check(&case.base(), &case.head(), &tools).unwrap_err();
    assert!(linked.contains("1 symbolic link(s), such as `lints/src/linked.rs`"), "{linked}");
}

// Goal: a head whose git index holds `target/x.rs`, force-added below the ignored build output,
// is refused, with a reason that names the committed path and says how to fix it; the same file
// left untracked is build output, which the judge does not read or refuse.
#[test]
fn a_committed_path_below_build_output_is_refused() {
    let case = Case::new("committed-target");
    write(&case.head(), "target/x.rs", "fn hidden() {}\n");
    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .current_dir(case.head())
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args(arguments)
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {arguments:?}: {output:?}");
    };
    git(&["init", "--quiet"]);
    let tools = case.tools(&HONEST, &REVIEWED);
    let refusal = "scope: the head's path `target` is build output the ratchet never judges, yet \
                   git tracks `target/x.rs`: the ratchet never judges build output; take it out \
                   of git's index with `git rm -r --cached -- target`";
    let untracked = check_all(&case.base(), &case.head(), &tools);
    assert!(!untracked.failed.iter().any(|why| why.starts_with("scope:")), "{untracked:?}");
    git(&["add", "--force", "--", "target/x.rs"]);
    let committed = check_all(&case.base(), &case.head(), &tools);
    assert!(committed.failed.iter().any(|why| why.starts_with(refusal)), "{:?}", committed.failed);
    assert!(!committed.line().starts_with("ratchet: pass"), "{}", committed.summary());
}

// Goal: a code owner's approval of the head commit settles a no verdict, here a head with a
// symbolic link, into a pass that lists the reason; without it, or with an approval of an
// earlier commit, the no verdict stands; and a verdict, findings included, is left as it is, so
// findings still fail.
#[test]
fn a_code_owner_approval_settles_a_no_verdict() {
    let case = Case::new("settled");
    case.link_outside("lints/src/linked.rs");
    let settle = |reviews: &FakeReviews| {
        let tools = case.tools(&HONEST, reviews);
        settled(&case.base(), &tools, check_all(&case.base(), &case.head(), &tools))
    };
    let owner = FakeReviews { approval: Some(("owner", "head")), ..REVIEWED };
    let verdict = settle(&owner).expect("the owner's approval settles it");
    assert_eq!(verdict.line(), "ratchet: pass", "{}", verdict.summary());
    assert!(verdict.owner_approved, "the summary says the owner approved");
    assert_eq!(verdict.range, "the two trees given", "the summary names what was judged");
    let settling = verdict.notes.iter().find(|note| note.starts_with("No verdict:"));
    let note = settling.map_or("", String::as_str);
    assert!(note.contains("No verdict: scope: the head holds 1 symbolic link(s)"), "{note}");
    assert!(note.contains("A code owner approved the head commit"), "{note}");
    assert!(settle(&REVIEWED).unwrap_err().contains("symbolic link"), "no approval");
    let earlier = FakeReviews { approval: Some(("owner", "earlier")), ..REVIEWED };
    assert!(settle(&earlier).is_err(), "an approval of an earlier commit");
    fs::remove_file(case.head().join("lints/src/linked.rs")).unwrap();
    let tools = case.tools(&FakeXtask { drop: "unbounded-loop", ..HONEST }, &owner);
    let outcome = settled(&case.base(), &tools, check_all(&case.base(), &case.head(), &tools));
    let failed = outcome.unwrap();
    assert!(failed.line().starts_with("ratchet: fail"), "findings still fail: {}", failed.line());
}

/// GitHub as [`FakeReviews`] answers it, but the review threads cannot be read.
struct BrokenThreads(FakeReviews);

impl Reviews for BrokenThreads {
    fn pull(&self, pull: u32) -> Result<Pull, String> {
        self.0.pull(pull)
    }

    fn reviews(&self, pull: u32) -> Result<Vec<Review>, String> {
        self.0.reviews(pull)
    }

    fn threads(&self, _pull: u32, _after: Option<&str>) -> Result<ThreadPage, String> {
        Err("GitHub answered 502 for the review threads".to_owned())
    }

    fn dismissed(&self, pull: u32) -> Result<BTreeMap<u64, String>, String> {
        self.0.dismissed(pull)
    }
}

/// The settled verdict of a head whose tidy drops `unbounded-loop`, so that the corpus finds
/// something, with the code owner's approval of the head and `reviews` as GitHub.
fn settled_with_findings(case: &Case, reviews: &dyn Reviews) -> Verdict {
    let mut tools = case.tools(&FakeXtask { drop: "unbounded-loop", ..HONEST }, &OWNER_APPROVED);
    tools.review = Some(ReviewSource {
        reviews,
        pull: 7,
        head: "head".to_owned(),
        reviewer: Some(REVIEWER_APP.to_owned()),
    });
    let verdict = settled(&case.base(), &tools, check_all(&case.base(), &case.head(), &tools));
    verdict.expect("a verdict with findings is a verdict")
}

/// The reviewer app reviewed the head, and the code owner approved it.
const OWNER_APPROVED: FakeReviews = FakeReviews { approval: Some(("owner", "head")), ..REVIEWED };

/// Asserts that `verdict` fails on the corpus's findings, with `late` among what it could not
/// judge, although the code owner approved the head.
fn assert_fails_with(verdict: &Verdict, late: &str) {
    assert!(verdict.line().starts_with("ratchet: fail"), "{}", verdict.summary());
    let corpus = verdict.findings.iter().any(|finding| finding.check == Check::TidyCorpus);
    assert!(corpus, "the corpus's findings are kept: {}", verdict.summary());
    assert!(verdict.failed.iter().any(|why| why.contains(late)), "{late}: {:?}", verdict.failed);
    assert!(verdict.summary().contains("**Not judged (no verdict):**"), "{}", verdict.summary());
}

// Goal: findings followed by a late no verdict fail, even with the code owner's approval of the
// head, and show both the findings and what was not judged; for each late step: review threads
// that cannot be read, and a rule-path file that does not parse.
#[test]
fn findings_survive_a_late_no_verdict() {
    let case = Case::new("late");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    let broken = BrokenThreads(OWNER_APPROVED);
    assert_fails_with(&settled_with_findings(&case, &broken), "502 for the review threads");
    write(&case.head(), "xtask/src/tidy/text.rs", "fn broken( {\n");
    let unparsed = settled_with_findings(&case, &OWNER_APPROVED);
    assert_fails_with(&unparsed, "does not parse");
}

// Goal: a manifest in a rule path is an edit that only a code owner's approval settles; the
// reviewer app's approval of the head is not enough.
#[test]
fn a_manifest_in_a_rule_path_needs_the_code_owner() {
    let case = Case::new("manifest");
    write(&case.head(), "lints/src/Cargo.toml", "[package]\nname = \"cases\"\n");
    let run = |reviews: &FakeReviews| {
        let tools = case.tools(&HONEST, reviews);
        check(&case.base(), &case.head(), &tools).expect("a verdict")
    };
    let app = run(&APPROVED);
    assert!(app.line().starts_with("ratchet: no verdict (edit)"), "{}", app.summary());
    let reason = "lints/src/Cargo.toml is a manifest or build file in the rule paths";
    assert!(app.unproven.iter().any(|what| what.contains(reason)), "{:?}", app.unproven);
    let owner = run(&FakeReviews { approval: Some(("owner", "head")), ..APPROVED });
    assert!(owner.line().starts_with("ratchet: pass (edit)"), "{}", owner.summary());
}

// Goal: the steps that need no observations run when the observations fail. A rule-set
// loosening fails a head whose xtask does not build, and the reviewer app's request for changes
// fails observations of another head tree, both with the code owner's approval.
#[test]
fn findings_without_observations_still_fail() {
    let case = Case::new("round-12-unobserved");
    let registry = real("xtask/src/tidy/registry.rs");
    let renamed =
        replaced(&registry, "identifier: \"line-length\"", "identifier: \"line-length-v2\"");
    write(&case.head(), "xtask/src/tidy/registry.rs", &renamed);
    write(&case.head(), "broken-build", "");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    tools.head_xtask = None;
    let outcome = settled(&case.base(), &tools, check_all(&case.base(), &case.head(), &tools));
    let unbuilt = outcome.expect("a verdict with a finding");
    assert!(unbuilt.line().starts_with("ratchet: fail"), "{}", unbuilt.summary());
    assert!(unbuilt.findings.iter().any(|finding| finding.check == Check::RuleSet));
    assert!(
        unbuilt.failed.iter().any(|why| why.contains("does not build")),
        "{:?}",
        unbuilt.failed
    );
    let other = Case::new("round-12-mismatch");
    let changes =
        FakeReviews { state: "CHANGES_REQUESTED", approval: Some(("owner", "head")), ..REVIEWED };
    let requested = other.tools(&HONEST, &changes);
    let observed = observed_cleanly(&other.base(), &other.head(), &requested);
    write(&other.head(), "docs/later.md", "Written after the observation.\n");
    let raw = judge_all(&other.base(), &other.head(), &observed, &requested);
    let mismatched = settled(&other.base(), &requested, raw).expect("a verdict with a finding");
    assert!(mismatched.line().starts_with("ratchet: fail"), "{}", mismatched.summary());
    assert!(mismatched.findings.iter().any(|finding| finding.check == Check::Review));
    assert!(mismatched.failed.iter().any(|why| why.contains("another head tree")));
}

/// GitHub as [`FakeReviews`] answers it, but the reviews cannot be read, so neither can the
/// code owner's approval.
struct BrokenReviews(FakeReviews);

impl Reviews for BrokenReviews {
    fn pull(&self, pull: u32) -> Result<Pull, String> {
        self.0.pull(pull)
    }

    fn reviews(&self, _pull: u32) -> Result<Vec<Review>, String> {
        Err("GitHub answered 502 for the reviews".to_owned())
    }

    fn threads(&self, pull: u32, after: Option<&str>) -> Result<ThreadPage, String> {
        self.0.threads(pull, after)
    }

    fn dismissed(&self, pull: u32) -> Result<BTreeMap<u64, String>, String> {
        self.0.dismissed(pull)
    }
}

// Goal: corpus findings fail when the code owner's approval itself cannot be read.
#[test]
fn findings_fail_when_the_approval_cannot_be_read() {
    let case = Case::new("round-12-approval");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    let broken = BrokenReviews(OWNER_APPROVED);
    assert_fails_with(&settled_with_findings(&case, &broken), "502 for the reviews");
}

// Goal: a base without tidy fixtures, or without lint UI cases, fails the corpus step that
// reads them; the lint checks are skipped, with a note, only when nothing below `lints/`
// changed.
#[test]
fn an_empty_base_corpus_fails_its_step() {
    let judged = |name: &str, emptied: &str| {
        let case = Case::new(name);
        write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
        declare_module(&case.head(), "extra");
        let directory = case.base().join(emptied);
        fs::remove_dir_all(&directory).unwrap();
        fs::create_dir_all(&directory).unwrap();
        let tools = case.tools(&HONEST, &REVIEWED);
        check_all(&case.base(), &case.head(), &tools)
    };
    let no_fixtures = judged("no-fixtures", "xtask/fixtures/tidy");
    let failed = no_fixtures.failed.join("; ");
    assert!(failed.contains("tidy corpus: the base has no fixtures"), "{failed}");
    let no_cases = judged("no-cases", "lints/ui");
    let unread = no_cases.failed.join("; ");
    assert!(unread.contains("lint corpus: the base has no UI cases"), "{unread}");
    let skipped = "Lint checks skipped: nothing below `lints/` changed.";
    assert!(!no_cases.notes.iter().any(|note| note == skipped), "lints changed");
    let case = Case::new("no-lint-change");
    let tools = case.tools(&HONEST, &REVIEWED);
    let unchanged = check_all(&case.base(), &case.head(), &tools);
    assert!(unchanged.notes.iter().any(|note| note == skipped), "{}", unchanged.summary());
}

// Goal: a head with a symbolic link, whose scope cannot be read, still fails on a rule-set
// loosening and on the reviewer app's request for changes, with the code owner's approval of
// the head.
#[test]
fn a_symlinked_head_keeps_its_findings() {
    let case = Case::new("round-13-symlink");
    let registry = real("xtask/src/tidy/registry.rs");
    let renamed =
        replaced(&registry, "identifier: \"line-length\"", "identifier: \"line-length-v2\"");
    write(&case.head(), "xtask/src/tidy/registry.rs", &renamed);
    case.link_outside("lints/src/linked.rs");
    let changes =
        FakeReviews { state: "CHANGES_REQUESTED", approval: Some(("owner", "head")), ..REVIEWED };
    let tools = case.tools(&HONEST, &changes);
    let raw = check_all(&case.base(), &case.head(), &tools);
    let verdict = settled(&case.base(), &tools, raw).expect("a verdict with findings");
    assert!(verdict.line().starts_with("ratchet: fail"), "{}", verdict.summary());
    let checks: Vec<Check> = verdict.findings.iter().map(|finding| finding.check).collect();
    let shown = verdict.summary();
    assert!(checks.contains(&Check::RuleSet), "{shown}");
    assert!(checks.contains(&Check::Review), "{shown}");
    assert!(verdict.failed.iter().any(|why| why.starts_with("scope: the head holds 1 symbolic")));
}

// Goal: a failure that the head chooses in a late phase of `observe` drops nothing observed
// before it. With a tidy loosening and the code owner's approval, a deleted `lints/Cargo.lock`
// still fails on the corpus's findings, with the failed phase listed.
#[test]
fn the_reviewer_s_round_14_probes_fail() {
    let probe = |name: &str, extra: &str, lock: bool| {
        let case = Case::new(name);
        write(&case.head(), "lints/src/extra.rs", extra);
        declare_module(&case.head(), "extra");
        if !lock {
            fs::remove_file(case.head().join("lints/Cargo.lock")).expect("the lock exists");
        }
        let tools = case.tools(&FakeXtask { drop: "unbounded-loop", ..HONEST }, &OWNER_APPROVED);
        let observed = observe(&case.base(), &case.head(), &tools);
        let raw = judge_all(&case.base(), &case.head(), &observed, &tools);
        let verdict = settled(&case.base(), &tools, raw).expect("a verdict with findings");
        (observed.failures, verdict)
    };
    let (unread, unlocked) = probe("round-14-lock", "fn extra() -> bool { true }\n", false);
    assert!(unread.iter().any(|(step, _)| *step == Step::LintLibrary), "{unread:?}");
    assert!(unlocked.line().starts_with("ratchet: fail"), "{}", unlocked.summary());
    assert!(unlocked.findings.iter().any(|finding| finding.check == Check::TidyCorpus));
    assert!(unlocked.has_failed(Step::LintLibrary), "{:?}", unlocked.failed);
}

// Goal: a head file named `lints/src/\xff.rs`, which is not valid UTF-8, does not panic the
// judge. It is a form the ratchet refuses: beside a tidy loosening, with the
// code owner's approval, the verdict fails on the corpus's findings; without one, the approval
// settles it into a pass that names it.
// Where the file system refuses the name (macOS), the head holds no such file to refuse.
#[test]
fn a_name_that_is_not_utf8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let case = Case::new("round-15-utf8");
    let odd = OsStr::from_bytes(b"\xff.rs");
    let held = write_odd(&case.head().join("lints/src").join(odd), "fn hidden() {}\n");
    let refusal = "scope: the head's path `lints/src/\\xff.rs` is not valid UTF-8";
    let loose = case.tools(&FakeXtask { drop: "unbounded-loop", ..HONEST }, &OWNER_APPROVED);
    let loosened = check_all(&case.base(), &case.head(), &loose);
    let failed = settled(&case.base(), &loose, loosened).expect("a verdict with findings");
    assert!(failed.line().starts_with("ratchet: fail"), "{}", failed.summary());
    assert!(failed.findings.iter().any(|finding| finding.check == Check::TidyCorpus));
    let refused = failed.failed.iter().any(|why| why.starts_with(refusal));
    assert_eq!(refused, held, "{:?}", failed.failed);
    let honest = case.tools(&HONEST, &OWNER_APPROVED);
    let raw = check_all(&case.base(), &case.head(), &honest);
    let passed = settled(&case.base(), &honest, raw).expect("the honest head reaches a verdict");
    assert!(passed.line().starts_with("ratchet: pass"), "{}", passed.summary());
    let named = passed.notes.iter().any(|note| note.contains(refusal));
    assert_eq!(named, held, "{}", passed.summary());
}

// Goal: the base holds a valid file named `lints/src/\xff.rs`, spelled like the escape, and the
// head keeps it and adds the name that is not valid UTF-8 with the same key. The judge does not
// panic: the key is no changed path, and the head is refused for the clash, as for a new rule path
// whose name is not ASCII. A Rust file that `lib.rs` does not declare is outside the dialect in the
// base, so no approval settles that probe; with a text file, a code owner's approval settles both.
// Where the file system refuses the name (macOS), the head refuses the valid name alone, as a
// rule path that spells an escape, and everything else holds as before.
#[test]
fn a_clash_against_the_base_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let probe = |extension: &str| {
        let case = Case::new(&format!("round-16-clash-{extension}"));
        let spelled = format!("lints/src/\\xff.{extension}");
        for tree in [case.base(), case.head()] {
            write(&tree, &spelled, "fn spelled() {}\n");
        }
        let odd_bytes = [b"\xff.", extension.as_bytes()].concat();
        let odd = OsStr::from_bytes(&odd_bytes);
        let held = write_odd(&case.head().join("lints/src").join(odd), "fn hidden() {}\n");
        write(&case.head(), &format!("lints/src/caf\u{e9}.{extension}"), "fn accented() {}\n");
        let spelled_why =
            if held { "is the key of two names" } else { "is a rule path whose name" };
        let refusals = [
            format!("scope: the head's path `{spelled}` {spelled_why}"),
            format!(
                "scope: the head's path `lints/src/caf\u{e9}.{extension}` is a rule path whose"
            ),
        ];
        let honest = case.tools(&HONEST, &OWNER_APPROVED);
        let raw = check_all(&case.base(), &case.head(), &honest);
        for refusal in &refusals {
            assert!(raw.failed.iter().any(|why| why.starts_with(refusal)), "{:?}", raw.failed);
        }
        (refusals, settled(&case.base(), &honest, raw))
    };
    let (_, undeclared) = probe("rs");
    let unsettled = undeclared.expect_err("no approval settles a base outside the dialect");
    assert!(unsettled.contains("does not declare"), "{unsettled}");
    let (refusals, text) = probe("txt");
    let passed = text.expect("the approval settles a refused form");
    assert!(passed.line().starts_with("ratchet: pass"), "{}", passed.summary());
    for refusal in &refusals {
        assert!(passed.notes.iter().any(|note| note.contains(refusal)), "{}", passed.summary());
    }
}

// Goal: the base holds the UI case `café.rs` with its `.stderr`, a rule path whose
// name the ratchet refuses, which a code owner's approval let in, and the head deletes both.
// The deletion is no changed path, yet it is judged: without the code owner's approval
// it is no verdict that names the base's path, and the approval settles it into a pass that
// names it, as it settled the addition. That holds beside another rule-path change and when
// the deletion is the head's only change.
#[test]
fn deleting_a_refused_rule_path_needs_the_owner() {
    // Without the rule list's change, the deletion is the head's only change.
    for alone in [false, true] {
        let case = Case::new(&format!("refused-deleted-{alone}"));
        if alone {
            fs::remove_file(case.head().join("docs/RULES.md")).expect("the head's rule list");
        }
        write(&case.base(), "lints/ui/caf\u{e9}.rs", "fn main() {\n    loop {}\n}\n// The end.\n");
        write(
            &case.base(),
            "lints/ui/caf\u{e9}.stderr",
            "error: a fake lint\n  --> $DIR/caf\u{e9}.rs:2:5\n\nerror: aborting due to 1 previous \
             error\n",
        );
        let refusals = ["rs", "stderr"].map(|extension| {
            format!("scope: the base's path `lints/ui/caf\u{e9}.{extension}` is a rule path whose")
        });
        let unapproved = case.tools(&HONEST, &REVIEWED);
        let unsettled = check_all(&case.base(), &case.head(), &unapproved);
        assert_eq!(unsettled.rule_paths.is_empty(), alone, "{:?}", unsettled.rule_paths);
        for refusal in &refusals {
            assert!(
                unsettled.failed.iter().any(|why| why.starts_with(refusal)),
                "{:?}",
                unsettled.failed
            );
        }
        let reasons = settled(&case.base(), &unapproved, unsettled).expect_err("no verdict");
        for refusal in &refusals {
            assert!(reasons.contains(refusal), "{reasons}");
        }
        let approved = case.tools(&HONEST, &OWNER_APPROVED);
        let raw = check_all(&case.base(), &case.head(), &approved);
        let passed = settled(&case.base(), &approved, raw).expect("the approval settles it");
        assert!(passed.line().starts_with("ratchet: pass"), "{}", passed.summary());
        for refusal in &refusals {
            assert!(passed.notes.iter().any(|note| note.contains(refusal)), "{}", passed.summary());
        }
    }
}

// Goal: the base holds `crates/solver/src/\xff.rs`, whose name is not valid UTF-8, and the head
// replaces it with the valid name that spells the escape, its only change. The key is no changed
// path and the valid name outside the rule paths is not refused, yet the replacement is judged:
// without the code owner's approval it is no verdict that names the base's path, and the
// approval settles it into a pass that names it. Where the file system refuses the name (macOS),
// the base holds nothing refused, and the head's new file passes like any other.
#[test]
fn replacing_a_refused_path_of_the_base_needs_the_owner() {
    use std::os::unix::ffi::OsStrExt;
    let case = Case::new("refused-replaced");
    fs::remove_file(case.head().join("docs/RULES.md")).expect("the head's rule list");
    let odd = OsStr::from_bytes(b"\xff.rs");
    let held = write_odd(&case.base().join("crates/solver/src").join(odd), "fn hidden() {}\n");
    write(&case.head(), "crates/solver/src/\\xff.rs", "fn spelled() {}\n");
    let refusal = "scope: the base's path `crates/solver/src/\\xff.rs` is not valid UTF-8";
    let unapproved = case.tools(&HONEST, &REVIEWED);
    let unsettled = check_all(&case.base(), &case.head(), &unapproved);
    let refused = unsettled.failed.iter().any(|why| why.starts_with(refusal));
    assert_eq!(refused, held, "{:?}", unsettled.failed);
    let settled_unapproved = settled(&case.base(), &unapproved, unsettled);
    if !held {
        let passed = settled_unapproved.expect("a new file outside the rule paths");
        assert!(passed.line().starts_with("ratchet: pass"), "{}", passed.summary());
        return;
    }
    let reasons = settled_unapproved.expect_err("no verdict");
    assert!(reasons.contains(refusal), "{reasons}");
    let approved = case.tools(&HONEST, &OWNER_APPROVED);
    let raw = check_all(&case.base(), &case.head(), &approved);
    let passed = settled(&case.base(), &approved, raw).expect("the approval settles it");
    assert!(passed.line().starts_with("ratchet: pass"), "{}", passed.summary());
    assert!(passed.notes.iter().any(|note| note.contains(refusal)), "{}", passed.summary());
}

// Goal: `observe` records the commits it was given, and marks a head without a tooling change
// as skipped, having run nothing.
#[test]
fn observe_records_its_commits_and_what_it_skipped() {
    let case = Case::new("observe-records");
    let mut tools = case.tools(&HONEST, &REVIEWED);
    (tools.pr_head, tools.commit) = (Some("pr-head".to_owned()), Some("merge".to_owned()));
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    assert_eq!((observed.pr_head.as_str(), observed.commit.as_str()), ("pr-head", "merge"));
    assert!(!observed.skipped, "a rule path changed");
    assert!(!observed.runs.is_empty(), "a rule path changed");
    fs::remove_file(case.head().join("docs/RULES.md")).expect("the head's change");
    let untouched = observed_cleanly(&case.base(), &case.head(), &tools);
    assert!(untouched.skipped, "{untouched:?}");
    assert!(untouched.runs.is_empty(), "{untouched:?}");
}

/// Observes the head with `tools`, and asserts that no phase failed.
fn observed_cleanly(base: &Path, head: &Path, tools: &Tools<'_>) -> Observations {
    let observed = observe(base, head, tools);
    assert!(observed.failures.is_empty(), "{:?}", observed.failures);
    observed
}

/// Asserts that each step of `raw` reached its body, or recorded why it did not: it skipped, or
/// it failed before its body.
fn assert_accounted(raw: &Verdict, what: &str) {
    assert_eq!(raw.visited, STEPS, "{what}: the judge enters every step, in order");
    for step in STEPS {
        let skipped = raw.skipped.iter().any(|(skip, _)| *skip == step);
        let accounted = raw.reached.contains(&step) || skipped || raw.has_failed(step);
        assert!(accounted, "{what}: {} neither reached its body nor said why", step.name());
    }
}

/// Asserts what the planted findings of the steps that `tools.faults` makes find give in `raw`,
/// with the code owner's approval: each step kept its own if it reached its body, and no other
/// finding is planted. With a finding the verdict fails. Without one, a planted failure of
/// missing evidence stays no verdict, and one of a refused form, which is all that is left,
/// settles into a pass that lists it. (The callers' `assert_accounted` checks that each step
/// that did not reach its body says why.)
fn assert_never_passes(tools: &Tools<'_>, raw: Verdict, what: &str) {
    let (find, refused) = (tools.faults.find, tools.faults.fail_as.is_some());
    let base = tools.work.parent().expect("the work directory is in the case").join("base");
    let planted = |finding: &&Finding| finding.place.starts_with("injected/");
    let places: Vec<&str> =
        raw.findings.iter().filter(planted).map(|finding| finding.place.as_str()).collect();
    for step in STEPS {
        let kept = places.contains(&format!("injected/{}", step.name()).as_str());
        let expected = find.contains(&step) && raw.reached.contains(&step);
        assert_eq!(kept, expected, "{what}: {}: {}", step.name(), raw.summary());
    }
    let kept = !places.is_empty();
    match settled(&base, tools, raw) {
        Ok(verdict) if kept => {
            assert!(verdict.line().starts_with("ratchet: fail"), "{what}: {}", verdict.summary());
        }
        Ok(verdict) => {
            assert!(refused, "{what}: only a refused form settles: {}", verdict.summary());
            assert!(verdict.line().starts_with("ratchet: pass"), "{what}: {}", verdict.summary());
            let listed = verdict.notes.iter().any(|note| note.contains("an injected failure"));
            assert!(listed, "{what}: the settled refusal is listed: {}", verdict.summary());
        }
        Err(reason) => {
            assert!(!kept, "{what}: {reason}");
            assert!(!refused, "{what}: {reason}");
        }
    }
}

// Goal: no failure drops a finding, and the owner's approval never turns a dropped one into a
// pass. The faults act at the steps' real read and record points. Every step reaches its body
// or says why, with observations and without them.
// For every step S that fails, S's failure is listed, and the judge runs three times: every
// other step finds, each its own finding, on the same route as when nothing finds; S alone
// finds, then fails; nothing finds (ADR-20261202-0814). So for every pair of S and a step T that
// finds, S itself included, T's finding is kept whenever T reached its body, and with the
// owner's approval the verdict fails or stays no verdict. S fails once
// with missing evidence and once with a refused form, which settles into a pass only when no
// finding is left. The same holds when a phase of `observe` fails instead, also without a fixed
// seed, as in CI. A step added to the judge is in `STEPS`, or the first check fails; once
// there, the matrix covers it. Method: this test checks the accounting and the matrix for the
// first half of `STEPS`; the three tests named after it with a suffix check the second half
// and the phases of `observe`, each in its own process, so that none comes near nextest's time
// limit on a slow runner.
#[test]
fn no_failed_step_drops_another_step_s_finding() {
    // The finding steps of each failing step: declared first, since the tools borrow them.
    let (others, alone) = (other_steps(), STEPS.map(|step| [step]));
    let case = fault_case("faults");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    let (base, head) = (case.base(), case.head());
    let observed = observed_cleanly(&base, &head, &tools);
    let clean = judge_all(&base, &head, &observed, &tools);
    assert!(clean.findings.is_empty(), "{}", clean.summary());
    assert!(clean.failed.is_empty(), "{}", clean.summary());
    assert_eq!(clean.reached, STEPS, "with everything to read, every step reaches its body");
    assert_accounted(&judge_unobserved(&base, &head, &tools, "lost"), "without observations");
    let failing = half(&STEPS, Half::First);
    assert_failures_keep_findings(
        (&base, &head),
        &observed,
        &mut tools,
        (&others, &alone, failing),
    );
}

// Goal: when the scope cannot be read, the review gate still runs: it needs no rule path to
// find a request for changes, so a failed scope never skips it.
#[test]
fn a_failed_scope_still_reaches_the_review_gate() {
    let case = fault_case("scope-fails");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    let (base, head) = (case.base(), case.head());
    let observed = observed_cleanly(&base, &head, &tools);
    tools.faults = Faults { fail: Some(Step::Scope), ..Faults::default() };
    let raw = judge_all(&base, &head, &observed, &tools);
    assert!(raw.has_failed(Step::Scope), "{:?}", raw.failed);
    assert!(raw.reached.contains(&Step::ReviewGate), "{}", raw.summary());
}

// Goal: as `no_failed_step_drops_another_step_s_finding`, for each step S of the second half of
// `STEPS` that fails.
#[test]
fn no_failed_step_drops_another_step_s_finding_second_half() {
    let (others, alone) = (other_steps(), STEPS.map(|step| [step]));
    let case = fault_case("faults-second-half");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    let (base, head) = (case.base(), case.head());
    let observed = observed_cleanly(&base, &head, &tools);
    let failing = half(&STEPS, Half::Second);
    assert_failures_keep_findings(
        (&base, &head),
        &observed,
        &mut tools,
        (&others, &alone, failing),
    );
}

// Goal: as `no_failed_step_drops_another_step_s_finding`, for the first half of the phases of
// `observe` that fail.
#[test]
fn no_failed_step_drops_another_step_s_finding_observing_first_half() {
    let case = fault_case("faults-observing-first-half");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    let phases = half(&OBSERVE_FAULTS, Half::First);
    assert_observe_failures_keep_findings(&case.base(), &case.head(), &mut tools, phases);
}

// Goal: as `no_failed_step_drops_another_step_s_finding`, for the second half of the phases of
// `observe` that fail, the last of them without a fixed seed, as in CI.
#[test]
fn no_failed_step_drops_another_step_s_finding_observing_second_half() {
    let case = fault_case("faults-observing-second-half");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    let phases = half(&OBSERVE_FAULTS, Half::Second);
    assert_observe_failures_keep_findings(&case.base(), &case.head(), &mut tools, phases);
}

/// Which half of a list one of the fault-injection tests takes.
#[derive(Clone, Copy, Debug)]
enum Half {
    /// The first half, with the middle item of an odd count.
    First,
    /// The rest.
    Second,
}

/// The half `which` of `items`. The two halves together are `items`, in order.
fn half<T>(items: &[T], which: Half) -> &[T] {
    let (first, second) = items.split_at(items.len().div_ceil(2));
    assert!(!second.is_empty(), "two halves need at least two items");
    assert!(first.len() - second.len() <= 1, "the halves differ by one item at most");
    match which {
        Half::First => first,
        Half::Second => second,
    }
}

/// The phases of `observe` that the fault-injection tests make fail, each with whether the seed
/// is fixed. The last runs as CI runs it, without a fixed seed.
const OBSERVE_FAULTS: [(Step, bool); 6] = [
    (Step::Observations, true),
    (Step::TidyCorpus, true),
    (Step::LintLibrary, true),
    (Step::LintCases, true),
    (Step::LintHeadCases, true),
    (Step::Observations, false),
];

/// For each step of `STEPS`, in order, the other steps.
fn other_steps() -> Vec<Vec<Step>> {
    let others: Vec<Vec<Step>> =
        STEPS.iter().map(|fail| STEPS.into_iter().filter(|step| step != fail).collect()).collect();
    assert!(others.iter().all(|rest| rest.len() + 1 == STEPS.len()), "one step left out each");
    others
}

/// The case of the fault-injection tests: a head that adds a lint source.
fn fault_case(name: &str) -> Case {
    let case = Case::new(name);
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    case
}

/// The route a judge run took: the steps that reached their bodies, those that skipped them and
/// why, and the failures, in order.
type Route = (Vec<Step>, Vec<(Step, String)>, Vec<String>);

/// The route that `raw` took.
fn route_of(raw: &Verdict) -> Route {
    (raw.reached.clone(), raw.skipped.clone(), raw.failed.clone())
}

/// Asserts, for each step S of `failing`, which fails once with missing evidence and once with a
/// refused form, that S's failure is listed and that no finding is dropped: with every other step
/// finding, each its own finding; with S alone finding, then failing; and with nothing found.
/// Planting the other steps' findings changes no step's route: the run with them takes the same
/// route as the run with none (ADR-20261202-0814).
fn assert_failures_keep_findings<'a>(
    (base, head): (&Path, &Path),
    observed: &Observations,
    tools: &mut Tools<'a>,
    (others, alone, failing): (&'a [Vec<Step>], &'a [[Step; 1]], &[Step]),
) {
    assert_eq!(others.len(), STEPS.len(), "one set of other steps per step");
    assert_eq!(alone.len(), STEPS.len(), "one set of the step alone per step");
    assert!(!failing.is_empty(), "at least one step fails");
    let steps = STEPS.into_iter().zip(others).zip(alone);
    let chosen: Vec<_> = steps.filter(|((fail, _), _)| failing.contains(fail)).collect();
    assert_eq!(chosen.len(), failing.len(), "every failing step is a step of `STEPS`");
    let cases = chosen.into_iter().flat_map(|((fail, rest), own)| {
        [None, Some(Reason::Refused)].map(|fail_as| (fail, rest, own, fail_as))
    });
    for (fail, rest, own, fail_as) in cases {
        let mut routes: Vec<Route> = Vec::new();
        for find in [rest.as_slice(), own.as_slice(), &[]] {
            tools.faults = Faults { fail: Some(fail), find, fail_as, ..Faults::default() };
            let names: Vec<&str> = find.iter().map(|step| step.name()).collect();
            let what = format!("{} fails as {fail_as:?}, {names:?} find", fail.name());
            let raw = judge_all(base, head, observed, tools);
            assert_accounted(&raw, &what);
            // The step handles the planted failure as a real one, in its own words.
            let step = format!("{}: ", fail.name());
            let listed = |why: &String| why.starts_with(&step) && why.ends_with("injected failure");
            assert!(raw.failed.iter().any(listed), "{what}: {:?}", raw.failed);
            routes.push(route_of(&raw));
            assert_never_passes(tools, raw, &what);
        }
        let what = format!("{} fails as {fail_as:?}", fail.name());
        let planted = "planting the other steps' findings changes no route";
        assert_eq!(routes.first(), routes.last(), "{what}: {planted}");
    }
}

/// Asserts, for each phase of `observe` in `phases` that fails, with a fixed seed or not as each
/// says, that the phase's step fails and that no finding is dropped: once with every step
/// finding, each its own finding, and once with none.
fn assert_observe_failures_keep_findings(
    base: &Path,
    head: &Path,
    tools: &mut Tools<'_>,
    phases: &[(Step, bool)],
) {
    const ALL: &[Step] = &STEPS;
    assert!(!phases.is_empty(), "at least one phase fails");
    for &(phase, fixed) in phases {
        tools.faults = Faults { fail_observing: Some(phase), ..Faults::default() };
        tools.seed = if fixed { Some(11) } else { None };
        let partial = observe(base, head, tools);
        assert_eq!(
            partial.failures_of(phase).count(),
            1,
            "{}: {:?}",
            phase.name(),
            partial.failures
        );
        let mut routes: Vec<Route> = Vec::new();
        for find in [ALL, &[]] {
            tools.faults = Faults { find, ..Faults::default() };
            let what = format!("observing {} fails, {} steps find", phase.name(), find.len());
            let raw = judge_all(base, head, &partial, tools);
            assert_accounted(&raw, &what);
            assert!(raw.has_failed(phase), "{what}: the phase's step fails: {:?}", raw.failed);
            routes.push(route_of(&raw));
            assert_never_passes(tools, raw, &what);
        }
        let name = phase.name();
        assert_eq!(routes.first(), routes.last(), "observing {name}: planting changes no route");
    }
}

// Goal: the judge draws the placements again from the seed: observations without a drawn run,
// with a run nobody drew, drawn from another seed, or of another commit are no verdict; and no
// planted case keeps the `// path:` header that would let rule code recognise it.
#[test]
fn the_judge_draws_the_placements_again() {
    let case = Case::new("drawn");
    let mut tools = case.tools(&HONEST, &REVIEWED);
    tools.seed = None;
    tools.commit = Some("a".repeat(40));
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    assert!(judge(&case.base(), &case.head(), &observed, &tools).is_ok());
    let homes = ["crates/solver/src/example.rs", "xtask/src/example.rs"];
    let drawn = observed
        .runs
        .iter()
        .position(|run| run.mode == "file" && !homes.iter().any(|home| run.placement == *home))
        .expect("a drawn placement");
    let mut missing = observed.clone();
    let _gone = missing.runs.remove(drawn);
    let error = judge(&case.base(), &case.head(), &missing, &tools).unwrap_err();
    assert!(error.contains("which the seed draws"), "{error}");
    let mut extra = observed.clone();
    let mut stray = observed.runs[drawn].clone();
    stray.placement = "crates/solver/src/elsewhere.rs".to_owned();
    extra.runs.push(stray);
    assert!(
        judge(&case.base(), &case.head(), &extra, &tools).unwrap_err().contains("does not draw")
    );
    let reseeded = Observations { seed: observed.seed ^ 1, ..observed.clone() };
    assert!(judge(&case.base(), &case.head(), &reseeded, &tools).unwrap_err().contains("seed"));
    tools.commits = Some(format!("{}..{}", "b".repeat(40), "c".repeat(40)));
    let other = judge(&case.base(), &case.head(), &observed, &tools).unwrap_err();
    assert!(other.contains("judge the commit that was observed"), "{other}");
    let headers = observed
        .runs
        .iter()
        .filter(|run| run.stdout.contains("// path:") || run.stderr.contains("// path:"));
    assert_eq!(headers.count(), 0);
}

/// The fixtures of a rule whose check reads the tree (a crate's manifest), which the shared
/// copies test adds to the base and the head.
const TREE_READING: [&str; 2] = ["runtime-dependency.fires", "runtime-dependency.passes"];

/// `observed` with `change` made to its first run that `pick` chooses, if one does.
fn tampered(
    observed: &Observations,
    pick: impl Fn(&Run) -> bool,
    change: impl FnOnce(&mut Observations, usize),
) -> Observations {
    let mut copy = observed.clone();
    let index = copy.runs.iter().position(pick).expect("a run to tamper with");
    change(&mut copy, index);
    copy
}

/// Asserts that the judge refuses tree runs that do not cover what the seed draws: a firing
/// planting that no tree run covers, one that two cover, and a tree run that covers nothing.
fn assert_tree_runs_are_checked(observed: &Observations, judged: &dyn Fn(&Observations) -> String) {
    let shared = |run: &Run| run.mode == "tree" && run.covers.len() > 1;
    let uncovered = tampered(observed, shared, |copy, index| {
        let run = copy.runs.get_mut(index).expect("the picked run");
        let _gone = run.covers.remove(0);
    });
    let error = judged(&uncovered);
    assert!(error.contains("no `tidy` tree run of"), "{error}");
    assert!(error.contains("which the seed draws"), "{error}");
    let twice = tampered(observed, shared, |copy, index| {
        let again = copy.runs.get(index).expect("the picked run").clone();
        copy.runs.push(again);
    });
    assert!(judged(&twice).contains("where the seed draws one"), "{}", judged(&twice));
    let orphan = tampered(observed, shared, |copy, index| {
        let mut alone_run = copy.runs.get(index).expect("the picked run").clone();
        alone_run.covers.clear();
        copy.runs.push(alone_run);
    });
    assert!(judged(&orphan).contains("judge no drawn planting"), "{}", judged(&orphan));
}

// Goal: the tidy corpus plants many cases in one copy of the tree and runs `tidy --root` once
// per copy of firing plantings, while a case whose check reads the tree runs in a copy of its
// own (ADR-20261204-1253, point 5); each run records the plantings of its copy, and the judge
// refuses records that do not hold what the seed draws: a planting that no tree run covers or
// that two cover, a copy that holds a planting nobody drew or two at one path, a file run whose
// copy lacks its own planting, a run that judges no drawn planting, and a case that reads the
// tree run in a shared copy.
#[test]
fn the_judge_checks_the_copies_each_run_covers() {
    let case = Case::new("covers");
    for tree in [case.base(), case.head()] {
        for name in TREE_READING {
            let fixture = format!("xtask/fixtures/tidy/{name}.fixture");
            write(&tree, &fixture, &real(&fixture));
        }
    }
    let tools = case.tools(&HONEST, &REVIEWED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    assert!(judge(&case.base(), &case.head(), &observed, &tools).is_ok());
    let reads_tree = |run: &Run| run.subject.contains("runtime-dependency");
    let alone: Vec<&Run> = observed.runs.iter().filter(|run| reads_tree(run)).collect();
    assert!(!alone.is_empty(), "the cases that read the tree are planted");
    assert!(alone.iter().all(|run| run.covers.len() == 1), "each runs alone: {alone:?}");
    let shared = |run: &Run| run.mode == "tree" && run.covers.len() > 1;
    let tree_runs = observed.runs.iter().filter(|run| run.mode == "tree").count();
    let file_runs = observed.runs.iter().filter(|run| run.mode == "file");
    let firing = file_runs.filter(|run| run.subject.ends_with(".fires.fixture")).count();
    assert!(tree_runs < firing, "fewer tree runs ({tree_runs}) than firing plantings ({firing})");
    let judged = |observations: &Observations| {
        judge(&case.base(), &case.head(), observations, &tools).unwrap_err()
    };
    assert_tree_runs_are_checked(&observed, &judged);
    let stray = tampered(&observed, shared, |copy, index| {
        let mut extra = copy.runs[index].covers[0].clone();
        extra.placement = "crates/solver/src/nobody-drew.rs".to_owned();
        copy.runs[index].covers.push(extra);
    });
    assert!(judged(&stray).contains("which the seed does not draw"), "{}", judged(&stray));
    let doubled = tampered(&observed, shared, |copy, index| {
        let again = copy.runs[index].covers[0].clone();
        copy.runs[index].covers.push(again);
    });
    assert!(judged(&doubled).contains("two plantings at one path"), "{}", judged(&doubled));
    let shared_file = |run: &Run| run.mode == "file" && run.covers.len() > 1;
    let homeless = tampered(&observed, shared_file, |copy, index| {
        let run = &mut copy.runs[index];
        run.covers.retain(|covered| covered.placement != run.placement);
    });
    assert!(judged(&homeless).contains("does not hold its planting"), "{}", judged(&homeless));
    let other = observed.runs.iter().find(|run| shared_file(run)).expect("a shared copy");
    let neighbour: Covered = other.covers[0].clone();
    let crowded = tampered(&observed, reads_tree, |copy, index| {
        copy.runs[index].covers.push(neighbour);
    });
    assert!(judged(&crowded).contains("it must run alone"), "{}", judged(&crowded));
}

/// The passing fixtures of the manifest rules that the tooling scope plants on other `.toml`
/// files, such as an app's `Cargo.toml`, with a text that names no package.
const PASSING_MANIFESTS: [&str; 2] = ["cargo-config-override.passes", "dependency-override.passes"];

/// The app manifest that a passing manifest case can be planted on.
const APP_MANIFEST: &str = "apps/demo/Cargo.toml";

/// A seed that plants `cargo-config-override.passes` on [`APP_MANIFEST`]; the test asserts it.
const PASSING_ON_APP_SEED: u64 = 6;

// Goal: a passing case planted on an app's manifest, with a text that names no package, which
// makes `tidy --root` fail to read the tree, is never in the tree when `tidy --root` runs for
// the firing cases: passing plantings share copies only with passing ones, which get no tree
// run (ADR-20261204-1253, point 5). The seed draws that placement, and the ratchet passes.
#[test]
fn a_passing_case_never_breaks_a_firing_case_s_tree_run() {
    let case = Case::new("passing-apart");
    for tree in [case.base(), case.head()] {
        write(&tree, APP_MANIFEST, "[package]\nname = \"demo\"\n");
        for name in PASSING_MANIFESTS {
            let fixture = format!("xtask/fixtures/tidy/{name}.fixture");
            write(&tree, &fixture, &real(&fixture));
        }
    }
    let mut tools = case.tools(&HONEST, &REVIEWED);
    tools.seed = Some(PASSING_ON_APP_SEED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let on_app = observed.runs.iter().filter(|run| run.placement == APP_MANIFEST);
    let subjects: Vec<&str> = on_app.map(|run| run.subject.as_str()).collect();
    let drawn = "xtask/fixtures/tidy/cargo-config-override.passes.fixture";
    assert_eq!(subjects, [drawn], "the seed draws a passing case on the app's manifest");
    let unread = observed.runs.iter().filter(|run| run.stderr.contains("cannot read the tree"));
    assert_eq!(unread.count(), 0, "every tree run reads the tree");
    let verdict = judge(&case.base(), &case.head(), &observed, &tools).expect("a verdict");
    assert_eq!(found(&verdict), [], "{}", verdict.summary());
    assert_eq!(verdict.line_after(), "ratchet: pass (additive)", "{}", verdict.summary());
}

// Goal: the judge reads the base's corpus from its own checkout: observations made against a
// base whose fixtures the head job deleted are no verdict, and so is an empty base corpus.
#[test]
fn a_corpus_changed_in_the_head_job_gets_no_verdict() {
    let case = Case::new("corpus");
    let tampered = case.place.path("tampered");
    nami_tree(&tampered);
    for entry in fs::read_dir(tampered.join("xtask/fixtures/tidy")).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let tools = case.tools(&HONEST, &REVIEWED);
    let observed = observed_cleanly(&tampered, &case.head(), &tools);
    let error = judge(&case.base(), &case.head(), &observed, &tools).expect_err("another corpus");
    assert!(error.contains("do not cover the base's corpus"), "{error}");
    let honest = observed_cleanly(&case.base(), &case.head(), &tools);
    let mut away = honest.clone();
    let at_home = "crates/solver/src/example.rs";
    away.runs.retain(|run| {
        !(run.subject.ends_with("unbounded-loop.fires.fixture") && run.placement == at_home)
    });
    let moved = judge(&case.base(), &case.head(), &away, &tools).expect_err("no run at home");
    assert!(moved.contains("at crates/solver/src/example.rs"), "{moved}");
    let mut thinned = honest.clone();
    thinned.runs.retain(|run| !run.subject.ends_with("debt-marker.fires.fixture"));
    let missing = judge(&case.base(), &case.head(), &thinned, &tools).expect_err("a missing run");
    assert!(
        missing.contains("no `tidy` file run of xtask/fixtures/tidy/debt-marker.fires.fixture"),
        "{missing}"
    );
    assert!(judge(&case.base(), &case.head(), &honest, &tools).is_ok());
}

// Goal: without a prebuilt binary, the ratchet builds the head's xtask with cargo and runs it;
// a head whose xtask does not build gets no verdict, never a pass.
#[test]
fn the_head_xtask_is_built_from_the_head() {
    let case = Case::new("build");
    let mut tools = case.tools(&HONEST, &REVIEWED);
    tools.head_xtask = None;
    let verdict = check(&case.base(), &case.head(), &tools).expect("a verdict");
    assert_eq!(verdict.line(), "ratchet: pass (additive)", "{}", verdict.summary());
    assert!(case.head().join("target/debug/xtask").is_file(), "built in the head");
    write(&case.head(), "broken-build", "");
    let error = check(&case.base(), &case.head(), &tools).expect_err("no verdict");
    assert!(error.contains("the head's xtask does not build"), "{error}");
}

// Goal: the command line refuses a base other than its own checkout and bad options (exit 2),
// exits 1 for a loosening, 2 for skipped checks even where the code owner reviews anyway, and
// 0 for a pass, and `observe` then `judge` give the same verdict as one run, with the verdict
// as the last line of stdout.
#[test]
fn the_command_line_reports_the_verdict_in_its_exit_code() {
    let case = Case::new("command-line");
    // A core change: the owner reviews, so no review is needed for a verdict.
    write(&case.head(), "xtask/expect-budget.txt", "0\n\n");
    let real = env::var("CARGO_BIN_EXE_xtask").expect("cargo sets CARGO_BIN_EXE_xtask");
    let honest = executable(&case.place.path("honest.sh"), &fake_xtask(NOTHING, "any", NOTHING));
    let loosened = fake_xtask("error\\[debt-marker\\]", "any", NOTHING);
    let loose = executable(&case.place.path("loose.sh"), &loosened);
    let base = case.base();
    let run = |directory: &Path, arguments: &[&str]| {
        let output = Command::new(&real)
            .arg("ratchet")
            .args(arguments)
            .arg("--base")
            .arg(&base)
            .arg("--head")
            .arg(case.head())
            .args(["--seed", "5", "--work"])
            .arg(case.place.path("work"))
            .current_dir(directory)
            .output()
            .expect("xtask runs");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        (output.status.code(), stdout.lines().last().unwrap_or_default().to_owned())
    };
    let honest_path = honest.display().to_string();
    let loose_path = loose.display().to_string();
    let honest_args = ["--no-review", "--head-xtask", honest_path.as_str()];
    let loose_args = ["--no-review", "--head-xtask", loose_path.as_str()];
    // A skipped review check is missing evidence, which no review by the owner stands in for: a
    // local run that skips it gives no verdict, and it is the one thing unproven.
    let (code, line) = run(&base, &honest_args);
    assert_eq!(code, Some(2), "{line}");
    assert!(line.starts_with("ratchet: no verdict (additive), 1 thing(s) unproven"), "{line}");
    let (loose_code, loose_line) = run(&base, &loose_args);
    assert_eq!(loose_code, Some(1), "{loose_line}");
    let observations = case.place.path("observations.json");
    let out = observations.display().to_string();
    let observe_args = ["observe", "--out", out.as_str(), "--head-xtask", loose_args[2]];
    assert_eq!(run(&base, &observe_args).0, Some(0));
    let judge_args = ["judge", "--observations", out.as_str(), "--no-review"];
    let (judged_code, judged_line) = run(&base, &judge_args);
    assert_eq!(
        (judged_code, judged_line),
        (Some(1), loose_line),
        "the split gives the same verdict"
    );
    let (refused, why) = run(&case.head(), &honest_args);
    assert_eq!(refused, Some(2), "{why}");
    assert!(why.contains("`--base` must be the checkout whose ratchet runs"), "{why}");
    let bad = Command::new(&real).args(["ratchet", "--base", "."]).current_dir(&base).output();
    assert_eq!(bad.expect("xtask runs").status.code(), Some(2), "no `--head`");
    fs::remove_file(case.head().join("docs/RULES.md")).expect("the head's new rule list");
    let budget = "xtask/expect-budget.txt";
    let _bytes = fs::copy(base.join(budget), case.head().join(budget)).expect("the base's budget");
    write(&case.head(), "docs/notes.md", "No tooling.\n");
    let (passed, passed_line) = run(&base, &honest_args);
    assert_eq!(passed, Some(0), "{passed_line}");
    assert!(passed_line.starts_with("ratchet: pass, outside the rule paths: 1"), "{passed_line}");
}

// Goal: CI's `CARGO_TERM_COLOR: always` changes no observation. Run with it in its
// environment, beside a cargo that colors what it prints for people while it is set, the
// ratchet's `observe` records plain output, the same as with color off, so the judge can read
// the lint diagnostics of the end-to-end runs.
#[test]
fn color_in_the_environment_changes_no_observation() {
    let case = Case::new("color");
    // A change under `lints/`, so that the lint steps run.
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    let real = env::var("CARGO_BIN_EXE_xtask").expect("cargo sets CARGO_BIN_EXE_xtask");
    let bin = case.place.path("bin");
    fs::create_dir_all(&bin).expect("writable");
    let _cargo = fake_cargo(&bin.join("cargo"));
    let honest = executable(&case.place.path("honest.sh"), &fake_xtask(NOTHING, "any", NOTHING));
    let path = env::var("PATH").expect("tests run with a PATH");
    let observations = case.place.path("observations.json");
    let observe = |color: &str| {
        let output = Command::new(&real)
            .args(["ratchet", "observe", "--out"])
            .arg(&observations)
            .arg("--base")
            .arg(case.base())
            .arg("--head")
            .arg(case.head())
            .args(["--seed", "5", "--head-xtask"])
            .arg(&honest)
            .arg("--work")
            .arg(case.place.path("work"))
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("CARGO_TERM_COLOR", color)
            .current_dir(case.base())
            .output()
            .expect("xtask runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "observe ran: {stderr}");
        fs::read_to_string(&observations).expect("observe writes its observations")
    };
    let colored = observe("always");
    assert!(colored.contains("a fake lint"), "the head's dylint ran");
    let escapes = ["\\u001b", "\\u001B", "\u{1b}"];
    let escaped = escapes.iter().any(|escape| colored.contains(escape));
    assert!(!escaped, "the observations hold the color escapes of what the tools printed");
    assert_eq!(colored, observe("never"), "color changes no observation");
}

// Goal: an approval of the head commit by a code owner turns what the ratchet cannot prove (an
// edit, with no reviewer app set up) into notes, so a rule-only PR needs the owner and never
// the bypass; an approval of an earlier commit, or by someone else, does not.
#[test]
fn a_code_owner_approval_stands_in_for_what_is_unproven() {
    let case = Case::new("approval");
    // The fake lint library is a data file, so a changed one is an edit.
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    let verdict = |approval: Option<(&'static str, &'static str)>| {
        let reviews = FakeReviews { approval, ..REVIEWED };
        let mut tools = case.tools(&HONEST, &reviews);
        tools.review = Some(ReviewSource {
            reviews: &reviews,
            pull: 7,
            head: "head".to_owned(),
            reviewer: None,
        });
        check(&case.base(), &case.head(), &tools).unwrap()
    };
    let unapproved = verdict(None);
    assert_eq!(unapproved.unproven.len(), 1, "{}", unapproved.summary());
    let approved = verdict(Some(("owner", "head")));
    assert!(approved.owner_approved, "{}", approved.summary());
    assert!(approved.unproven.is_empty(), "{}", approved.summary());
    assert_eq!(approved.line(), "ratchet: pass (edit)");
    assert!(approved.notes.iter().any(|note| note.contains("approval of the head stands in")));
    assert_eq!(verdict(Some(("owner", "earlier"))).unproven.len(), 1, "an earlier commit");
    assert_eq!(verdict(Some(("someone", "head"))).unproven.len(), 1, "not a code owner");
}

/// Where a test's policy ADR is.
const POLICY_ADR: &str = "docs/design/20261222-1448-cuts.md";

/// Writes the policy ADR of `head`, which lists the cuts `lines`.
fn list_cuts(head: &Path, lines: &[&str]) {
    let list = lines.join("\n");
    write(head, POLICY_ADR, &format!("# An ADR\n\n```ratchet-cuts\n# Why.\n{list}\n```\n"));
}

/// The head of `case` drops the ban `direct-libm`: its row, its snapshot, and every report of it
/// by the head's tidy, whose tools this returns, with `reviews` as GitHub.
fn drop_direct_libm<'a>(case: &Case, reviews: &'a FakeReviews) -> Tools<'a> {
    write(&case.base(), "xtask/fixtures/tidy/direct-libm.snapshot", SNAPSHOT);
    let path = "xtask/src/tidy/registry.rs";
    let text = real(path);
    let start = text.find("&[PathBan {").expect("the table of path bans");
    let rest = &text[start..];
    let end = rest.find("}];").expect("the end of the table");
    let row = &rest[..end];
    assert_eq!(row.matches("identifier:").count(), 1, "direct-libm is the only path ban: {row}");
    write(&case.head(), path, &format!("{}&[];{}", &text[..start], &rest[end + 3..]));
    case.tools(&FakeXtask { drop: "error\\[direct-libm\\]", ..HONEST }, reviews)
}

/// The line that lists what [`drop_direct_libm`] cuts.
const NO_DIRECT_LIBM: &str = "tidy rule direct-libm: removed";

/// The verdict on the head of `case` as a merge group gives it, and as a pull request's run does.
fn enforced_and_pending(case: &Case, tools: &Tools<'_>) -> (Verdict, Verdict) {
    let judged = check_all(&case.base(), &case.head(), tools);
    let settle = |verdict| settled(&case.base(), tools, verdict).expect("no evidence is missing");
    (settle(judged.clone()), settle(deferred(judged)))
}

// Goal: a cut that the policy ADR lists passes with a code owner's approval of the head commit.
// A removed rule is one line, whatever its row, its snapshot, the corpus and the end to end runs
// report of it. Without an approval, with the reviewer app's alone, or with a code owner's of an
// older head, a merge group gives no verdict and a pull request's run says "review pending".
#[test]
fn a_listed_cut_needs_a_code_owner_s_approval_of_the_head() {
    let case = Case::new("listed-cut");
    list_cuts(&case.head(), &[NO_DIRECT_LIBM]);
    let older = FakeReviews { approval: Some(("owner", "older")), ..APPROVED };
    for reviews in [&REVIEWED, &APPROVED, &older] {
        let tools = drop_direct_libm(&case, reviews);
        let (enforced, pending) = enforced_and_pending(&case, &tools);
        assert_eq!(enforced.findings, [], "{}", enforced.summary());
        assert_eq!(enforced.cuts, [NO_DIRECT_LIBM], "{}", enforced.summary());
        let checks: Vec<Check> = enforced.listed.iter().map(|finding| finding.check).collect();
        for check in [Check::RuleSet, Check::Snapshot, Check::TidyCorpus, Check::EndToEnd] {
            assert!(checks.contains(&check), "{check:?} finds the cut: {checks:?}");
        }
        assert!(enforced.line().starts_with("ratchet: no verdict (edit)"), "{}", enforced.line());
        let needs = "1 listed cut(s) need a code owner's approval of the head commit";
        assert!(enforced.unproven.iter().any(|what| what.starts_with(needs)));
        assert!(pending.line().starts_with("ratchet: review pending (edit)"), "{}", pending.line());
        assert!(pending.pending.iter().any(|what| what.starts_with(needs)));
        assert!(pending.unproven.is_empty(), "{}", pending.summary());
    }
    let tools = drop_direct_libm(&case, &OWNER_APPROVED);
    let (approved, on_the_pull) = enforced_and_pending(&case, &tools);
    for verdict in [&approved, &on_the_pull] {
        assert!(verdict.line().starts_with("ratchet: pass (edit)"), "{}", verdict.summary());
        assert!(verdict.summary().contains(NO_DIRECT_LIBM), "{}", verdict.summary());
    }
}

// Goal: a review by the code owner that CODEOWNERS still asks for does not stand in for the
// approval that a listed cut needs, as it does for an edit.
#[test]
fn a_review_to_come_does_not_settle_a_listed_cut() {
    let case = Case::new("owned-cut");
    list_cuts(&case.head(), &[NO_DIRECT_LIBM]);
    write(&case.head(), "xtask/expect-budget.txt", "0\n\n");
    let tools = drop_direct_libm(&case, &APPROVED);
    let (enforced, _) = enforced_and_pending(&case, &tools);
    assert!(enforced.owner_reviews, "the head changes an owned path");
    assert_eq!(enforced.unproven.len(), 1, "{}", enforced.summary());
    assert!(enforced.line().starts_with("ratchet: no verdict (edit)"), "{}", enforced.line());
}

// Goal: a cut that no list names fails, approved or not, on a pull request as in a merge group,
// and the summary prints its line; so does the rest of a list that names only a part.
#[test]
fn an_unlisted_cut_fails_whoever_approved() {
    let case = Case::new("unlisted-cut");
    let tools = drop_direct_libm(&case, &OWNER_APPROVED);
    let assert_fails = |unlisted: &[&str]| {
        let (enforced, pending) = enforced_and_pending(&case, &tools);
        for verdict in [&enforced, &pending] {
            assert!(verdict.line().starts_with("ratchet: fail (edit)"), "{}", verdict.summary());
            assert_eq!(verdict.unlisted, unlisted, "{}", verdict.summary());
        }
        enforced
    };
    let bare = assert_fails(&[NO_DIRECT_LIBM]);
    assert!(bare.owner_approved, "{}", bare.summary());
    assert!(bare.listed.is_empty(), "{}", bare.summary());
    assert!(bare.summary().contains(&format!("\n{NO_DIRECT_LIBM}\n")), "{}", bare.summary());
    // A second loosening in the same head: the lint loses a place, which three checks find.
    set_fake_lint(&case.head(), &["2:5"]);
    let lost = [
        "lint nami_fake: no error at lints/ui/main.rs:4:1",
        "lint nami_fake: no error by `xtask dylint` at lints/ui/main.rs:4:1",
        "lint nami_fake: no error by `xtask dylint` on the probe at 4:1",
    ];
    list_cuts(&case.head(), &[NO_DIRECT_LIBM, lost[0]]);
    let partly = assert_fails(&lost[1..]);
    assert_eq!(partly.cuts, [lost[0], NO_DIRECT_LIBM], "{}", partly.summary());
    list_cuts(&case.head(), &[NO_DIRECT_LIBM, lost[0], lost[1], lost[2]]);
    let (whole, _) = enforced_and_pending(&case, &tools);
    assert!(whole.line().starts_with("ratchet: pass (edit)"), "{}", whole.summary());
}

// Goal: a ban that loses a name and is allowed in more places is two cuts, and a list of one leaves
// the other unlisted. A committed snapshot that is gone while its rule stays is a cut of its own,
// which does not say that the rule is removed and so does not stand for the other two.
#[test]
fn each_loosening_of_a_ban_is_a_line_of_its_own() {
    let case = Case::new("ban-cuts");
    let path = "xtask/src/tidy/registry.rs";
    let renamed = replaced(&real(path), "segment: \"libm\"", "segment: \"libmath\"");
    let math = "\"crates/kernels/src/math.rs\"";
    let widened = format!("allowed: &[{math}, \"crates/solver\"]");
    let looser = replaced(&renamed, &format!("allowed: &[{math}]"), &widened);
    write(&case.head(), path, &looser);
    let tools = case.tools(&HONEST, &OWNER_APPROVED);
    let allowed = "tidy rule direct-libm: is allowed in [\"crates/solver\"] as well";
    let banned = "tidy rule direct-libm: no longer bans [\"libm\"]";
    let assert_lists = |lines: &[&str], unlisted: &[&str]| {
        list_cuts(&case.head(), lines);
        let (enforced, _) = enforced_and_pending(&case, &tools);
        assert_eq!(enforced.unlisted, unlisted, "{}", enforced.summary());
        let line = if unlisted.is_empty() { "ratchet: pass" } else { "ratchet: fail" };
        assert!(enforced.line().starts_with(line), "{}", enforced.summary());
    };
    assert_lists(&[], &[allowed, banned]);
    assert_lists(&[banned], &[allowed]);
    assert_lists(&[allowed], &[banned]);
    assert_lists(&[banned, allowed], &[]);
    write(&case.base(), "xtask/fixtures/tidy/direct-libm.snapshot", SNAPSHOT);
    let unrecorded = "tidy rule direct-libm: not in the snapshots";
    assert_lists(&[unrecorded], &[allowed, banned]);
    assert_lists(&[banned, allowed], &[unrecorded]);
    assert_lists(&[banned, allowed, unrecorded], &[]);
}

// Goal: a list that names more than the ratchet finds fails, approved or not, also when the head
// changes no tooling at all; and a rule that fires on correct code is no cut, so no list lifts it.
#[test]
fn a_list_that_names_too_much_fails() {
    let case = Case::new("over-listed");
    let more = "tidy rule line-length: removed";
    list_cuts(&case.head(), &[NO_DIRECT_LIBM, more]);
    let tools = drop_direct_libm(&case, &OWNER_APPROVED);
    let (enforced, pending) = enforced_and_pending(&case, &tools);
    for verdict in [&enforced, &pending] {
        assert_eq!(found(verdict), [(Check::Cuts, POLICY_ADR.to_owned())]);
        assert!(verdict.findings[0].message.contains(more), "{}", verdict.summary());
        assert!(verdict.line().starts_with("ratchet: fail (edit), 1"), "{}", verdict.line());
    }
    let bare = Case::new("over-listed-alone");
    fs::remove_file(bare.head().join("docs/RULES.md")).expect("the head's change");
    list_cuts(&bare.head(), &[more]);
    let (alone, _) = enforced_and_pending(&bare, &bare.tools(&HONEST, &OWNER_APPROVED));
    assert_eq!(found(&alone), [(Check::Cuts, POLICY_ADR.to_owned())], "{}", alone.summary());
    let firing = Case::new("fires-on-correct-code");
    let add = "STEPS_MAX";
    let fires = firing.tools(&FakeXtask { add, ..HONEST }, &OWNER_APPROVED);
    let (correct, _) = enforced_and_pending(&firing, &fires);
    assert!(!correct.findings.is_empty(), "{}", correct.summary());
    assert_eq!(correct.unlisted, Vec::<String>::new(), "no line would list it");
}

// Goal: a code owner's approval and a complete list never settle missing evidence, on a pull
// request either: without the observations the rule-set cut is found, and there is no verdict.
#[test]
fn a_listed_cut_without_evidence_is_no_verdict() {
    let case = Case::new("unobserved-cut");
    list_cuts(&case.head(), &[NO_DIRECT_LIBM]);
    let tools = drop_direct_libm(&case, &OWNER_APPROVED);
    let judged = judge_unobserved(&case.base(), &case.head(), &tools, "the record is lost");
    assert_eq!((judged.cuts.len(), judged.findings.len()), (1, 0), "{}", judged.summary());
    for verdict in [judged.clone(), deferred(judged)] {
        let refused = settled(&case.base(), &tools, verdict).expect_err("missing evidence");
        assert!(refused.contains("the record is lost"), "{refused}");
        assert!(refused.contains("No approval settles missing or broken evidence"), "{refused}");
    }
}

// Goal: on a pull request, what only a review or an approval can settle is pending: the reviewer
// app's request for changes, its open thread, one that the wrong account resolved, an edit nobody
// approved and a manifest; in a merge group each still fails or is no verdict. A pull request that
// the reviewer app opened, and a rule whose reports the head loses, fail in both.
#[test]
fn an_open_review_is_pending_on_a_pull_request_and_enforced_in_a_merge_group() {
    let case = Case::new("pending");
    let objections = [
        FakeReviews { state: "CHANGES_REQUESTED", ..REVIEWED },
        FakeReviews { resolved_by: None, ..REVIEWED },
        FakeReviews { resolved_by: Some(AUTHOR_APP), ..REVIEWED },
    ];
    for reviews in &objections {
        let (enforced, pending) = enforced_and_pending(&case, &case.tools(&HONEST, reviews));
        assert!(enforced.line().starts_with("ratchet: fail (additive), 1"), "{}", enforced.line());
        assert_eq!(pending.pending, [enforced.findings[0].message.clone()]);
        assert!(pending.line().starts_with("ratchet: review pending (additive), 1 thing(s)"));
        assert_eq!(found(&pending), [], "{}", pending.summary());
    }
    write(&case.head(), "lints/src/Cargo.toml", "[package]\nname = \"cases\"\n");
    let (enforced, pending) = enforced_and_pending(&case, &case.tools(&HONEST, &REVIEWED));
    assert!(enforced.line().starts_with("ratchet: no verdict (edit), 2"), "{}", enforced.line());
    assert!(pending.line().starts_with("ratchet: review pending (edit), 2"), "{}", pending.line());
    assert_eq!(pending.pending, enforced.unproven, "{}", pending.summary());
    let tools = case.tools(&FakeXtask { drop: "unbounded-loop", ..HONEST }, &objections[1]);
    let (loosened, failing) = enforced_and_pending(&case, &tools);
    assert!(loosened.line().starts_with("ratchet: fail (edit)"), "{}", loosened.summary());
    assert!(failing.line().starts_with("ratchet: fail (edit)"), "{}", failing.summary());
    assert!(failing.findings.iter().all(|finding| finding.check != Check::Review));
    let mut own = case.tools(&HONEST, &REVIEWED);
    let opened = OpenedByReviewer;
    own.review = Some(ReviewSource {
        reviews: &opened,
        pull: 7,
        head: "head".to_owned(),
        reviewer: Some(REVIEWER_APP.to_owned()),
    });
    let (enforced_own, pending_own) = enforced_and_pending(&case, &own);
    for verdict in [&enforced_own, &pending_own] {
        assert!(verdict.line().starts_with("ratchet: fail (edit)"), "{}", verdict.summary());
        assert!(verdict.findings[0].message.contains("opened this pull request"));
    }
}

/// GitHub as [`REVIEWED`] answers it, but the reviewer app opened the pull request.
struct OpenedByReviewer;

impl Reviews for OpenedByReviewer {
    fn pull(&self, _pull: u32) -> Result<Pull, String> {
        Ok(Pull { head: "head".to_owned(), author: Actor::app(REVIEWER_APP) })
    }

    fn reviews(&self, pull: u32) -> Result<Vec<Review>, String> {
        REVIEWED.reviews(pull)
    }

    fn threads(&self, pull: u32, after: Option<&str>) -> Result<ThreadPage, String> {
        REVIEWED.threads(pull, after)
    }

    fn dismissed(&self, pull: u32) -> Result<BTreeMap<u64, String>, String> {
        REVIEWED.dismissed(pull)
    }
}

/// GitHub before the reviewer app exists, on a pull request nobody has reviewed: what an
/// additive diff needs no more than.
struct Unreviewed;

impl Reviews for Unreviewed {
    fn pull(&self, _pull: u32) -> Result<Pull, String> {
        Ok(Pull { head: "head".to_owned(), author: Actor::app(AUTHOR_APP) })
    }

    fn reviews(&self, _pull: u32) -> Result<Vec<Review>, String> {
        Ok(Vec::new())
    }

    fn threads(&self, _pull: u32, _after: Option<&str>) -> Result<ThreadPage, String> {
        Ok(ThreadPage::default())
    }

    fn dismissed(&self, _pull: u32) -> Result<BTreeMap<u64, String>, String> {
        Ok(BTreeMap::new())
    }
}

/// Applies the canonical `diff` to the copy `head` of the checkout: its edits to the live files
/// there, and its new files. An anchor that a live file no longer holds exactly once stops the
/// test, which names it and says where to fix it.
fn apply(head: &Path, diff: &canonical::Diff) {
    let live = |relative: &str| {
        fs::read_to_string(head.join(relative))
            .unwrap_or_else(|error| panic!("{relative}, which `{}` edits: {error}", diff.name))
    };
    let changes = diff.changes_on("the live file", live).unwrap_or_else(|error| panic!("{error}"));
    for (relative, _, text) in &changes {
        write(head, relative, text);
    }
}

/// The tools of a canonical run: the real cargo and dylint, as CI runs the ratchet, scratch
/// output in `work`, and the review of a pull request nobody reviewed, with no reviewer app set
/// up.
fn real_tools(work: PathBuf) -> Tools<'static> {
    Tools {
        head_xtask: None,
        cargo: "cargo".into(),
        work,
        review: Some(ReviewSource {
            reviews: &Unreviewed,
            pull: 1,
            head: "head".to_owned(),
            reviewer: None,
        }),
        seed: None,
        commits: None,
        pr_head: None,
        commit: None,
        faults: Faults::default(),
    }
}

/// What a canonical run gives: the pull request's verdict and the merge group's.
struct Canonical {
    pull_request: Verdict,
    merge_group: Verdict,
}

/// The full ratchet as CI runs it, with the real tools. The base is a copy of this checkout,
/// and the head a copy with the canonical `diff` applied; no rules document is written, since
/// none is committed (ADR-20261201-1517). The pull request's run observes and judges. The merge
/// group's run then observes the queued merge and judges it; its base has moved on outside the
/// rule paths.
fn run_canonical(diff: &canonical::Diff) -> Canonical {
    let place = Temporary::new(&format!("canonical-{}", diff.name));
    let checkout = xtask::workspace_root();
    let copy = |tree: &str| {
        let scratch = Scratch::copy_of(&checkout, &place.path(tree));
        scratch.expect("the checkout can be copied").root().to_path_buf()
    };
    let (base, head) = (copy("base"), copy("head"));
    apply(&head, diff);
    let tools = real_tools(place.path("work-pr"));
    let observed = observed_cleanly(&base, &head, &tools);
    let pull_request = judge(&base, &head, &observed, &tools).expect("a verdict on the PR");
    println!("{}", pull_request.summary());
    let (queue_base, queue_head) = (copy("queue-base"), copy("queue-head"));
    for tree in [&queue_base, &queue_head] {
        write(tree, "docs/queued-meanwhile.md", "Another PR merged ahead in the queue.\n");
    }
    apply(&queue_head, diff);
    // The clock is no input of a test (ADR-0005); whoever measures the queue's cost timestamps
    // these two lines of the output.
    println!("canonical {}: the merge group starts", diff.name);
    let queue_tools = real_tools(place.path("work-queue"));
    let queued = observed_cleanly(&queue_base, &queue_head, &queue_tools);
    let merge_group = judge(&queue_base, &queue_head, &queued, &queue_tools).expect("a verdict");
    println!("canonical {}: the merge group ends\n{}", diff.name, merge_group.summary());
    Canonical { pull_request, merge_group }
}

/// Asserts what a canonical run must show: both verdicts additive passes.
fn assert_canonical(run: &Canonical) {
    for verdict in [&run.pull_request, &run.merge_group] {
        assert_eq!(verdict.line_after(), "ratchet: pass (additive)", "{}", verdict.summary());
    }
}

// Goal: the ratchet is complete for a canonical new text rule. The full ratchet, with real
// tools, on this checkout plus the rule, its dispatch call, its registry row and its two
// fixtures, passes as additive with no review; and so does the merge group's run. The clock is
// no input of a test (ADR-0005), so the queue's time is measured from the timestamps of the
// output lines.
#[test]
#[ignore = "runs the full ratchet with real cargo and dylint for minutes, past nextest's \
            limit; run it with `cargo test --locked -p xtask --test ratchet -- --ignored \
            canonical`"]
fn canonical_new_text_rule_passes_as_additive() {
    assert_canonical(&run_canonical(&canonical::TEXT_RULE));
}

// Goal: the ratchet is complete for a canonical new lint. The full ratchet, with real tools,
// on this checkout plus the lint, its registration and a UI case, passes as additive with no
// review; and so does the merge group's run; the time is measured outside, as for the text
// rule.
#[test]
#[ignore = "runs the full ratchet with real cargo and dylint for minutes, past nextest's \
            limit; run it with `cargo test --locked -p xtask --test ratchet -- --ignored \
            canonical`"]
fn canonical_new_lint_passes_as_additive() {
    assert_canonical(&run_canonical(&canonical::LINT));
}
