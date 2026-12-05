//! Tests of the review's scope against real git histories (ADR-20261202-0631).

use std::fs;
use std::path::Path;

use super::{Scope, scope};
use crate::task::claims;
use crate::tidy::scratch::Scratch;

/// CI's runners have no git identity: every commit here gets this one.
const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "a"),
    ("GIT_AUTHOR_EMAIL", "a@example.invalid"),
    ("GIT_COMMITTER_NAME", "a"),
    ("GIT_COMMITTER_EMAIL", "a@example.invalid"),
];

/// Runs git in `root`, which must succeed, and returns its trimmed output.
fn git(root: &Path, arguments: &[&str]) -> String {
    let output = claims::git(root, arguments, &IDENTITY, None);
    output.expect("git works").trim().to_owned()
}

/// Writes `files` (path and text) in `scratch`, commits them all and returns the commit.
fn commit(scratch: &Scratch, files: &[(&str, &str)], message: &str) -> String {
    for (path, text) in files {
        scratch.write(path, text);
    }
    let _: String = git(scratch.root(), &["add", "--all"]);
    let _: String = git(scratch.root(), &["commit", "--quiet", "--no-gpg-sign", "-m", message]);
    git(scratch.root(), &["rev-parse", "HEAD"])
}

/// Merges `other` into the current branch; when it conflicts, writes each path and text of
/// `resolved` and commits the merge. Returns the merge commit.
fn merge(scratch: &Scratch, other: &str, resolved: &[(&str, &str)]) -> String {
    let arguments = ["merge", "--quiet", "--no-gpg-sign", "--no-edit", other];
    let status = claims::git_command(scratch.root(), &arguments, &IDENTITY)
        .output()
        .expect("git runs")
        .status;
    if !status.success() {
        assert!(!resolved.is_empty(), "a merge that conflicts is resolved by the test");
        return commit(scratch, resolved, "merge main");
    }
    git(scratch.root(), &["rev-parse", "HEAD"])
}

// Goal: the next review covers only the change since the last head with a verdict: a push on
// top is a delta with only the new lines; the same head again is an empty delta; no earlier
// verdict, an unknown head and a head that is no ancestor (a force-push) are full reviews.
#[test]
fn a_push_on_a_reviewed_head_is_a_delta() {
    let scratch = Scratch::new("review-scope-push");
    let root = scratch.root();
    let _: String = git(root, &["init", "--quiet", "--initial-branch", "main"]);
    let base = commit(&scratch, &[("a.txt", "a\n")], "main");
    let _: String = git(root, &["checkout", "--quiet", "-b", "pr"]);
    let reviewed = commit(&scratch, &[("a.txt", "a\nreviewed\n")], "first");
    let head = commit(&scratch, &[("b.txt", "new\n")], "second");

    let Ok(Scope::Delta { since, patch, main_merged }) = scope(root, Some(&reviewed), &head, &base)
    else {
        panic!("a push on a reviewed head is a delta");
    };
    assert_eq!((since.as_str(), main_merged), (reviewed.as_str(), false));
    assert!(patch.contains("+new"), "{patch}");
    assert!(!patch.contains("+reviewed"), "{patch}");
    let same = scope(root, Some(&head), &head, &base);
    assert!(matches!(&same, Ok(Scope::Delta { patch: empty, .. }) if empty.is_empty()), "{same:?}");

    let first = scope(root, None, &head, &base);
    assert!(
        matches!(&first, Ok(Scope::Full(reason)) if reason.contains("no earlier")),
        "{first:?}"
    );
    let unknown = scope(root, Some(&"7".repeat(40)), &head, &base);
    let not_here = matches!(&unknown, Ok(Scope::Full(reason)) if reason.contains("not in this"));
    assert!(not_here, "{unknown:?}");
    let _: String = git(root, &["checkout", "--quiet", "-b", "rewritten", &base]);
    let rewritten = commit(&scratch, &[("a.txt", "a\nrewritten\n")], "force-pushed");
    let pushed = scope(root, Some(&reviewed), &rewritten, &base);
    let full = matches!(&pushed, Ok(Scope::Full(reason)) if reason.contains("not an ancestor"));
    assert!(full, "{pushed:?}");
}

// Goal: after a merge of `main`, the delta leaves `main`'s changes out and keeps the author's
// own, an edit made inside the merge commit included; a merge that conflicts with the reviewed
// head is a full review.
#[test]
fn a_merge_of_main_leaves_main_s_changes_out() {
    let scratch = Scratch::new("review-scope-merge");
    let root = scratch.root();
    let _: String = git(root, &["init", "--quiet", "--initial-branch", "main"]);
    let _: String = commit(&scratch, &[("a.txt", "a\n"), ("c.txt", "c\n")], "main");
    let _: String = git(root, &["checkout", "--quiet", "-b", "pr"]);
    let reviewed = commit(&scratch, &[("a.txt", "a\nreviewed\n")], "first");
    let _: String = git(root, &["checkout", "--quiet", "main"]);
    let moved = commit(&scratch, &[("c.txt", "c\nfrom main\n")], "main moves");
    let _: String = git(root, &["checkout", "--quiet", "pr"]);
    let _: String = merge(&scratch, "main", &[]);
    // The merge commit itself also edits the file that `main` changed: the author's edit.
    scratch.write("c.txt", "c\nfrom main\nin the merge\n");
    let _: String =
        git(root, &["commit", "--quiet", "--no-gpg-sign", "--all", "--amend", "--no-edit"]);
    let head = commit(&scratch, &[("b.txt", "new\n")], "after the merge");

    let found = scope(root, Some(&reviewed), &head, &moved);
    let Ok(Scope::Delta { patch, main_merged, .. }) = found else {
        panic!("a clean merge of main is a delta: {found:?}");
    };
    assert!(main_merged, "the merge is seen");
    assert!(patch.contains("+new"), "{patch}");
    assert!(!patch.contains("+from main"), "{patch}");
    assert!(patch.contains("+in the merge"), "an edit inside the merge is reviewed: {patch}");
    assert!(!patch.contains("+reviewed"), "{patch}");

    let _: String = git(root, &["checkout", "--quiet", "main"]);
    let clash = commit(&scratch, &[("a.txt", "a\nfrom main\n")], "main edits a.txt");
    let _: String = git(root, &["checkout", "--quiet", "pr"]);
    let resolved = merge(&scratch, "main", &[("a.txt", "a\nreviewed\nfrom main\n")]);
    let conflicted = scope(root, Some(&head), &resolved, &clash);
    let full = matches!(&conflicted, Ok(Scope::Full(reason)) if reason.contains("conflicts"));
    assert!(full, "{conflicted:?}");
}

// Goal: a delta that is not UTF-8 text is a full review that says why, not an error that
// leaves the PR with no verdict; reading git's exit code first still turns a git that fails
// into an error that names that git command.
#[test]
fn a_delta_that_is_not_utf8_is_a_full_review() {
    let scratch = Scratch::new("review-scope-latin1");
    let root = scratch.root();
    let _: String = git(root, &["init", "--quiet", "--initial-branch", "main"]);
    let base = commit(&scratch, &[("a.txt", "a\n")], "main");
    let _: String = git(root, &["checkout", "--quiet", "-b", "pr"]);
    let reviewed = commit(&scratch, &[("a.txt", "a\nreviewed\n")], "first");
    // The word "café" in Latin-1: git diffs it as text, and its 0xE9 is no UTF-8.
    fs::write(root.join("latin1.txt"), b"caf\xe9\n").expect("the scratch is writable");
    let head = commit(&scratch, &[], "a Latin-1 file");

    let found = scope(root, Some(&reviewed), &head, &base);
    let refused = matches!(&found, Ok(Scope::Full(reason)) if reason.contains("not UTF-8"));
    assert!(refused, "{found:?}");
    assert!(found.is_ok_and(|full| full.output().contains("reason=the change since")));

    let absent = "7".repeat(40);
    let failed = scope(root, Some(&reviewed), &head, &absent);
    let named = matches!(&failed, Err(error) if error.contains("git merge-base"));
    assert!(named, "a base that is not in the clone is git's failure: {failed:?}");
}

// Goal: `scope.md` names the scope on its first line, and the outputs for `$GITHUB_OUTPUT`
// carry the head a delta builds on, and an empty `since` for a full review.
#[test]
fn the_scope_is_described_for_the_lead_and_the_post_job() {
    let since = "1".repeat(40);
    let delta = Scope::Delta { since: since.clone(), patch: String::new(), main_merged: true };
    assert!(delta.describe().starts_with(&format!("Scope: delta since `{since}`.")));
    assert!(delta.describe().contains("The delta is empty"));
    assert!(delta.describe().contains("`main`'s own changes are left out"));
    assert!(delta.output().starts_with(&format!("scope=delta\nsince={since}\n")));
    let full = Scope::Full("no earlier review by the reviewer app gave a verdict".to_owned());
    assert!(full.describe().starts_with("Scope: full."));
    assert!(full.output().starts_with("scope=full\nsince=\nreason=no earlier"));
}
