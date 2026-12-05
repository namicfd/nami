//! What one CI review covers: the whole pull request, or only the change since the last head on
//! which the reviewer app gave a verdict (ADR-20261202-0631).
//!
//! A verdict is a review by the app whose body starts with [`APPROVED`] or [`NOT_APPROVED`] and
//! the commit it was posted on: a review that read the PR and judged it. A "No verdict" review
//! judged nothing, so it is no verdict here either. The next head is reviewed as a delta when
//! the last verdict's head is an ancestor of it. Its delta is `git diff <that head> <head>`, or,
//! when `main` was merged in since, the diff from that head merged with the new merge base, so
//! that `main`'s own changes are left out. Anything else, no earlier verdict, a head that a
//! force-push or rebase made no ancestor, a merge with `main` that conflicts, or a delta that is
//! not UTF-8 text, is a full review, which is always safe: it is what every review was before.
//!
//! The chain is what makes an approval cover the whole PR. The first verdict is a full review.
//! Each later one covers the change since the verdict before it. Every blocking finding of any
//! of them is a thread, and the app approves only when no thread stays open. So approving a
//! head means: a full review earlier and every delta since were clean, or their findings were
//! fixed or settled.

use std::path::Path;
use std::str;

use crate::issue::github::{optional_string, string_at};
use crate::json::Value;
use crate::task::claims;

/// How a verdict review's body starts when it approves, before the head in backticks.
pub const APPROVED: &str = "**Approved**";

/// How a verdict review's body starts when it does not approve, before the head in backticks.
pub const NOT_APPROVED: &str = "**Not approved**";

/// A review on the pull request, as `GET /repos/{owner}/{repo}/pulls/{number}/reviews` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierReview {
    /// Its author's login, with `[bot]` for an app, as REST names it; empty for a deleted
    /// account.
    pub author: String,
    /// True when the author is a GitHub App (`user.type` `Bot`).
    pub author_is_app: bool,
    /// The commit it was posted on; empty when GitHub names none.
    pub commit: String,
    /// Its body.
    pub body: String,
}

/// Reads one entry of `GET /repos/{owner}/{repo}/pulls/{number}/reviews`.
///
/// # Errors
///
/// When a field has another type than GitHub sends.
pub fn review_from_json(value: &Value) -> Result<EarlierReview, String> {
    let account = value.get("user").filter(|user| **user != Value::Null);
    let (author, author_is_app) = match account {
        Some(user) => (string_at(user, &["login"])?, string_at(user, &["type"])? == "Bot"),
        None => (String::new(), false),
    };
    let review = EarlierReview {
        author,
        author_is_app,
        commit: optional_string(value, "commit_id")?,
        body: optional_string(value, "body")?,
    };
    assert!(!review.author_is_app || !review.author.is_empty(), "an app has a login");
    Ok(review)
}

/// True when `review` is a verdict of the app `reviewer` on the commit it was posted on.
fn is_verdict(review: &EarlierReview, reviewer: &str) -> bool {
    assert!(reviewer.ends_with("[bot]"), "the reviewer is an app's login");
    if !review.author_is_app || review.author != reviewer || !super::is_sha(&review.commit) {
        return false;
    }
    [APPROVED, NOT_APPROVED]
        .iter()
        .any(|start| review.body.starts_with(&format!("{start} `{}`:", review.commit)))
}

/// The heads on which the app `reviewer` gave a verdict, in the order of `reviews`, which
/// GitHub lists oldest first.
#[must_use]
pub fn reviewed_heads(reviews: &[EarlierReview], reviewer: &str) -> Vec<String> {
    let heads: Vec<String> = reviews
        .iter()
        .filter(|review| is_verdict(review, reviewer))
        .map(|review| review.commit.clone())
        .collect();
    assert!(heads.iter().all(|head| super::is_sha(head)), "every head is safe for git");
    heads
}

/// What one review covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The whole pull request, for this reason.
    Full(String),
    /// Only the change since the head `since`, on which the reviewer app gave a verdict.
    Delta {
        /// The last head with a verdict.
        since: String,
        /// The change since it, as a unified diff, without `main`'s changes.
        patch: String,
        /// True when `main` was merged into the branch since `since`.
        main_merged: bool,
    },
}

impl Scope {
    /// The lines for `$GITHUB_OUTPUT`: `scope`, `since` (empty for a full review) and `reason`.
    #[must_use]
    pub fn output(&self) -> String {
        let (scope, since, reason) = match self {
            Self::Full(reason) => ("full", "", reason.as_str()),
            Self::Delta { since, .. } => ("delta", since.as_str(), "the last verdict's head"),
        };
        assert!(!reason.contains('\n'), "one line per output");
        format!("scope={scope}\nsince={since}\nreason={reason}\n")
    }

    /// `scope.md`, for the lead: what this review covers, in the review's words.
    #[must_use]
    pub fn describe(&self) -> String {
        let text = match self {
            Self::Full(reason) => format!(
                "Scope: full.\n\nThis review covers the whole pull request, `diff.patch`: \
                 {reason}.\n"
            ),
            Self::Delta { since, patch, main_merged } => {
                let merged = if *main_merged {
                    " `main` was merged into the branch since then. `main`'s own changes are \
                     left out: the delta is the diff from that head merged with the current \
                     merge base to this head, so what the author changed beyond git's own merge, \
                     an edit inside the merge commit included, is in it."
                } else {
                    ""
                };
                let empty = if patch.is_empty() {
                    " The delta is empty: this head has the same files as that one, so only \
                     the earlier threads are judged."
                } else {
                    ""
                };
                format!(
                    "Scope: delta since `{since}`.\n\nThis review covers only the change since \
                     `{since}`, the last head of this pull request on which the reviewer app \
                     gave a verdict: `delta.patch`. The reviews of the earlier heads covered \
                     the rest, and each of their blocking findings is a thread in \
                     `threads.md` until it is fixed or settled.{merged}{empty}\n"
                )
            }
        };
        assert!(text.starts_with("Scope: "), "the first line names the scope");
        text
    }
}

/// The scope of a review of `head`, whose merge base with `main` is `base`, in the clone at
/// `root`, when the last head with a verdict is `last` (see the module's docs).
///
/// # Errors
///
/// When git fails in a way that none of the full-review cases explains.
pub fn scope(root: &Path, last: Option<&str>, head: &str, base: &str) -> Result<Scope, String> {
    assert!(super::is_sha(head), "the commits are full SHAs");
    assert!(super::is_sha(base), "the commits are full SHAs");
    let Some(since) = last else {
        return Ok(Scope::Full("no earlier review by the reviewer app gave a verdict".to_owned()));
    };
    assert!(super::is_sha(since), "a verdict's head is a full SHA");
    if !run(root, &["cat-file", "-e", &format!("{since}^{{commit}}")])?.0 {
        return Ok(Scope::Full(format!(
            "the last head with a verdict, `{since}`, is not in this clone: the branch was \
             force-pushed or rebased since"
        )));
    }
    if !ancestor(root, since, head)? {
        return Ok(Scope::Full(format!(
            "the last head with a verdict, `{since}`, is not an ancestor of this head: the \
             branch was force-pushed or rebased since"
        )));
    }
    let main_merged = !ancestor(root, base, since)?;
    let from = if main_merged {
        let (clean, printed) = run(root, &["merge-tree", "--write-tree", base, since])?;
        if !clean {
            return Ok(Scope::Full(format!(
                "`main` was merged in since `{since}`, and merging it into that head conflicts, \
                 so `main`'s changes cannot be told from the author's"
            )));
        }
        // A clean merge prints only the tree's ID: strict UTF-8, and a SHA, or it is not one.
        let first = printed.split(|byte| *byte == b'\n').next().unwrap_or_default();
        let tree = str::from_utf8(first).unwrap_or_default().trim().to_owned();
        if !super::is_sha(&tree) {
            return Err(format!("git merge-tree printed no tree for {base} and {since}"));
        }
        tree
    } else {
        since.to_owned()
    };
    let (diffed, printed) = run(root, &["diff", "--no-color", "--no-ext-diff", &from, head])?;
    if !diffed {
        return Err(format!("git diff {from} {head} failed"));
    }
    // The delta is text for the lead. A lossy decode would show it other bytes than the PR's,
    // so a delta that is not UTF-8 is reviewed in full, where `diff.patch` keeps git's bytes.
    let Ok(patch) = String::from_utf8(printed) else {
        return Ok(Scope::Full(format!(
            "the change since the last head with a verdict, `{since}`, is not UTF-8 text, so it \
             cannot be shown as a delta"
        )));
    };
    assert!(main_merged || from == since, "without a merge of main, the delta starts at `since`");
    Ok(Scope::Delta { since: since.to_owned(), patch, main_merged })
}

/// True when `older` is an ancestor of `newer`, or is it.
fn ancestor(root: &Path, older: &str, newer: &str) -> Result<bool, String> {
    assert!(super::is_sha(older), "two full SHAs, never options");
    assert!(super::is_sha(newer), "two full SHAs, never options");
    let (is_ancestor, _) = run(root, &["merge-base", "--is-ancestor", older, newer])?;
    Ok(is_ancestor)
}

/// Runs `git <arguments>` in `root`: `(true, stdout)` when it exits 0, and `(false, stdout)`
/// when it says "no": exit 1 (not an ancestor, a merge that conflicts), or 128 from `cat-file
/// -e` (no such commit). The stdout is git's bytes: each caller decodes what it reads, only
/// once the exit code says what the run meant.
///
/// # Errors
///
/// When git cannot start, or exits otherwise.
fn run(root: &Path, arguments: &[&str]) -> Result<(bool, Vec<u8>), String> {
    assert!(!arguments.is_empty(), "git runs a subcommand");
    let output = claims::git_command(root, arguments, &[])
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    let code = output.status.code();
    let missing = arguments.first() == Some(&"cat-file") && code == Some(128);
    match code {
        Some(0) => Ok((true, output.stdout)),
        Some(1) => Ok((false, output.stdout)),
        _ if missing => Ok((false, output.stdout)),
        _ => Err(format!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(test)]
mod tests;
