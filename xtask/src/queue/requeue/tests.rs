//! Tests of the re-queue's pieces: the markers, the comment and the tree check on real git
//! histories (ADR-20261202-0658).

use std::path::Path;

use super::{comment, earlier, is_transient, merges_to};
use crate::issue::trust::CI_LOGIN;
use crate::queue::FILING_TOKEN;
use crate::queue::forge::PullComment;
use crate::task::claims;
use crate::tidy::scratch::Scratch;

const HEAD: &str = "fedcba9876543210fedcba9876543210fedcba98";
const GROUP: &str = "0123456789abcdef0123456789abcdef01234567";

/// CI's runners have no git identity: every commit here gets this one.
const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "a"),
    ("GIT_AUTHOR_EMAIL", "a@example.invalid"),
    ("GIT_COMMITTER_NAME", "a"),
    ("GIT_COMMITTER_EMAIL", "a@example.invalid"),
];

// Goal: the line that `guardrails.yml` prints when the egress limit refused every download is
// transient; a log without it, or with only the raw 503 line, is not.
#[test]
fn the_egress_limit_is_transient() {
    let line = "2026-12-01T16:25:12.2Z ratchet: transient: the artifact egress limit refused \
                every download of the pull request's mutation evidence\n";
    assert!(is_transient(&format!("Run gh run download\n{line}ratchet: no verdict\n")));
    assert!(!is_transient("error[adr-number]: ADR number 0022 is also used\n"));
    assert!(!is_transient("HTTP 503: 503 Egress is over the account limit.\n"));
    // The step's script, as GitHub's log shows it before the step runs: never the marker.
    let script = "2026-12-01T16:24:50.1000000Z \u{1b}[36;1m  echo \"ratchet: transient: the \
                  artifact egress limit refused every download of the\" \\\u{1b}[0m\n\
                  2026-12-01T16:24:50.1000001Z   echo \"ratchet: transient: the artifact \
                  egress limit refused every download of the\" \\\n";
    assert!(!is_transient(script), "a script line is not a printed marker");
    let indented = "2026-12-01T16:25:12.2Z  ratchet: transient: the artifact egress limit \
                    refused every download\n";
    assert!(!is_transient(indented), "the marker starts the printed text");
}

// Goal: the CI app's comment records the head and the merge group, and only its own comment for
// that head is read back; another author's, or another head's, is not.
#[test]
fn only_the_ci_app_s_comment_records_a_re_queue() {
    let posted = |author: &str, head: &str| PullComment {
        identifier: 1,
        author: author.to_owned(),
        body: comment(51, 900, head, GROUP),
    };
    let text = comment(51, 900, HEAD, GROUP);
    assert!(text.contains("#51"), "{text}");
    assert!(text.contains("run 900"), "{text}");
    assert!(text.contains(HEAD), "{text}");
    assert_eq!(earlier(&[posted(CI_LOGIN, HEAD)], HEAD), Some(GROUP.to_owned()));
    assert_eq!(earlier(&[posted("nami-agent[bot]", HEAD)], HEAD), None);
    assert_eq!(earlier(&[posted(CI_LOGIN, GROUP)], HEAD), None, "another head");
}

// Goal: the tree check's git runs without the filing token in its environment, as every read
// of `queue failed` does (ADR-0023, rule 2).
#[test]
fn git_runs_without_the_filing_token() {
    let command = super::git_command(Path::new("."), &["status"]);
    let removed = command.get_envs().any(|(name, value)| name == FILING_TOKEN && value.is_none());
    assert!(removed, "NAMI_FILING_TOKEN is removed");
}

/// Runs git in `scratch`, which must succeed, and returns its trimmed output.
fn git(scratch: &Scratch, arguments: &[&str]) -> String {
    let output = claims::git(scratch.root(), arguments, &IDENTITY, None);
    output.expect("git works").trim().to_owned()
}

/// Writes `path` with `text` in `scratch`, commits it and returns the commit.
fn commit(scratch: &Scratch, path: &str, text: &str) -> String {
    scratch.write(path, text);
    let _: String = git(scratch, &["add", "--all"]);
    let _: String = git(scratch, &["commit", "--quiet", "--no-gpg-sign", "-m", path]);
    git(scratch, &["rev-parse", "HEAD"])
}

// Goal: the head that a squashed merge group tested merges into exactly its tree; a head pushed
// since does not, nor does one that conflicts with the base; a short SHA is refused.
#[test]
fn the_tested_head_merges_into_the_group_s_tree() {
    let scratch = Scratch::new("queue-requeue-merges");
    let _: String = git(&scratch, &["init", "--quiet", "--initial-branch", "main"]);
    let origin = scratch.root().display().to_string();
    let _: String = git(&scratch, &["remote", "add", "origin", &origin]);
    let _: String = commit(&scratch, "a.txt", "a\n");
    let _: String = git(&scratch, &["checkout", "--quiet", "-b", "pr"]);
    let head = commit(&scratch, "b.txt", "pr\n");
    let _: String = git(&scratch, &["checkout", "--quiet", "main"]);
    let base = commit(&scratch, "c.txt", "main\n");
    // The queue squashes: one commit on the base with the merge's tree.
    let _: String = git(&scratch, &["merge", "--quiet", "--squash", "pr"]);
    let _: String = git(&scratch, &["commit", "--quiet", "--no-gpg-sign", "-m", "squash (#51)"]);
    let tested = git(&scratch, &["rev-parse", "HEAD"]);
    let root = scratch.root();
    assert_eq!(merges_to(root, &base, &head, &tested), Ok(true));

    let _: String = git(&scratch, &["checkout", "--quiet", "pr"]);
    let pushed = commit(&scratch, "b.txt", "pr, pushed since\n");
    assert_eq!(merges_to(root, &base, &pushed, &tested), Ok(false));
    let _: String = git(&scratch, &["checkout", "--quiet", "main"]);
    let clash = commit(&scratch, "b.txt", "main's own b\n");
    assert_eq!(merges_to(root, &clash, &head, &tested), Ok(false), "a conflict");
    assert!(merges_to(root, "abc", &head, &tested).is_err(), "a short SHA is refused");
}
