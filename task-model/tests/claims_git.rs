//! The claims listing runs git and reads what it prints: tested against a stand-in for git, a
//! shell script that answers as a remote with claim branches would, so that these tests, which
//! run with an empty `PATH` under Bazel, run no git of the host's and reach no network.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{self, AtomicU32};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::{env, fs, io, process};

use task_model::claims::{Checkout, Claim, ClaimError, Claims, Refs, fetch, list, read_claim};

/// A stand-in for git, written with the shell's builtins only. It appends the directory it
/// runs in and its arguments to `calls` beside itself, and answers as a remote would whose `main`
/// is at `M`, whose branch `task/claimed` at `C` holds a claim commit, and whose branch
/// `task/unclaimed` at `U` holds none. The remote `unlisted` cannot be listed and `unfetched`
/// cannot be fetched; `unlogged` adds a branch at `L`, whose log fails, and `untipped` one at `T`,
/// whose tip cannot be read. Below `main`, `C` holds an older claim commit, which the log shows
/// only without `^M`.
const FAKE_GIT: &str = r#"#!/bin/sh
printf '%s: %s\n' "$(pwd -P)" "$*" >> "${0%/*}/calls"
case "$1 $2" in
"ls-remote unlisted") printf 'fatal: no such remote\n' >&2; exit 128 ;;
"ls-remote "*)
    printf 'M\trefs/heads/main\nC\trefs/heads/task/claimed\nU\trefs/heads/task/unclaimed\n'
    case "$2" in
    unlogged) printf 'L\trefs/heads/task/unlogged\n' ;;
    untipped) printf 'T\trefs/heads/task/untipped\n' ;;
    esac ;;
"fetch "*) case "$5" in unfetched) printf 'fatal: unreachable\n' >&2; exit 128 ;; esac ;;
"log -1")
    case "$4" in T) printf 'fatal: bad object T\n' >&2; exit 128 ;; esac
    printf '2026-12-02T00:00:00Z\0378 days ago\n' ;;
"log "*)
    case "$4" in
    L) printf 'fatal: bad object L\n' >&2; exit 128 ;;
    C) printf '\0362026-12-03T00:00:00Z\0377 days ago\037Claim claimed\n\nagent: here\n'
       if [ "$5" != "^M" ]; then
           printf '\0362026-11-01T00:00:00Z\037a month ago\037Claim claimed\n\nagent: below\n'
       fi ;;
    U) printf '\0362026-12-02T00:00:00Z\0378 days ago\037work\n' ;;
    esac ;;
*) printf 'fatal: unknown command %s\n' "$1" >&2; exit 1 ;;
esac
"#;

/// `ENOENT`, the error of a program that does not exist: 2 on Linux and macOS alike.
const ENOENT: i32 = 2;

/// Holds the tests of this file to one at a time. Under libtest, as under Bazel, they are
/// threads of one process, and a stand-in that one thread writes while another forks can fail
/// to start with `ETXTBSY` ("Text file busy"): the forked child holds a copy of the write's
/// descriptor until it runs its own program.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A new, empty temporary directory, unique per call: `cargo test` runs the tests as threads
/// of one process. A leftover of an earlier run with the same name is removed first, so that
/// the stand-in's `calls` holds only this run's.
fn scratch(name: &str) -> PathBuf {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let call = CALLS.fetch_add(1, atomic::Ordering::Relaxed);
    let directory = env::temp_dir().join(format!("nami-{name}-{}-{call}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("a leftover is removable");
    }
    fs::create_dir_all(&directory).expect("the temporary directory is writable");
    assert!(fs::read_dir(&directory).expect("it is readable").next().is_none(), "it is empty");
    directory
}

/// Writes [`FAKE_GIT`] as `bin/git` in `directory`, and makes the checkout's root
/// `directory/root`, apart from it, so that the calls show where git ran. Returns the
/// stand-in's path and the root's, the latter as `pwd -P` prints it.
fn fake_git(directory: &Path) -> (PathBuf, PathBuf) {
    let bin = directory.join("bin");
    let root = directory.join("root");
    fs::create_dir_all(&bin).expect("the stand-in's directory is made");
    fs::create_dir_all(&root).expect("the checkout's root is made");
    let git = bin.join("git");
    fs::write(&git, FAKE_GIT).expect("the stand-in is written");
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("it is ours");
    let canonical = fs::canonicalize(&root).expect("the root exists");
    assert_ne!(canonical, fs::canonicalize(&bin).expect("it exists"), "git runs elsewhere");
    (git, canonical)
}

/// The calls that the stand-in in `directory` recorded, one line each.
fn calls(directory: &Path) -> String {
    fs::read_to_string(directory.join("bin").join("calls")).expect("git was called")
}

/// The calls that [`calls`] reads when git ran each of `arguments` in `root`.
fn ran_in(root: &Path, arguments: &[String]) -> String {
    let shown = root.to_str().expect("the root is UTF-8");
    arguments.iter().map(|line| [shown, ": ", line, "\n"].concat()).collect()
}

/// The claim of `task` whose holder, time, age and tip are `fields`, in that order.
fn claim(task: &str, fields: [&str; 4]) -> Claim {
    let [holder, claimed_at, age, tip] = fields;
    let owned = str::to_owned;
    Claim {
        task: owned(task),
        holder: owned(holder),
        claimed_at: owned(claimed_at),
        age: owned(age),
        tip: owned(tip),
    }
}

// Goal: the listing runs git in the checkout's root: it lists the remote's heads, fetches the
// claim branches and `main`, and reads each claim from its branch's log, not below `main`; a
// branch without a claim commit gets its tip's time and a note.
#[test]
fn the_listing_reads_each_claim_through_git() {
    let turn = one_at_a_time();
    let directory = scratch("claims-listed");
    let (git, root) = fake_git(&directory);
    let checkout = Checkout { git: &git, root: &root };
    let listed = list(checkout, "origin").expect("the stand-in answers");
    let claimed = claim("claimed", ["agent: here", "2026-12-03T00:00:00Z", "7 days ago", "C"]);
    let note = "unknown: the branch has no claim commit";
    let unclaimed = claim("unclaimed", [note, "2026-12-02T00:00:00Z", "8 days ago", "U"]);
    let expected = Claims { claims: vec![claimed, unclaimed], main: Some("M".to_owned()) };
    assert_eq!(listed, expected);
    let log = "log --max-count=1000 --format=%x1e%cI%x1f%cr%x1f%B";
    let run = [
        "ls-remote origin refs/heads/task/* refs/heads/main".to_owned(),
        "fetch --quiet --no-tags --prune origin +refs/heads/task/*:refs/nami/tasks/* \
         +refs/heads/main:refs/nami/main"
            .to_owned(),
        format!("{log} C ^M"),
        format!("{log} U ^M"),
        "log -1 --format=%cI%x1f%cr U".to_owned(),
    ];
    assert_eq!(calls(&directory), ran_in(&root, &run), "the git calls, in the root");
    fs::remove_dir_all(&directory).unwrap();
    drop(turn);
}

// Goal: without `main`, a claim is read from the whole log of its branch, so the oldest claim
// commit there names the holder; a fetch of the claim branches alone fetches no `main`.
#[test]
fn a_claim_read_without_main_reads_the_whole_log() {
    let turn = one_at_a_time();
    let directory = scratch("claims-unbounded");
    let (git, root) = fake_git(&directory);
    let checkout = Checkout { git: &git, root: &root };
    let read = read_claim(checkout, "claimed", "C", None).expect("the stand-in answers");
    let below = claim("claimed", ["agent: below", "2026-11-01T00:00:00Z", "a month ago", "C"]);
    assert_eq!(read, below, "the oldest claim commit");
    fetch(checkout, "origin", Refs::Claims).expect("the stand-in fetches");
    let fetched = "fetch --quiet --no-tags --prune origin +refs/heads/task/*:refs/nami/tasks/*";
    let log = "log --max-count=1000 --format=%x1e%cI%x1f%cr%x1f%B C";
    let run = [log.to_owned(), fetched.to_owned()];
    assert_eq!(calls(&directory), ran_in(&root, &run), "the git calls, in the root");
    fs::remove_dir_all(&directory).unwrap();
    drop(turn);
}

// Goal: each git call that fails fails the listing with git's command and message: the list of
// heads, the fetch, a branch's log, and its tip's; and so does a git that does not start.
#[test]
fn each_failed_git_call_fails_the_listing() {
    let turn = one_at_a_time();
    let directory = scratch("claims-failed");
    let (git, root) = fake_git(&directory);
    let checkout = Checkout { git: &git, root: &root };
    let heads = "refs/heads/task/* refs/heads/main";
    let fetched = "+refs/heads/task/*:refs/nami/tasks/* +refs/heads/main:refs/nami/main";
    let log = "log --max-count=1000 --format=%x1e%cI%x1f%cr%x1f%B";
    let failures = [
        ("unlisted", format!("git ls-remote unlisted {heads}: fatal: no such remote")),
        (
            "unfetched",
            format!("git fetch --quiet --no-tags --prune unfetched {fetched}: fatal: unreachable"),
        ),
        ("unlogged", format!("git {log} L ^M: fatal: bad object L")),
        ("untipped", "git log -1 --format=%cI%x1f%cr T: fatal: bad object T".to_owned()),
    ];
    for (remote, message) in failures {
        assert_eq!(list(checkout, remote), Err(ClaimError::Git(message)), "{remote}");
    }
    let missing = directory.join("missing");
    let absent = Checkout { git: &missing, root: &root };
    let Err(ClaimError::Git(message)) = list(absent, "origin") else {
        panic!("a git that does not start fails the listing");
    };
    let not_found = io::Error::from_raw_os_error(ENOENT).to_string();
    assert_eq!(message, not_found, "the error says that no such program exists");
    fs::remove_dir_all(&directory).unwrap();
    drop(turn);
}
