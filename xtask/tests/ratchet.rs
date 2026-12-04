//! The ratchet (ADR-0022) against fake heads: trees that loosen a rule in one way each, run
//! through stand-ins for the head's xtask and for cargo.
//!
//! The base is a small nami tree with real tidy fixtures, the real rule registry, a CODEOWNERS
//! and one fake lint. Its tidy is the code under test, as in CI. A head's xtask is the real one
//! behind a filter that drops some of what it reports, which is what a loosened rule looks like
//! from outside. cargo is a script whose "lint library" is a list of `line:column` places in
//! `lints/src/fake-lint.txt`, and whose mutation testing reads `fake-mutants.txt`.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, process};

use xtask::ratchet;
use xtask::ratchet::observations::Observations;
use xtask::ratchet::review::{
    AUTHOR_APP, Actor, Pull, REVIEWER_APP, Review, Reviews, Thread, ThreadPage,
};
use xtask::ratchet::tree::Scratch;
use xtask::ratchet::{
    Check, Faults, Finding, Reason, ReviewSource, STEPS, Step, Tools, Verdict, canonical, carry,
    check, check_all, judge, judge_all, judge_unobserved, observe, scope, settled, tree,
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
/// - `cargo mutants --list` lists the lines of `<dir>/src/fake-mutants.txt`, or by default one
///   mutant on the first added line of each hunk of the diff, with each line's path colored and a
///   last line of a reset escape only, while `CARGO_TERM_COLOR` is `always` or, as from a tool that
///   ignores that variable, `FAKE_LIST_COLOR` is; a run writes `outcomes.json`, with each mutant's
///   place, and `missed.txt` from `<dir>/src/fake-missed.txt`, and leaves `missed.txt` out while
///   `<dir>/src/no-missed-file` exists. The mutants listed in `<dir>/src/fake-timeout.txt` time
///   out: they are counted and written to `timeout.txt`, and the run exits 3, missed mutants or
///   not, as cargo-mutants 27.1.0 does. The mutants listed in `<dir>/src/fake-unviable.txt` do not
///   build: they are counted as unviable, neither caught nor missed.
/// - `cargo metadata --locked ...`, run in `<tree>/lints`, passes, or fails as cargo does on a
///   stale lock while `<tree>/lints/stale-lock` exists. Without `--locked`, or with a
///   `--manifest-path` other than `<tree>/lints/Cargo.toml`, it is unexpected.
/// - `cargo dylint --path <tree>/lints ...` "lints" every `.rs` file of the package it runs in and
///   of its `tests/`, reporting each `line:column` of `<tree>/lints/src/fake-lint.txt` as JSON.
/// - `cargo dylint --all -- --workspace ...`, which the head's `xtask dylint` runs, reports them in
///   human form on the examples, benchmarks and integration tests of the crates of the workspace it
///   runs in, in color while `CARGO_TERM_COLOR` is `always`, as rustc 1.100 colors them. As `cargo
///   check --all-targets` compiles an example without `--test`, it reports nothing in an example
///   from its first `#[test]` line on; a benchmark and an integration test are compiled with
///   `--test`. While `lints/src/no-tests` exists, it skips the integration tests, as a head whose
///   `xtask dylint` narrows `--all-targets` to `--lib --bins --examples --benches` does.
/// - Both exit 101 if they reported something and 0 if not, or 0 whatever they reported while
///   `lints/src/exit-zero` exists.
/// - `cargo nextest ...` and `cargo test ...`, the null mutant's test runs, pass unless the tree
///   they run in has a `fake-pins.txt` of `path size` lines and a file there is not of its size: a
///   test that pins the source text.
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
if [ "$1" = mutants ]; then
    list=no
    while [ $# -gt 0 ]; do
        case "$1" in
            --output) output="$2"; shift ;;
            --dir) dir="$2"; shift ;;
            --in-diff) diff="$2"; shift ;;
            --list) list=yes ;;
        esac
        shift
    done
    listing=$(mktemp)
    awk '/^\+\+\+ /{file=substr($0,7); next} /^--- /{next}
        /^@@/{split($3,a,","); line=substr(a[1],2)+0; first=1; next}
        /^\+/{if (first) print file ":" line ":1: fake"; first=0; line++; next}
        /^ /{line++}' "$diff" > "$listing"
    [ -e "$dir/src/fake-mutants.txt" ] && cp "$dir/src/fake-mutants.txt" "$listing"
    if [ "$list" = yes ]; then
        if [ "$CARGO_TERM_COLOR" = always ] || [ "$FAKE_LIST_COLOR" = always ]; then
            esc=$(printf '\033')
            sed "s/^\([^:]*\)/$esc[2m\1$esc[0m/" "$listing"
            printf '%s[0m' "$esc"
        else
            cat "$listing"
        fi
        rm "$listing"
        exit 0
    fi
    total=$(grep -c . "$listing")
    missed=0
    [ -s "$dir/src/fake-missed.txt" ] && missed=$(grep -c . "$dir/src/fake-missed.txt")
    timeouts=0
    [ -s "$dir/src/fake-timeout.txt" ] && timeouts=$(grep -c . "$dir/src/fake-timeout.txt")
    unviable=0
    [ -s "$dir/src/fake-unviable.txt" ] && unviable=$(grep -c . "$dir/src/fake-unviable.txt")
    mkdir -p "$output/mutants.out"
    entries=""
    while IFS= read -r mutant; do
        [ -n "$mutant" ] || continue
        file=${mutant%%:*}; rest=${mutant#*:}; line=${rest%%:*}
        summary=CaughtMutant
        grep -qxF "$mutant" "$dir/src/fake-missed.txt" 2> /dev/null && summary=MissedMutant
        grep -qxF "$mutant" "$dir/src/fake-timeout.txt" 2> /dev/null && summary=Timeout
        grep -qxF "$mutant" "$dir/src/fake-unviable.txt" 2> /dev/null && summary=Unviable
        span="{\"start\":{\"line\":$line,\"column\":1},\"end\":{\"line\":$line,\"column\":2}}"
        scenario="{\"Mutant\":{\"file\":\"$file\",\"span\":$span}}"
        entry="{\"scenario\":$scenario,\"summary\":\"$summary\"}"
        entries="${entries:+$entries,}$entry"
    done < "$listing"
    rm "$listing"
    counts='{"outcomes":[%s],"total_mutants":%s,"missed":%s,"caught":%s,"timeout":%s,"unviable":%s}'
    out="$output/mutants.out"
    caught=$((total - missed - timeouts - unviable))
    printf "$counts" "$entries" "$total" "$missed" "$caught" "$timeouts" "$unviable" \
        > "$out/outcomes.json"
    if [ ! -e "$dir/src/no-missed-file" ]; then
        : > "$out/missed.txt"
        [ -e "$dir/src/fake-missed.txt" ] && cp "$dir/src/fake-missed.txt" "$out/missed.txt"
    fi
    [ -e "$dir/src/fake-timeout.txt" ] && cp "$dir/src/fake-timeout.txt" "$out/timeout.txt"
    # cargo-mutants 27.1.0, `LabOutcome::exit_code` in src/outcome.rs: a timeout wins.
    [ "$timeouts" -gt 0 ] && exit 3
    [ "$missed" -gt 0 ] && exit 2
    exit 0
fi
if [ "$1" = nextest ] || [ "$1" = test ]; then
    if [ -e fake-pins.txt ]; then
        while read -r file size; do
            if [ "$(wc -c < "$file")" -ne "$size" ]; then
                echo "test failed: $file is not $size bytes" >&2
                exit 101
            fi
        done < fake-pins.txt
    fi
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
    message='"reason":"compiler-message","message":{"code":{"code":"nami_fake"},"level":"error"'
    for file in *.rs tests/*.rs; do
        [ -e "$file" ] || continue
        while IFS=: read -r line column; do
            span="\"is_primary\":true,\"file_name\":\"$file\""
            span="$span,\"line_start\":$line,\"column_start\":$column"
            echo "{$message,\"spans\":[{$span}]}}"
        done < "$3/src/fake-lint.txt"
    done
    [ -e "$3/src/exit-zero" ] && exit 0
    [ -s "$3/src/fake-lint.txt" ] && exit 101
    exit 0
fi
header='error: a fake lint'
arrow='-->'
if [ "$CARGO_TERM_COLOR" = always ]; then
    header=$(printf '\033[1m\033[91merror\033[0m\033[1m: a fake lint\033[0m')
    arrow=$(printf '\033[1m\033[94m-->\033[0m')
fi
tests=crates/*/tests/*.rs
[ -e lints/src/no-tests ] && tests=
reported=no
for file in crates/*/examples/*.rs crates/*/benches/*.rs $tests; do
    [ -e "$file" ] || continue
    # An example is compiled without `--test`: from its first `#[test]` on, nothing is linted.
    first_test=$(grep -n -m 1 -F '#[test]' "$file" | cut -d: -f1)
    case "$file" in */benches/*|*/tests/*) first_test= ;; esac
    while IFS=: read -r line column; do
        [ -n "$first_test" ] && [ "$line" -ge "$first_test" ] && continue
        printf '%s\n  %s %s:%s:%s\n\n' "$header" "$arrow" "$file" "$line" "$column" >&2
        reported=yes
    done < lints/src/fake-lint.txt
done
[ -e lints/src/exit-zero ] && exit 0
[ "$reported" = yes ] && exit 101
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

fn executable(path: &Path, text: &str) -> PathBuf {
    fs::write(path, text).expect("writable");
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
        "line-length.fires",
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
            mutants: true,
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
            carried: None,
            prior: None,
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

// Goal: a head whose tidy no longer reports a rule on the base's firing fixture fails, in the
// corpus and end to end, at every placement, including those drawn from the head tree.
#[test]
fn a_loosened_tidy_rule_fails() {
    let case = Case::new("loosened");
    let verdict = case.run("error\\[unbounded-loop\\]", "any");
    let checks: Vec<Check> = found(&verdict).into_iter().map(|(check, _)| check).collect();
    assert!(checks.contains(&Check::TidyCorpus) && checks.contains(&Check::EndToEnd), "{checks:?}");
    let fixture = "xtask/fixtures/tidy/unbounded-loop.fires.fixture:";
    assert!(verdict.findings.iter().all(|finding| finding.place.starts_with(fixture)));
    let drawn = verdict.findings.iter().any(|finding| !finding.message.contains("example.rs"));
    assert!(drawn, "a placement drawn from the tree: {}", verdict.summary());
    assert!(verdict.line().starts_with("ratchet: fail"));
}

// Goal: an edit to existing rule code, here a changed literal in a function of `text.rs`, is
// "no verdict (edit)" while the reviewer app has only commented, whatever mutation testing
// shows; the summary lists the edit and both verdict lines name the class. The reviewer app's
// approval of the head settles it, and stands in for a hunk without a mutant of its own; so
// does a code owner's approval. A hunk without a mutant is still unproven without them,
// though another hunk of the same workspace has one. With mutation testing off, the app's
// approval still settles the edit, and its note counts no hunk, since none was checked.
#[test]
fn an_edit_needs_the_reviewer_app_s_approval() {
    let case = Case::new("edit");
    let text = "xtask/src/tidy/text.rs";
    write(&case.base(), text, &real(text));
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
    write(&case.head(), text, &replaced(&real(text), message, reworded));
    let line = real(text).lines().position(|line| line.contains(message)).unwrap() + 1;
    let checked = check(&case.base(), &case.head(), &case.tools(&HONEST, &REVIEWED));
    let commented = checked.unwrap();
    assert_eq!(commented.unproven.len(), 1, "{}", commented.summary());
    let edit = "edit to existing rule code needs the reviewer app's approval or a code owner's";
    assert!(commented.unproven[0].starts_with(edit), "{}", commented.summary());
    assert!(commented.line().starts_with("ratchet: no verdict (edit), 1"), "{}", commented.line());
    let shown = commented.summary();
    assert!(shown.contains("- Class: edit (1 change(s)") && shown.contains("- **Edit:** "));
    assert!(shown.contains("after ADR-0022 (rule paths unowned): `ratchet: no verdict (edit)"));
    write(&case.head(), "src/fake-mutants.txt", "xtask/src/tidy/text.rs:1:1: elsewhere\n");
    write(&case.base(), "src/fake-mutants.txt", "xtask/src/tidy/text.rs:1:1: elsewhere\n");
    let uncovered = format!("text.rs:{line} contains no mutant");
    let tools = case.tools(&HONEST, &REVIEWED);
    let verdict = check(&case.base(), &case.head(), &tools).unwrap();
    assert!(verdict.unproven.iter().any(|what| what.contains(&uncovered)), "{}", verdict.summary());
    let per_hunk = verdict.unproven.iter().all(|what| !what.contains("yields no mutant"));
    assert!(per_hunk, "a workspace with a mutant is judged per hunk: {}", verdict.summary());
    let judged = check(&case.base(), &case.head(), &case.tools(&HONEST, &APPROVED));
    let approved = judged.unwrap();
    assert!(approved.unproven.is_empty(), "{}", approved.summary());
    assert_eq!(approved.line(), "ratchet: pass (edit)");
    assert!(approved.notes.iter().any(|note| note.contains("stands in for the 1 hunk(s)")));
    // With mutation testing off, as in CI (ADR-20261204-2002), no hunk is checked, and the note
    // counts none.
    let mut no_mutants = case.tools(&HONEST, &APPROVED);
    no_mutants.mutants = false;
    let unchecked = check(&case.base(), &case.head(), &no_mutants).unwrap();
    assert_eq!(unchecked.line(), "ratchet: pass (edit)", "{}", unchecked.summary());
    let edit_note = unchecked.notes.iter().find(|note| note.starts_with("An edit")).unwrap();
    assert!(edit_note.contains("no hunk was checked"), "{edit_note}");
    assert!(!edit_note.contains(char::is_numeric), "no count: {edit_note}");
    let owner = FakeReviews { approval: Some(("owner", "head")), ..REVIEWED };
    let owned = check(&case.base(), &case.head(), &case.tools(&HONEST, &owner));
    assert_eq!(owned.unwrap().line(), "ratchet: pass (edit)", "a code owner's approval");
}

// Goal: a data-only change that the rule-set check covers passes without a mutant: a new rule
// with its ban row in the registry. Beside it, a code hunk without a mutant is unproven.
#[test]
fn a_pure_new_ban_row_passes_without_mutants() {
    let case = Case::new("data-only");
    let registry = "xtask/src/tidy/registry.rs";
    let rule = "    Rule {\n        id: \"adr-index\",";
    let new_rule = "    Rule {\n        id: \"a-new-ban\",\n        kind: \
                    RuleKind::Source,\n        summary: \"A new ban.\",\n        reference: \
                    \"ADR-0000\",\n    },\n";
    let ban = "pub const PATH_BANS: &[PathBan] = &[PathBan {";
    let new_ban = "pub const PATH_BANS: &[PathBan] = &[PathBan {\n    id: \"a-new-ban\",\n    \
                   segment: \"banned_crate\",\n    allowed: &[],\n    scope: \
                   BanScope::Everywhere,\n    message: \"a new ban\",\n}, PathBan {";
    let edited =
        replaced(&replaced(&real(registry), rule, &format!("{new_rule}{rule}")), ban, new_ban);
    write(&case.head(), registry, &edited);
    for tree in [case.base(), case.head()] {
        write(&tree, "src/fake-mutants.txt", "");
    }
    let outcome = case.run(NOTHING, "any");
    assert!(outcome.checks.contains(&Check::Mutants), "{}", outcome.summary());
    assert!(
        outcome.notes.iter().any(|note| note == "Mutants in xtask: 0, missed: 0."),
        "{:?}",
        outcome.notes
    );
    assert!(outcome.findings.is_empty() && outcome.unproven.is_empty(), "{}", outcome.summary());
    assert!(outcome.line().starts_with("ratchet: pass"), "{}", outcome.summary());
    write(&case.head(), "xtask/src/tidy/text.rs", "fn rule() -> bool { true }\n");
    let mixed = case.run(NOTHING, "any");
    assert_eq!(mixed.unproven.len(), 1, "{}", mixed.summary());
    let what = &mixed.unproven[0];
    assert!(what.contains("yields no mutant") && what.contains("text.rs:1 contains"), "{what}");
    assert!(mixed.line().starts_with("ratchet: no verdict"), "{}", mixed.summary());
}

// Goal: a registry change counts as covered by the data checks only field by field: a
// reworded ban message passes without a mutant, and a changed `mechanism` of a planned row,
// which no data check compares and which is more than documentation, is unproven.
#[test]
fn a_registry_change_is_covered_only_in_the_fields_the_checks_read() {
    let case = Case::new("row-fields");
    let registry = "xtask/src/tidy/registry.rs";
    for tree in [case.base(), case.head()] {
        write(&tree, "src/fake-mutants.txt", "");
    }
    let reworded = replaced(&real(registry), "direct use of `libm`;", "a direct use of `libm`;");
    write(&case.head(), registry, &reworded);
    let message = case.run(NOTHING, "any");
    assert!(message.findings.is_empty() && message.unproven.is_empty(), "{}", message.summary());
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
    assert!(
        !checks.is_empty() && checks.iter().all(|check| *check == Check::EndToEnd),
        "{checks:?}"
    );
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
    let removed = replaced(&excepted, "id: \"line-length\"", "id: \"line-length-v2\"");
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
// owns every guardrail path, is exactly the verdict under the flipped CODEOWNERS, for an
// unproven change (no mutant) and for a proven one; and today's verdict differs where the
// owner's review stands in.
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
    write(&case.head(), "xtask/src/tidy/text.rs", "fn rule() -> bool { true }\n");
    for mutants in ["xtask/src/tidy/text.rs:1:1: fake\n", ""] {
        write(&case.head(), "src/fake-mutants.txt", mutants);
        write(&case.base(), "src/fake-mutants.txt", mutants);
        let shadow = run(today);
        let after = run(&flipped);
        assert!(shadow.owner_reviews && !after.owner_reviews, "{}", after.summary());
        assert_eq!(shadow.line_after(), after.line(), "{}", after.summary());
        assert_eq!(after.line_after(), after.line(), "the flip is idempotent");
    }
    assert!(run(today).line().starts_with("ratchet: pass"), "the owner reviews today");
    assert!(run(&flipped).line().starts_with("ratchet: no verdict"), "no mutant, no owner");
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
    assert!(mixed.checks.contains(&Check::LintCorpus) && mixed.findings.is_empty());
}

// Goal: mutation testing sees the changed Rust sources of the rule paths only, per workspace,
// as a diff whose paths are relative to that workspace; a missed mutant is a finding, and the
// summary counts the mutants.
#[test]
fn mutants_see_the_rule_path_diff_per_workspace() {
    let case = Case::new("diff");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    write(&case.head(), "lints/src/notes.md", "Not Rust.\n");
    let declaration = fs::read_to_string(case.head().join("lints/src/lib.rs")).unwrap();
    write(&case.head(), "lints/src/lib.rs", &format!("{declaration}// A comment.\n"));
    write(&case.head(), "xtask/src/tidy/text.rs", "fn rule() {}\n");
    write(
        &case.head(),
        "lints/src/fake-missed.txt",
        "src/extra.rs:1:22: replace extra -> bool with false\n",
    );
    let verdict = case.run(NOTHING, "any");
    assert_eq!(found(&verdict), vec![(Check::Mutants, "lints/src/extra.rs:1:22".to_owned())]);
    assert!(
        verdict.notes.iter().any(|note| note == "Mutants in lints: 2, missed: 1."),
        "{:?}",
        verdict.notes
    );
    let lints = fs::read_to_string(case.place.path("work/mutants-lints.diff")).unwrap();
    assert!(lints.contains("--- /dev/null\n+++ b/src/extra.rs\n"), "{lints}");
    assert!(lints.contains("--- a/src/lib.rs\n+++ b/src/lib.rs\n"), "{lints}");
    assert!(lints.contains("+// A comment.") && !lints.contains("notes.md"), "{lints}");
    let xtask = fs::read_to_string(case.place.path("work/mutants-xtask.diff")).unwrap();
    assert!(xtask.starts_with("diff --git a/xtask/src/tidy/text.rs"), "{xtask}");
}

// Goal: mutation results are read strictly: a missing `missed.txt` is no verdict, and a change
// that yields no mutant is unproven, unless the code owner reviews the PR anyway.
#[test]
fn mutation_results_are_read_strictly() {
    let case = Case::new("strict-mutants");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    write(&case.head(), "lints/src/no-missed-file", "");
    let tools = case.tools(&HONEST, &REVIEWED);
    let error = check(&case.base(), &case.head(), &tools).expect_err("no missed.txt");
    assert!(error.contains("left no missed.txt"), "{error}");
    fs::remove_file(case.head().join("lints/src/no-missed-file")).unwrap();
    write(&case.head(), "lints/src/fake-mutants.txt", "");
    let none = check(&case.base(), &case.head(), &tools).unwrap();
    assert!(none.unproven[0].contains("yields no mutant"), "{}", none.summary());
    assert!(none.line().starts_with("ratchet: no verdict"));
    write(&case.head(), "xtask/expect-budget.txt", "1\n");
    let owned = check(&case.base(), &case.head(), &tools).unwrap();
    assert!(owned.owner_reviews && owned.unproven.is_empty(), "{}", owned.summary());
}

// Goal: a mutant that does not build is neither caught nor missed, so a run whose only mutant
// is unviable proves no more than a run without one: the change it made is unproven and named,
// never covered. The same mutant caught covers it.
#[test]
fn an_unviable_mutant_covers_nothing() {
    let case = Case::new("unviable");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> Extra { Extra }\n");
    declare_module(&case.head(), "extra");
    let mutant = "src/extra.rs:1:1: replace extra -> Extra with Default::default()\n";
    write(&case.head(), "lints/src/fake-mutants.txt", mutant);
    write(&case.head(), "lints/src/fake-unviable.txt", mutant);
    let tools = case.tools(&HONEST, &REVIEWED);
    let unviable = check(&case.base(), &case.head(), &tools).unwrap();
    let counted = unviable.notes.iter().any(|note| note == "Mutants in lints: 1, missed: 0.");
    assert!(counted, "{:?}", unviable.notes);
    assert_eq!(unviable.unproven.len(), 1, "{}", unviable.summary());
    let what = &unviable.unproven[0];
    assert!(what.contains("in lints yields only unviable mutants (1)"), "{what}");
    assert!(what.contains("lints/src/extra.rs:1 contains no mutant"), "{what}");
    assert!(unviable.line().starts_with("ratchet: no verdict"), "{}", unviable.line());
    write(&case.head(), "lints/src/fake-unviable.txt", "");
    let caught = check(&case.base(), &case.head(), &tools).unwrap();
    assert!(caught.unproven.is_empty(), "{}", caught.summary());
}

// Goal: in a merge group, the judge of an observation without mutants reads the PR's carried
// mutation evidence. The identical rule-path diff passes with a note; carried evidence without
// a mutation run, of another head tree, or of another rule-path diff gives no verdict, and
// refused evidence is not judged. Without mutation testing, the carried evidence is not read at
// all.
#[test]
fn a_merge_group_carries_the_pr_s_mutation_evidence() {
    let case = Case::new("carried");
    let text = "xtask/src/tidy/text.rs";
    write(&case.head(), text, "fn rule() -> bool {\n    true\n}\n");
    let tools = case.tools(&HONEST, &REVIEWED);
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let carried = case.place.path("carried");
    for (tree, from) in [("base", case.base()), ("head", case.head())] {
        let _copy = Scratch::copy_of(&from, &carried.join(tree)).expect("copied");
    }
    let keep = |observations: &Observations| {
        fs::write(carried.join(carry::OBSERVATIONS), observations.to_json()).expect("writable");
    };
    keep(&observed);
    let mut queue = case.tools(&HONEST, &REVIEWED);
    queue.mutants = false;
    let queued = observed_cleanly(&case.base(), &case.head(), &queue);
    assert!(queued.runs.iter().all(|run| run.mode != "mutants"), "the queue observes no mutants");
    let judged = || {
        let mut with = case.tools(&HONEST, &REVIEWED);
        with.carried = Some(carry::Carried::read(&carried));
        judge(&case.base(), &case.head(), &queued, &with)
    };
    let verdict = judged().unwrap();
    assert_eq!(verdict.line(), "ratchet: pass (additive)", "{}", verdict.summary());
    assert!(
        verdict.notes.iter().any(|note| note.contains("carried over")),
        "{}",
        verdict.summary()
    );
    let mut stripped = observed.clone();
    stripped.runs.retain(|run| run.mode != "mutants");
    keep(&stripped);
    assert!(judged().unwrap_err().contains("no mutation run of xtask"), "no mutation run");
    keep(&observed);
    write(&carried.join("head"), "docs/later.md", "Written after the observation.\n");
    assert!(judged().unwrap_err().contains("another head tree"), "a mismatched fingerprint");
    write(&carried.join("head"), text, "fn rule() -> bool {\n    false\n}\n");
    let mut other = observed.clone();
    other.head = tree::fingerprint(&carried.join("head")).expect("readable").0;
    keep(&other);
    assert!(judged().unwrap_err().contains("another rule-path diff"), "another diff");
    // Rule text that was not mutation-tested in this form never merges on an approval: the PR
    // is rebased and pushed (the maintainer's priority).
    let mut approved = case.tools(&HONEST, &OWNER_APPROVED);
    approved.carried = Some(carry::Carried::read(&carried));
    let unsettled = judge_all(&case.base(), &case.head(), &queued, &approved);
    let reason = settled(&case.base(), &approved, unsettled).unwrap_err();
    assert!(reason.contains("another rule-path diff") && reason.contains("No approval"));
    let mut refused = case.tools(&HONEST, &REVIEWED);
    refused.carried = Some(carry::Carried::read(&carried));
    let unused = judge_all(&case.base(), &case.head(), &queued, &refused);
    assert!(!unused.checks.contains(&Check::Mutants), "refused evidence is not judged");
    refused.mutants = false;
    refused.carried = Some(Err("unreadable".to_owned()));
    let skipped = judge_all(&case.base(), &case.head(), &queued, &refused);
    assert!(skipped.failed.is_empty(), "no carried evidence is read without mutation testing");
}

// Goal: with mutation testing off (`--no-mutants`), as CI runs the ratchet, it is no part of
// the verdict (ADR-20261204-2002): a rule-path change that yields no mutant, unproven with
// mutation testing on, passes as additive, with a note that mutation testing is off, and the
// mutation steps run nothing.
#[test]
fn mutation_testing_off_is_no_missing_evidence() {
    let case = Case::new("mutants-off");
    write(&case.head(), "xtask/src/tidy/text.rs", "fn rule() -> bool {\n    true\n}\n");
    for tree in [case.base(), case.head()] {
        write(&tree, "src/fake-mutants.txt", "");
    }
    let checked = check_all(&case.base(), &case.head(), &case.tools(&HONEST, &REVIEWED));
    assert!(
        checked.unproven.iter().any(|what| what.contains("yields no mutant")),
        "{}",
        checked.summary()
    );
    let diff = case.place.path("work/mutants-xtask.diff");
    fs::remove_file(&diff).expect("cargo-mutants ran with mutation testing on");
    let mut tools = case.tools(&HONEST, &REVIEWED);
    tools.mutants = false;
    let off = check(&case.base(), &case.head(), &tools).expect("a verdict");
    assert_eq!(off.line(), "ratchet: pass (additive)", "{}", off.summary());
    assert!(!off.checks.contains(&Check::Mutants), "{}", off.summary());
    let noted = off.notes.iter().any(|note| note.starts_with("Mutation testing is off"));
    assert!(noted, "{}", off.summary());
    assert!(!diff.exists(), "cargo-mutants did not run");
}

// Goal: an observation given the previous one takes its mutation and null-mutant runs when the
// workspace's inputs and diff are the same, and runs no mutant (ADR-20261204-1241), and the
// judge passes with a note. xtask's inputs are the whole tree, so a new document runs them
// again. A reused run judged against trees whose key differs is no verdict, the null run too.
#[test]
fn a_new_head_reuses_the_outcomes_of_the_same_inputs() {
    let case = Case::new("reused");
    let text = "xtask/src/tidy/text.rs";
    write(&case.head(), text, "fn rule() -> bool {\n    true\n}\n");
    let mut tools = case.tools(&HONEST, &REVIEWED);
    let first = observed_cleanly(&case.base(), &case.head(), &tools);
    let run_file = |observed: &Observations, mode: &str, file: &str| {
        let run = observed.runs.iter().find(|run| run.subject == "xtask" && run.mode == mode);
        run.expect("the workspace's run").files.get(file).cloned().flatten()
    };
    let key = run_file(&first, "mutants", "key").expect("a fresh run records its key");
    assert_eq!(
        run_file(&first, "null", "key").as_deref(),
        Some(key.as_str()),
        "so does its null run"
    );
    assert_eq!(run_file(&first, "mutants", "reused"), None, "a fresh run");
    let diff = case.place.path("work/mutants-xtask.diff");
    fs::remove_file(&diff).expect("the first run wrote its diff");
    tools.prior = Some(first.clone());
    let second = observed_cleanly(&case.base(), &case.head(), &tools);
    assert!(!diff.exists(), "cargo-mutants did not run");
    assert_eq!(run_file(&second, "mutants", "reused").as_deref(), Some(" "), "commit and head");
    assert_eq!(run_file(&second, "null", "key").as_deref(), Some(key.as_str()), "the null run too");
    let verdict = judge(&case.base(), &case.head(), &second, &tools).expect("a verdict");
    assert!(verdict.line().starts_with("ratchet: pass (additive)"), "{}", verdict.summary());
    let reused = verdict.notes.iter().any(|note| note.contains("reuses the outcomes"));
    assert!(reused, "{}", verdict.summary());
    let mut mixed = second.clone();
    let zeros = "0".repeat(64);
    let other = format!("outcome-key-1 xtask inputs {zeros} diff {zeros}");
    for run in mixed.runs.iter_mut().filter(|run| run.mode == "null") {
        let _replaced = run.files.insert("key".to_owned(), Some(other.clone()));
    }
    let null = judge(&case.base(), &case.head(), &mixed, &tools).expect_err("another null key");
    assert!(null.contains("the null run of xtask reuses") && null.contains("other inputs"));
    write(&case.head(), "docs/later.md", "A document, which some xtask tests read.\n");
    let mut moved = second.clone();
    moved.head = tree::fingerprint(&case.head()).expect("readable").0;
    let error = judge(&case.base(), &case.head(), &moved, &tools).expect_err("other inputs");
    assert!(error.contains("tested on other inputs"), "{error}");
    let third = observed_cleanly(&case.base(), &case.head(), &tools);
    assert!(diff.exists(), "cargo-mutants ran again");
    assert_eq!(run_file(&third, "mutants", "reused"), None, "a fresh run");
    assert_ne!(run_file(&third, "mutants", "key"), Some(key), "under another key");
}

// Goal: a new test that pins its file through an existing helper (`read_optional`), which names
// nothing the class refuses, is additive, but the null mutant shows that a test depends on the
// file's source text, so the mutant evidence proves nothing and the diff gets no verdict, which
// no approval settles. Without the pin, the same diff passes.
#[test]
fn a_test_that_pins_its_file_gives_no_verdict() {
    let case = Case::new("null-mutant");
    let text = "xtask/src/tidy/text.rs";
    let source = "fn rule() -> bool {\n    true\n}\n\n#[cfg(test)]\nmod tests {\n    // Goal: \
                  pin.\n    #[test]\n    fn pinned() {\n        let text = \
                  crate::ratchet::source::read_optional(std::path::Path::new(\"..\"), \
                  \"xtask/src/tidy/text.rs\").unwrap().unwrap();\n        \
                  assert_eq!(text.len(), 1);\n    }\n}\n";
    write(&case.head(), text, source);
    let tools = case.tools(&HONEST, &REVIEWED);
    let unpinned = check(&case.base(), &case.head(), &tools).unwrap();
    assert!(unpinned.unproven.is_empty(), "{}", unpinned.summary());
    write(&case.head(), "fake-pins.txt", &format!("{text} {}\n", source.len()));
    let pinned = check(&case.base(), &case.head(), &tools).unwrap_err();
    let expected = "null mutant: the mutant evidence of xtask proves nothing: a test depends on \
                    the source text of xtask/src/tidy/text.rs";
    assert!(pinned.contains(expected), "{pinned}");
    // Neither the reviewer app's approval of an edit nor a code owner's stands in for a failed
    // null run; the test is fixed instead.
    let fixture = "xtask/fixtures/tidy/line-length.fires.fixture";
    write(&case.head(), fixture, &format!("{}\n", real(fixture)));
    let approved = check(&case.base(), &case.head(), &case.tools(&HONEST, &APPROVED));
    assert!(approved.unwrap_err().contains(expected), "the app's approval");
    let owner = FakeReviews { approval: Some(("owner", "head")), ..APPROVED };
    let owned = case.tools(&HONEST, &owner);
    let settling = settled(&case.base(), &owned, check_all(&case.base(), &case.head(), &owned));
    let refused = settling.unwrap_err();
    assert!(refused.contains(expected) && refused.contains("No approval settles"), "{refused}");
    write(&case.head(), fixture, &real(fixture));
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    let mut dropped = observed.clone();
    dropped.runs.retain(|run| run.mode != "null");
    let error = judge(&case.base(), &case.head(), &dropped, &tools).unwrap_err();
    assert!(error.contains("no null-mutant run of xtask"), "{error}");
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
    let fixture = "xtask/fixtures/tidy/line-length.fires.fixture";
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
/// something, with the code owner's approval of the head and `reviews` as GitHub, and with
/// `carried` evidence if given.
fn settled_with_findings(
    case: &Case,
    reviews: &dyn Reviews,
    carried: Option<Result<carry::Carried, String>>,
) -> Verdict {
    let mut tools = case.tools(&FakeXtask { drop: "unbounded-loop", ..HONEST }, &OWNER_APPROVED);
    tools.review = Some(ReviewSource {
        reviews,
        pull: 7,
        head: "head".to_owned(),
        reviewer: Some(REVIEWER_APP.to_owned()),
    });
    tools.carried = carried;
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
// head, and show both the findings and what was not judged; for each late step: a mutant that
// timed out, carried evidence of another tree or that cannot be read, review threads that
// cannot be read, and a rule-path file that does not parse.
#[test]
fn findings_survive_a_late_no_verdict() {
    let case = Case::new("late");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    write(&case.head(), "lints/src/fake-timeout.txt", "src/extra.rs:1:1: fake\n");
    assert_fails_with(&settled_with_findings(&case, &OWNER_APPROVED, None), "timed out");
    fs::remove_file(case.head().join("lints/src/fake-timeout.txt")).unwrap();
    let carried = case.place.path("carried");
    for (tree, from) in [("base", case.base()), ("head", case.head())] {
        let _copy = Scratch::copy_of(&from, &carried.join(tree)).expect("copied");
    }
    let observations = Observations { head: "another tree".to_owned(), ..Observations::default() };
    fs::write(carried.join(carry::OBSERVATIONS), observations.to_json()).expect("writable");
    let evidence = carry::Carried::read(&carried);
    let mismatch = settled_with_findings(&case, &OWNER_APPROVED, Some(evidence));
    assert_fails_with(&mismatch, "another head tree");
    let unread = Some(Err("cannot read the carried evidence".to_owned()));
    assert_fails_with(&settled_with_findings(&case, &OWNER_APPROVED, unread), "carried evidence");
    let broken = BrokenThreads(OWNER_APPROVED);
    assert_fails_with(&settled_with_findings(&case, &broken, None), "502 for the review threads");
    write(&case.head(), "xtask/src/tidy/text.rs", "fn broken( {\n");
    let unparsed = settled_with_findings(&case, &OWNER_APPROVED, None);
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

// Goal: missed mutants in one workspace stay findings when another workspace's mutants time
// out.
#[test]
fn one_workspace_s_timeout_keeps_another_s_misses() {
    let case = Case::new("timeout-misses");
    write(&case.head(), "xtask/src/tidy/text.rs", "fn rule() {}\n");
    write(&case.head(), "src/fake-missed.txt", "xtask/src/tidy/text.rs:1:1: fake\n");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    write(&case.head(), "lints/src/fake-timeout.txt", "src/extra.rs:1:1: fake\n");
    let tools = case.tools(&HONEST, &OWNER_APPROVED);
    let outcome = settled(&case.base(), &tools, check_all(&case.base(), &case.head(), &tools));
    let verdict = outcome.expect("the misses are a verdict");
    assert_eq!(found(&verdict), vec![(Check::Mutants, "xtask/src/tidy/text.rs:1:1".to_owned())]);
    assert!(verdict.failed.iter().any(|why| why.contains("timed out")), "{:?}", verdict.failed);
    assert!(verdict.line().starts_with("ratchet: fail"), "{}", verdict.line());
}

/// Asserts that `verdict`, settled with the code owner's approval, fails on `finding` and
/// lists `late` among what it could not judge.
fn assert_fails_on(verdict: &Verdict, finding: (Check, &str), late: &str) {
    assert!(verdict.line().starts_with("ratchet: fail"), "{}", verdict.summary());
    let expected = (finding.0, finding.1.to_owned());
    assert!(found(verdict).contains(&expected), "{:?} in {}", expected, verdict.summary());
    assert!(verdict.failed.iter().any(|why| why.contains(late)), "{late}: {:?}", verdict.failed);
}

// Goal: two probes: with the code owner's approval, each fails and shows what it found. A
// missed mutant and a timeout in one workspace (exit 3, as cargo-mutants 27.1.0 gives it) keep
// the miss, and a miss counts though a rule-path file does not parse, so the diff cannot be
// classified. The other probes are the next two tests.
#[test]
fn the_reviewer_s_round_12_probes_fail() {
    let case = Case::new("round-12-miss-timeout");
    let two = "fn a() -> bool { true }\nfn b() -> bool { false }\n";
    write(&case.head(), "lints/src/extra.rs", two);
    declare_module(&case.head(), "extra");
    let listing = "src/extra.rs:1:1: fake\nsrc/extra.rs:2:1: fake\n";
    write(&case.head(), "lints/src/fake-mutants.txt", listing);
    write(&case.head(), "lints/src/fake-missed.txt", "src/extra.rs:1:1: fake\n");
    write(&case.head(), "lints/src/fake-timeout.txt", "src/extra.rs:2:1: fake\n");
    let approved = case.tools(&HONEST, &OWNER_APPROVED);
    let settle = |tools: &Tools<'_>| {
        let verdict = settled(&case.base(), tools, check_all(&case.base(), &case.head(), tools));
        verdict.expect("a verdict with a finding")
    };
    let both = settle(&approved);
    assert_fails_on(&both, (Check::Mutants, "lints/src/extra.rs:1:1"), "timed out");
    let undeclared = Case::new("round-12-classify");
    write(&undeclared.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&undeclared.head(), "extra");
    write(&undeclared.head(), "lints/src/fake-missed.txt", "src/extra.rs:1:1: fake\n");
    write(&undeclared.head(), "lints/src/undeclared.rs", "fn broken( {\n");
    let tools = undeclared.tools(&HONEST, &OWNER_APPROVED);
    let raw = check_all(&undeclared.base(), &undeclared.head(), &tools);
    let unclassified = settled(&undeclared.base(), &tools, raw).expect("a verdict");
    assert_fails_on(&unclassified, (Check::Mutants, "lints/src/extra.rs:1:1"), "does not parse");
}

// Goal: the steps that need no observations run when the observations fail. A rule-set
// loosening fails a head whose xtask does not build, and the reviewer app's request for changes
// fails observations of another head tree, both with the code owner's approval.
#[test]
fn findings_without_observations_still_fail() {
    let case = Case::new("round-12-unobserved");
    let registry = real("xtask/src/tidy/registry.rs");
    let renamed = replaced(&registry, "id: \"line-length\"", "id: \"line-length-v2\"");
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
    assert_fails_with(&settled_with_findings(&case, &broken, None), "502 for the reviews");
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
    let renamed = replaced(&registry, "id: \"line-length\"", "id: \"line-length-v2\"");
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
    assert!(checks.contains(&Check::RuleSet) && checks.contains(&Check::Review), "{shown}");
    assert!(verdict.failed.iter().any(|why| why.starts_with("scope: the head holds 1 symbolic")));
}

// Goal: a failure that the head chooses in a late phase of `observe` drops nothing observed
// before it. With a tidy loosening and the code owner's approval, a rule file that holds the
// null mutant's comment, and a deleted `lints/Cargo.lock`, each still fail on the corpus's
// findings, with the failed phase listed.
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
    let null = "fn extra() -> bool { true }\n\
                // The ratchet's null mutant: a change that alters no behaviour.\n";
    let (failures, commented) = probe("round-14-null", null, true);
    assert!(failures.iter().any(|(step, _)| *step == Step::NullRun), "{failures:?}");
    assert!(commented.line().starts_with("ratchet: fail"), "{}", commented.summary());
    assert!(commented.findings.iter().any(|finding| finding.check == Check::TidyCorpus));
    assert!(commented.failed.iter().any(|why| why.contains("already holds the null mutant")));
    let (unread, unlocked) = probe("round-14-lock", "fn extra() -> bool { true }\n", false);
    assert!(unread.iter().any(|(step, _)| *step == Step::LintLibrary), "{unread:?}");
    assert!(unlocked.line().starts_with("ratchet: fail"), "{}", unlocked.summary());
    assert!(unlocked.findings.iter().any(|finding| finding.check == Check::TidyCorpus));
    assert!(unlocked.has_failed(Step::LintLibrary), "{:?}", unlocked.failed);
}

// Goal: a head file named `lints/src/\xff.rs`, which is not valid UTF-8, does not panic the
// judge or the carry check. It is a form the ratchet refuses: beside a tidy loosening, with the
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
    let diff = carry::rule_diff(&case.base(), &case.head()).expect("the trees are read");
    let paths: Vec<&str> = diff.iter().map(|(path, _, _)| path.as_str()).collect();
    assert_eq!(paths, ["docs/RULES.md"], "the refused name is not compared");
}

// Goal: the base holds a valid file named `lints/src/\xff.rs`, spelled like the escape, and the
// head keeps it and adds the name that is not valid UTF-8 with the same key. Neither the carry
// check nor the judge panics: the key is no changed path, and the head is refused for the
// clash, as for a new rule path whose name is not ASCII. A Rust file that `lib.rs` does not
// declare is outside the dialect in the base, so no approval settles that probe; with a text
// file, a code owner's approval settles both.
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
        let diff = carry::rule_diff(&case.base(), &case.head()).expect("the trees are read");
        let paths: Vec<&str> = diff.iter().map(|(path, _, _)| path.as_str()).collect();
        assert_eq!(paths, ["docs/RULES.md"], "no refused key is compared");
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

// Goal: `observe` records the commits it was given, and marks a head without a tooling change
// as skipped, having run nothing.
#[test]
fn observe_records_its_commits_and_what_it_skipped() {
    let case = Case::new("observe-records");
    let mut tools = case.tools(&HONEST, &REVIEWED);
    (tools.pr_head, tools.commit) = (Some("pr-head".to_owned()), Some("merge".to_owned()));
    let observed = observed_cleanly(&case.base(), &case.head(), &tools);
    assert_eq!((observed.pr_head.as_str(), observed.commit.as_str()), ("pr-head", "merge"));
    assert!(!observed.skipped && !observed.runs.is_empty(), "a rule path changed");
    fs::remove_file(case.head().join("docs/RULES.md")).expect("the head's change");
    let untouched = observed_cleanly(&case.base(), &case.head(), &tools);
    assert!(untouched.skipped && untouched.runs.is_empty(), "{untouched:?}");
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
        Err(reason) => assert!(!kept && !refused, "{what}: {reason}"),
    }
}

// Goal: no failure drops a finding, and the owner's approval never turns a dropped one into a
// pass. The faults act at the steps' real read and record points. Every step reaches its body
// or says why, with observations, without them and with carried evidence that cannot be read.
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
    let (observed, carried) = observed_and_carried(&case, &tools);
    tools.carried = Some(carry::Carried::read(&carried));
    let clean = judge_all(&base, &head, &observed, &tools);
    assert!(clean.findings.is_empty() && clean.failed.is_empty(), "{}", clean.summary());
    assert_eq!(clean.reached, STEPS, "with everything to read, every step reaches its body");
    assert_accounted(&judge_unobserved(&base, &head, &tools, "lost"), "without observations");
    tools.carried = Some(Err("the carried evidence cannot be read".to_owned()));
    assert_accounted(&judge_all(&base, &head, &observed, &tools), "unreadable carried evidence");
    tools.carried = Some(carry::Carried::read(&carried));
    let failing = half(&STEPS, Half::First);
    assert_failures_keep_findings(
        (&base, &head),
        &observed,
        &mut tools,
        (&others, &alone, failing),
    );
}

// Goal: as `no_failed_step_drops_another_step_s_finding`, for each step S of the second half of
// `STEPS` that fails.
#[test]
fn no_failed_step_drops_another_step_s_finding_second_half() {
    let (others, alone) = (other_steps(), STEPS.map(|step| [step]));
    let case = fault_case("faults-second-half");
    let mut tools = case.tools(&HONEST, &OWNER_APPROVED);
    let (base, head) = (case.base(), case.head());
    let (observed, carried) = observed_and_carried(&case, &tools);
    tools.carried = Some(carry::Carried::read(&carried));
    assert!(tools.carried.as_ref().is_some_and(Result::is_ok), "the carried evidence is read");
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
const OBSERVE_FAULTS: [(Step, bool); 8] = [
    (Step::Observations, true),
    (Step::TidyCorpus, true),
    (Step::LintLibrary, true),
    (Step::LintCases, true),
    (Step::LintHeadCases, true),
    (Step::Mutants, true),
    (Step::NullRun, true),
    (Step::Observations, false),
];

/// For each step of `STEPS`, in order, the other steps.
fn other_steps() -> Vec<Vec<Step>> {
    let others: Vec<Vec<Step>> =
        STEPS.iter().map(|fail| STEPS.into_iter().filter(|step| step != fail).collect()).collect();
    assert!(others.iter().all(|rest| rest.len() + 1 == STEPS.len()), "one step left out each");
    others
}

/// The case of the fault-injection tests: a head that adds a lint source with one mutant.
fn fault_case(name: &str) -> Case {
    let case = Case::new(name);
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    write(&case.head(), "lints/src/fake-mutants.txt", "src/extra.rs:1:1: fake\n");
    declare_module(&case.head(), "extra");
    case
}

/// Observes `case` cleanly with `tools`, and carries the observations and both trees as the
/// observing job does. Returns the observations and the directory they are carried in.
fn observed_and_carried(case: &Case, tools: &Tools<'_>) -> (Observations, PathBuf) {
    let (base, head) = (case.base(), case.head());
    let observed = observed_cleanly(&base, &head, tools);
    let carried = case.place.path("carried");
    for (tree, from) in [("base", &base), ("head", &head)] {
        let _copy = Scratch::copy_of(from, &carried.join(tree)).expect("copied");
    }
    let observations = carried.join(carry::OBSERVATIONS);
    fs::write(&observations, observed.to_json()).expect("writable");
    assert!(observations.is_file(), "the observations are carried");
    (observed, carried)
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
    thinned.runs.retain(|run| !run.subject.ends_with("line-length.fires.fixture"));
    let missing = judge(&case.base(), &case.head(), &thinned, &tools).expect_err("a missing run");
    assert!(
        missing.contains("no `tidy` file run of xtask/fixtures/tidy/line-length.fires.fixture"),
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
    // A core change: the owner reviews, so no review and no mutants are needed for a verdict.
    write(&case.head(), "xtask/expect-budget.txt", "0\n\n");
    let real = env::var("CARGO_BIN_EXE_xtask").expect("cargo sets CARGO_BIN_EXE_xtask");
    let honest = executable(&case.place.path("honest.sh"), &fake_xtask(NOTHING, "any", NOTHING));
    let loosened = fake_xtask("error\\[line-length\\]", "any", NOTHING);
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
            .args(["--no-mutants", "--seed", "5", "--work"])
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
    // local run that skips it gives no verdict. Mutation testing that is off (`--no-mutants`, as
    // in CI) is no part of the verdict (ADR-20261204-2002), so the skipped review check is the one
    // thing unproven.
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
// the lint diagnostics of the end-to-end runs. A second pair of runs adds mutation testing,
// with a `--list` that is colored whatever the ratchet sets, as from a tool that ignores
// `CARGO_TERM_COLOR`: the ratchet reads both mutants from it, and the count, which the
// observations record, is the plain listing's.
#[test]
fn color_in_the_environment_changes_no_observation() {
    let case = Case::new("color");
    // A change under `lints/`, so that the lint steps run.
    set_fake_lint(&case.head(), &["2:5", "4:1", "1:1"]);
    // And a source file, so that cargo-mutants lists a mutant.
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    let real = env::var("CARGO_BIN_EXE_xtask").expect("cargo sets CARGO_BIN_EXE_xtask");
    let bin = case.place.path("bin");
    fs::create_dir_all(&bin).expect("writable");
    let _cargo = fake_cargo(&bin.join("cargo"));
    let honest = executable(&case.place.path("honest.sh"), &fake_xtask(NOTHING, "any", NOTHING));
    let path = env::var("PATH").expect("tests run with a PATH");
    let observations = case.place.path("observations.json");
    let observe = |color: &str, mutants: bool| {
        let mut command = Command::new(&real);
        let _options = command.args(["ratchet", "observe"]);
        if !mutants {
            let _off = command.arg("--no-mutants");
        }
        let output = command
            .arg("--out")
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
            .env("FAKE_LIST_COLOR", color)
            .current_dir(case.base())
            .output()
            .expect("xtask runs");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "observe ran: {stderr}");
        fs::read_to_string(&observations).expect("observe writes its observations")
    };
    for mutants in [false, true] {
        let colored = observe("always", mutants);
        assert!(colored.contains("a fake lint"), "the head's dylint ran");
        let escapes = ["\\u001b", "\\u001B", "\u{1b}"];
        let escaped = escapes.iter().any(|escape| colored.contains(escape));
        assert!(!escaped, "the observations hold the color escapes of what the tools printed");
        let listed = colored.replace(char::is_whitespace, "").contains("\"listed\":\"2\"");
        assert_eq!(listed, mutants, "cargo-mutants listed both mutants, in color");
        assert_eq!(colored, observe("never", mutants), "color changes no observation");
    }
}

// Goal: an approval of the head commit by a code owner turns what the ratchet cannot prove (a
// hunk without a mutant) into notes, so a rule-only PR needs the owner and never the bypass;
// an approval of an earlier commit, or by someone else, does not.
#[test]
fn a_code_owner_approval_stands_in_for_what_is_unproven() {
    let case = Case::new("approval");
    write(&case.head(), "lints/src/extra.rs", "fn extra() -> bool { true }\n");
    declare_module(&case.head(), "extra");
    write(&case.head(), "lints/src/fake-mutants.txt", "");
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
    assert!(approved.owner_approved && approved.unproven.is_empty(), "{}", approved.summary());
    assert_eq!(approved.line(), "ratchet: pass (additive)");
    assert!(approved.notes.iter().any(|note| note.contains("approval of the head stands in")));
    assert_eq!(verdict(Some(("owner", "earlier"))).unproven.len(), 1, "an earlier commit");
    assert_eq!(verdict(Some(("someone", "head"))).unproven.len(), 1, "not a code owner");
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

/// The tools of a canonical run: the real cargo, dylint and cargo-mutants, scratch output in
/// `work`, and the review of a pull request nobody reviewed, with no reviewer app set up.
fn real_tools(work: PathBuf, carried: Option<carry::Carried>) -> Tools<'static> {
    Tools {
        head_xtask: None,
        cargo: "cargo".into(),
        work,
        mutants: true,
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
        carried: carried.map(Ok),
        prior: None,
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
/// none is committed (ADR-20261201-1517). The pull request's run observes with mutation
/// testing and the null mutant and judges. The merge group's run then observes the queued
/// merge without them, as `guardrails.yml` does, and judges with the pull request's
/// observation carried over; its base has moved on outside the rule paths.
fn run_canonical(diff: &canonical::Diff) -> Canonical {
    let place = Temporary::new(&format!("canonical-{}", diff.name));
    let checkout = xtask::workspace_root();
    let copy = |tree: &str| {
        let scratch = Scratch::copy_of(&checkout, &place.path(tree));
        scratch.expect("the checkout can be copied").root().to_path_buf()
    };
    let (base, head) = (copy("base"), copy("head"));
    apply(&head, diff);
    let tools = real_tools(place.path("work-pr"), None);
    let observed = observed_cleanly(&base, &head, &tools);
    let pull_request = judge(&base, &head, &observed, &tools).expect("a verdict on the PR");
    println!("{}", pull_request.summary());
    let carried_directory = place.path("carried");
    for (tree, from) in [("carried/base", &base), ("carried/head", &head)] {
        let _copy = Scratch::copy_of(from, &place.path(tree)).expect("the trees can be copied");
    }
    fs::write(carried_directory.join(carry::OBSERVATIONS), observed.to_json()).expect("writable");
    let (queue_base, queue_head) = (copy("queue-base"), copy("queue-head"));
    for tree in [&queue_base, &queue_head] {
        write(tree, "docs/queued-meanwhile.md", "Another PR merged ahead in the queue.\n");
    }
    apply(&queue_head, diff);
    // The clock is no input of a test (ADR-0005); whoever measures the queue's cost timestamps
    // these two lines of the output.
    println!("canonical {}: the merge group starts", diff.name);
    let queue_observe = Tools { mutants: false, ..real_tools(place.path("work-queue"), None) };
    let queued = observed_cleanly(&queue_base, &queue_head, &queue_observe);
    let carried = carry::Carried::read(&carried_directory).expect("the carried evidence reads");
    let queue_judge = real_tools(place.path("work-queue-judge"), Some(carried));
    let merge_group = judge(&queue_base, &queue_head, &queued, &queue_judge).expect("a verdict");
    println!("canonical {}: the merge group ends\n{}", diff.name, merge_group.summary());
    Canonical { pull_request, merge_group }
}

/// Asserts what a canonical run must show: both verdicts additive passes, with mutation
/// testing, the merge group's from the carried evidence.
fn assert_canonical(run: &Canonical) {
    for verdict in [&run.pull_request, &run.merge_group] {
        assert_eq!(verdict.line_after(), "ratchet: pass (additive)", "{}", verdict.summary());
        assert!(verdict.checks.contains(&Check::Mutants), "mutants: {}", verdict.summary());
    }
    let carried = run.merge_group.notes.iter().any(|note| note.contains("carried over"));
    assert!(carried, "the merge group reads the PR's evidence: {}", run.merge_group.summary());
}

// Goal: the ratchet is complete for a canonical new text rule. The full ratchet, with real
// tools and mutants, on this checkout plus the rule, its dispatch call, its registry row and
// its two fixtures, passes as additive with no review; and so does the
// merge group's run, with the PR's mutation evidence carried over. The clock is no input of a
// test (ADR-0005), so the queue's time is measured from the timestamps of the output lines.
#[test]
#[ignore = "runs the full ratchet with real cargo, dylint and cargo-mutants for many minutes, \
            past nextest's limit; run it with `cargo test --locked -p xtask --test ratchet -- \
            --ignored canonical`"]
fn canonical_new_text_rule_passes_as_additive() {
    assert_canonical(&run_canonical(&canonical::TEXT_RULE));
}

// Goal: the ratchet is complete for a canonical new lint. The full ratchet, with real tools and
// mutants, on this checkout plus the lint, its registration and a UI case, passes as additive
// with no review; and so does the merge group's run, with the PR's mutation evidence carried
// over; the time is measured outside, as for the text rule.
#[test]
#[ignore = "runs the full ratchet with real cargo, dylint and cargo-mutants for many minutes, \
            past nextest's limit; run it with `cargo test --locked -p xtask --test ratchet -- \
            --ignored canonical`"]
fn canonical_new_lint_passes_as_additive() {
    assert_canonical(&run_canonical(&canonical::LINT));
}
