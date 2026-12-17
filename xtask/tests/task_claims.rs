//! Claims as branches `task/<id>`, against real git repositories (ADR-20261129-1827).

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, process, thread};

use xtask::task::claims::{self, ClaimCommit, ClaimError};

fn git(directory: &Path, arguments: &[&str]) -> String {
    let ran = Command::new("git").args(arguments).current_dir(directory).output();
    let output = ran.expect("git runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {arguments:?} failed: {stderr}");
    String::from_utf8(output.stdout).expect("git prints UTF-8").trim().to_owned()
}

/// One bot identity and one fixed clock, as every session of the bot has (`.claude/settings.json`
/// sets the identity; a whole-second clock makes claims in the same second look the same).
const BOT: &[(&str, &str)] = &[
    ("GIT_AUTHOR_NAME", "nami-agent[bot]"),
    ("GIT_AUTHOR_EMAIL", "bot@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z"),
    ("GIT_COMMITTER_NAME", "nami-agent[bot]"),
    ("GIT_COMMITTER_EMAIL", "bot@example.invalid"),
    ("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z"),
];

/// A bare remote with one commit on `main`, and `clones` clones of it, in a fresh temporary
/// directory. Returns the directory, the clones and `main`'s commit.
fn setup(name: &str, clones: u32) -> (PathBuf, Vec<PathBuf>, String) {
    let root = env::temp_dir().join(format!("nami-claims-{name}-{}", process::id()));
    if root.exists() {
        fs::remove_dir_all(&root).expect("a stale temporary directory is removable");
    }
    fs::create_dir_all(&root).expect("temporary directory is writable");
    let _: String = git(&root, &["init", "--quiet", "--bare", "remote.git"]);
    let mut directories = Vec::new();
    for index in 0..clones {
        let clone = format!("clone-{index}");
        let _: String = git(&root, &["clone", "--quiet", "remote.git", &clone]);
        let directory = root.join(&clone);
        let _: String = git(&directory, &["config", "user.name", &clone]);
        let _: String = git(&directory, &["config", "user.email", "agent@example.invalid"]);
        let _: String = git(&directory, &["config", "commit.gpgsign", "false"]);
        directories.push(directory);
    }
    let first = directories.first().expect("one clone at least");
    let _: String = git(first, &["commit", "--quiet", "--allow-empty", "-m", "main"]);
    let _: String = git(first, &["push", "--quiet", "origin", "HEAD:refs/heads/main"]);
    let main = git(first, &["rev-parse", "HEAD"]);
    for directory in &directories {
        let _: String = git(directory, &["fetch", "--quiet", "origin"]);
    }
    assert_eq!(directories.len(), usize::try_from(clones).expect("small"), "every clone exists");
    (root, directories, main)
}

fn claimed(directory: &Path) -> Vec<String> {
    let list = claims::list(claims::checkout(directory), "origin").expect("list works");
    list.claims.into_iter().map(|claim| format!("{}={}", claim.task, claim.holder)).collect()
}

fn claim(directory: &Path, task: &str, holder: &str, parent: &str) -> Result<String, ClaimError> {
    claims::claim(directory, "origin", &ClaimCommit { task, holder, parent, environment: BOT })
}

// Goal: claim, conflicting claim, release and reclaim behave as specified across two clones,
// and the branch's claim commit names the holder, on the parent it was built on.
#[test]
fn claims_are_exclusive_and_releasable() {
    let (root, clones, main) = setup("sequence", 2);
    let (first, second) = (&clones[0], &clones[1]);
    assert_eq!(claimed(first), Vec::<String>::new(), "no claim branch yet");
    // `ls-remote` matches by tail, and this branch sorts first: it must not read as `t1`'s.
    let _: String = git(
        first,
        &["push", "--quiet", "origin", &format!("{main}:refs/heads/a/refs/heads/task/t1")],
    );
    let commit = claim(first, "t1", "agent: one", &main).expect("the first claim succeeds");
    assert_eq!(git(first, &["rev-parse", &format!("{commit}^")]), main, "on its parent");
    let conflict = claim(second, "t1", "agent: two", &main);
    assert_eq!(conflict, Err(ClaimError::AlreadyClaimed("agent: one".to_owned())));
    let _: String = claim(second, "t2", "agent: two", &main).expect("another task is free");
    assert_eq!(claimed(first), ["t1=agent: one", "t2=agent: two"]);
    let local = claims::release(first, "origin", "t1").expect("the holder releases");
    assert!(!local, "no local branch was made, so none is deleted");
    assert_eq!(claims::release(second, "origin", "t1"), Err(ClaimError::NotClaimed));
    let _: bool = claims::release(second, "origin", "t2").expect("releasing the last claim works");
    assert_eq!(claimed(first), Vec::<String>::new(), "no branch is left");
    let _: String =
        claim(second, "t1", "agent: two", &main).expect("a released task can be reclaimed");
    assert_eq!(claimed(first), ["t1=agent: two"]);
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: work pushed on top of the claim commit keeps the claim and its holder, and a branch
// that someone pushed without a claim commit still counts as claimed, with a note.
#[test]
fn a_branch_is_a_claim_with_or_without_its_claim_commit() {
    let (root, clones, main) = setup("work", 1);
    let clone = &clones[0];
    let commit = claim(clone, "t1", "agent: one\nsession: s", &main).expect("claimed");
    let _: String = git(clone, &["switch", "--quiet", "-c", "task/t1", &commit]);
    let _: String = git(clone, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    let _: String = git(clone, &["push", "--quiet", "origin", "task/t1"]);
    let _: String =
        git(clone, &["push", "--quiet", "origin", &format!("{main}:refs/heads/task/t2")]);
    let _: String =
        git(clone, &["push", "--quiet", "origin", &format!("{main}:refs/heads/task/a/b")]);
    let note = "t2=unknown: the branch has no claim commit";
    assert_eq!(claimed(clone), ["t1=agent: one\nsession: s", note], "no nested branch");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when clones race for one task, exactly one wins; when they race for different tasks,
// all win. Method: one thread per clone, all claiming at once as the same bot at the same
// second on the same parent, so two claims would be the same commit if nothing set them apart.
#[test]
fn racing_claims_have_one_winner() {
    let (root, clones, main) = setup("race", 4);
    let same: Vec<Result<String, ClaimError>> = thread::scope(|scope| {
        let handles: Vec<_> = clones
            .iter()
            .map(|clone| scope.spawn(|| claim(clone, "shared", "agent", &main)))
            .collect();
        handles.into_iter().map(|handle| handle.join().expect("thread finishes")).collect()
    });
    let winners = same.iter().filter(|result| result.is_ok()).count();
    assert_eq!(winners, 1, "exactly one claim wins: {same:?}");
    let losers_saw_claim =
        same.iter().filter(|result| matches!(result, Err(ClaimError::AlreadyClaimed(_)))).count();
    assert_eq!(losers_saw_claim, 3, "the others find the task taken: {same:?}");

    let distinct: Vec<Result<String, ClaimError>> = thread::scope(|scope| {
        let handles: Vec<_> = clones
            .iter()
            .enumerate()
            .map(|(index, clone)| {
                let task = format!("own-{index}");
                let borrowed_main = &main;
                scope.spawn(move || claim(clone, &task, "a", borrowed_main))
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().expect("thread finishes")).collect()
    });
    assert!(distinct.iter().all(Result::is_ok), "different tasks all succeed: {distinct:?}");
    assert_eq!(claimed(&clones[0]).len(), 5, "shared plus four own claims");
    fs::remove_dir_all(&root).expect("cleanup");
}

/// Writes `script` to `path` as an executable shell script. A child `sh` writes it, so that this
/// process never holds the file open for writing: under libtest, a thread that forks meanwhile
/// hands the descriptor to its child until that child's `exec`, and running the script then
/// fails with "Text file busy".
/// The text goes to `sh` as one argument, which Linux caps at 128 KiB.
fn write_script(path: &Path, script: &str) {
    let text = format!("#!/bin/sh\n{script}\n");
    let status = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh", &text])
        .arg(path)
        .status()
        .expect("sh runs, given a text under 128 KiB, Linux's cap on one argument");
    assert!(status.success(), "sh writes the script {}: {status}", path.display());
    // By path: this opens no descriptor.
    fs::set_permissions(path, Permissions::from_mode(0o755)).expect("the script is executable");
    assert!(path.is_file(), "the script exists");
}

/// Installs `script` as the remote's hook `name`.
fn install_hook(root: &Path, name: &str, script: &str) {
    write_script(&root.join("remote.git/hooks").join(name), script);
}

/// The message of a git error, or a panic that names what came instead.
fn git_error(result: &Result<String, ClaimError>) -> &str {
    match result {
        Err(ClaimError::Git(message)) => message,
        other => panic!("a git error: {other:?}"),
    }
}

/// The remote's claim branches, as `for-each-ref` lists them.
fn remote_claims(root: &Path) -> String {
    git(
        root,
        &["--git-dir", "remote.git", "for-each-ref", "--format=%(refname)", "refs/heads/task"],
    )
}

// Goal: a claim whose commit cannot be built, or whose push cannot start, is a git error that
// claims nothing. Method: a parent that does not exist; then a remote name too long for the
// operating system to pass to git (`E2BIG`): git push is the first step of `claim` that takes it.
#[test]
fn a_claim_that_cannot_build_or_push_is_an_error() {
    let (root, clones, main) = setup("unbuilt", 1);
    let missing = "0".repeat(40);
    let unbuilt = claim(&clones[0], "t1", "agent: bot", &missing);
    assert!(git_error(&unbuilt).starts_with("git commit-tree"), "{unbuilt:?}");
    let remote = "x".repeat(1 << 22);
    let planned = ClaimCommit { task: "t1", holder: "agent: bot", parent: &main, environment: BOT };
    let unpushed = claims::claim(&clones[0], &remote, &planned);
    assert!(git_error(&unpushed).starts_with("cannot run git push"), "{unpushed:?}");
    assert_eq!(remote_claims(&root), "", "neither claim reached the remote");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when another claim holds the branch, a failure to read that claim is a git error,
// never a verdict either way, and a claim whose read back finds its own commit fetches nothing.
// Method: the second clone reads the remote through an upload-pack that serves `claim`'s read
// back but fails its fetch; then one that moves the branch before the fetch, so the rival's
// tip never arrives; then a date format that `git log` refuses.
#[test]
fn a_rival_claim_that_cannot_be_read_is_an_error() {
    let (root, clones, main) = setup("rival", 2);
    let (first, second) = (&clones[0], &clones[1]);
    let rival = claim(first, "t1", "agent: one", &main).expect("the first claim succeeds");
    let (served, wrapper) = (root.join("served"), root.join("upload-pack"));
    let remote = root.join("remote.git");
    let uploadpack = wrapper.to_str().expect("a UTF-8 path");
    let _: String = git(second, &["config", "remote.origin.uploadpack", uploadpack]);
    // The first upload-pack serves the read back; the second, the fetch, does `fetch_step`.
    let serve = |fetch_step: &str| {
        let marker = served.display();
        let body = format!(
            "if [ -e '{marker}' ]; then {fetch_step}; fi\ntouch '{marker}'\n\
             exec git upload-pack \"$@\""
        );
        write_script(&wrapper, &body);
        if served.exists() {
            fs::remove_file(&served).expect("the marker is removable");
        }
    };
    serve("exit 1");
    // A claim that reads back its own commit needs no fetch, so the failing one never runs.
    let free = claim(second, "t2", "agent: two", &main);
    assert!(free.is_ok(), "a claim the read back confirms fetches nothing: {free:?}");
    serve("exit 1");
    let unfetched = claim(second, "t1", "agent: two", &main);
    assert!(git_error(&unfetched).starts_with("git fetch"), "{unfetched:?}");
    let moved =
        format!("git --git-dir='{}' update-ref refs/heads/task/t1 {main}", remote.display());
    serve(&moved);
    let unread = claim(second, "t1", "agent: two", &main);
    assert!(git_error(&unread).starts_with("git merge-base --is-ancestor"), "{unread:?}");
    let restore = ["--git-dir", "remote.git", "update-ref", "refs/heads/task/t1", &rival];
    let _: String = git(&root, &restore);
    let _: String = git(second, &["config", "--unset", "remote.origin.uploadpack"]);
    let _: String = git(second, &["config", "log.date", "unknown-format"]);
    let unlogged = claim(second, "t1", "agent: two", &main);
    assert!(git_error(&unlogged).starts_with("git log"), "{unlogged:?}");
    assert_eq!(claimed(first), ["t1=agent: one", "t2=agent: two"], "the first claim still holds");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a claim the remote accepted is held, even when git push then fails: the remote's tip
// decides, not the exit code. Method: a post-receive hook kills receive-pack after the branch
// moved, and a reference-transaction hook kills it once the update is committed, so that git
// push prints nothing at all.
#[test]
fn a_landed_claim_holds_when_the_push_dies() {
    let (root, clones, main) = setup("dies", 1);
    install_hook(&root, "post-receive", "kill -9 $PPID");
    let _: String = claim(&clones[0], "t1", "agent: bot", &main).expect("the claim landed");
    fs::remove_file(root.join("remote.git/hooks/post-receive")).expect("removed");
    let silent = r#"if [ "$1" = committed ]; then kill -9 $PPID; fi"#;
    install_hook(&root, "reference-transaction", silent);
    let _: String = claim(&clones[0], "t2", "agent: bot", &main).expect("the claim landed");
    fs::remove_file(root.join("remote.git/hooks/reference-transaction")).expect("removed");
    assert_eq!(claimed(&clones[0]), ["t1=agent: bot", "t2=agent: bot"], "the remote holds both");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: a push the remote refuses is an error that quotes git, and claims nothing; a claim
// wins when another commit lands on top of it before it reads the branch back.
#[test]
fn a_refused_claim_is_an_error_and_a_stacked_one_holds() {
    let (root, clones, main) = setup("refused", 1);
    install_hook(&root, "pre-receive", "echo nope >&2; exit 1");
    let refused = claim(&clones[0], "t1", "agent: bot", &main);
    let message = match &refused {
        Err(ClaimError::Git(message)) => message.clone(),
        other => panic!("a refused claim is a git error: {other:?}"),
    };
    assert!(message.contains("did not create the branch"), "{message}");
    assert!(message.contains("nope"), "{message}");
    fs::remove_file(root.join("remote.git/hooks/pre-receive")).expect("removed");
    let script = r#"read old new ref
[ -e stacked ] && exit 0
touch stacked
other=$(git -c user.name=o -c user.email=o@x commit-tree "$new^{tree}" -p "$new" -m other)
git update-ref "$ref" "$other""#;
    install_hook(&root, "post-receive", script);
    let _: String = claim(&clones[0], "t1", "agent: bot", &main).expect("our claim is held");
    assert!(root.join("remote.git/stacked").exists(), "another commit landed on ours");
    assert_eq!(claimed(&clones[0]), ["t1=agent: bot"], "the remote holds our claim");
    fs::remove_dir_all(&root).expect("cleanup");
}

// Goal: when the push may have landed but the branch cannot be read back, the error says the
// claim may be held, how to check, and what git push said. Method: a post-receive hook moves
// the remote away, so the read finds no repository.
#[test]
fn a_claim_that_cannot_be_read_back_says_it_may_be_held() {
    let (root, clones, main) = setup("unreadable", 1);
    install_hook(&root, "post-receive", "echo landed >&2; mv ../remote.git ../moved.git");
    let unknown = claim(&clones[0], "t1", "agent: bot", &main);
    let message = match &unknown {
        Err(ClaimError::Git(message)) => message.clone(),
        other => panic!("an unreadable branch is a git error: {other:?}"),
    };
    for part in ["may be held", "cargo xtask task status", "landed"] {
        assert!(message.contains(part), "the error names `{part}`: {message}");
    }
    fs::remove_dir_all(&root).expect("cleanup");
}
