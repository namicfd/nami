//! A pull request that the merge queue dropped for a transient infrastructure failure goes back
//! in once, at the same head.
//!
//! That is ADR-0009's "infrastructure failures ... are retried, automatically and once"
//! (ADR-20261202-0658).
//!
//! The failure is transient only when every failed job's log has a line with one of the
//! [`MARKERS`]: lines that the workflows print only when GitHub's infrastructure, not a check,
//! failed the job, never a raw error that a job may print and then recover from. A merge-queue
//! run runs the tested commit's workflows, which carry the PR's own changes (ADR-0023), so a
//! PR can print a marker in its own failing job: that buys it one more run at the same head,
//! and no more. The
//! re-queue is pinned to the head that the merge group tested: git's merge of the group's base
//! with the PR's current head must give the tested tree exactly ([`merges_to`]), and the
//! enqueue names that head, so a push in between refuses it. Each head is re-queued at most
//! once: the CI app's comment on the PR records it ([`comment`], [`earlier`]). Anything that
//! cannot be shown leaves the failure to the issue that `queue failed` files, as before.

use std::path::Path;
use std::process::Command;

use super::forge::PullComment;
use crate::issue::trust::CI_LOGIN;
use crate::task::claims;

/// The transient failures, as the text that a printed log line starts with.
///
/// The text comes right after the timestamp that GitHub puts in front of every line. A log is text
/// that the PR's run printed, so a PR could print a marker itself: that buys it one more run of the
/// queue at the same head, and no more.
pub const MARKERS: [&str; 1] = [
    // `guardrails.yml`'s step "The pull request's mutation evidence (merge group)" prints this
    // when GitHub's artifact egress limit refused every download it tried (`HTTP 503: 503
    // Egress is over the account limit.`; ADR-20261202-0658 records the run), so the ratchet
    // had no evidence to judge. Not the raw 503 line: the step tries older runs after a
    // refused download, and a job that found evidence after all can fail for a real reason.
    "ratchet: transient: the artifact egress limit refused every download",
];

/// The start of the CI app's re-queue comment, which records the head and the merge group.
pub const COMMENT_MARKER: &str = "<!-- nami-requeue";

/// True when a line of `log` prints one of the [`MARKERS`].
///
/// After GitHub's timestamp, if the line has one, its text starts with the marker. A line of a
/// step's script, which GitHub's log shows before the step runs, starts with the command (`echo
/// "...`), its indentation or a colour code instead, so a marker that is only written in a script
/// never counts.
#[must_use]
pub fn is_transient(log: &str) -> bool {
    log.lines().any(|line| {
        let text = printed_text(line);
        MARKERS.iter().any(|marker| text.starts_with(marker))
    })
}

/// The text of a job log's `line` after GitHub's timestamp (`2026-12-01T16:25:12.1464606Z `),
/// or the whole line when it has none.
fn printed_text(line: &str) -> &str {
    let Some((first, rest)) = line.split_once(' ') else { return line };
    let is_time = first.len() >= 20
        && first.ends_with('Z')
        && first.as_bytes().get(4) == Some(&b'-')
        && first.as_bytes().get(10) == Some(&b'T');
    if is_time { rest } else { line }
}

/// The CI app's comment on PR `pull` once it has re-queued `head`.
///
/// It follows the failed run `run` of the merge group whose tested commit is `group`, and is the
/// record that stops every later re-queue of `head`. Only numbers and fixed words: nothing that
/// the PR wrote.
#[must_use]
pub fn comment(pull: u32, run: u64, head: &str, group: &str) -> String {
    assert!(is_sha(head), "full SHAs only");
    assert!(is_sha(group), "full SHAs only");
    let text = format!(
        "{COMMENT_MARKER} head={head} group={group} -->\nThe merge queue dropped #{pull} \
         because run {run} failed on a transient infrastructure error (GitHub's artifact \
         egress limit), not on a check's verdict. `nami-ci[bot]` re-queued it once, at the \
         same head `{head}` (ADR-0009, ADR-20261202-0658). If the queue drops this head \
         again, the failure is filed as an issue, as any other.\n"
    );
    text
}

/// The tested commit of the merge group after which the CI app re-queued `head` before, if it
/// did: read from its own comments among `comments` only.
#[must_use]
pub fn earlier(comments: &[PullComment], head: &str) -> Option<String> {
    assert!(is_sha(head), "a full SHA");
    let prefix = format!("{COMMENT_MARKER} head={head} group=");
    comments
        .iter()
        .filter(|comment| comment.author == CI_LOGIN)
        .filter_map(|comment| comment.body.strip_prefix(&prefix))
        .find_map(|rest| rest.get(..40).filter(|group| is_sha(group)).map(str::to_owned))
}

/// True when `text` is a full commit SHA: 40 lowercase hexadecimal digits, never an option.
#[must_use]
pub fn is_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// True when git, in the checkout at `root`, merges `base` with `head` into exactly the tree of
/// `tested`: the merge group tested `head`. It fetches the three commits from `origin` first.
///
/// # Errors
///
/// When a commit is not a full SHA, or git fails otherwise than with a merge that conflicts.
pub fn merges_to(root: &Path, base: &str, head: &str, tested: &str) -> Result<bool, String> {
    if ![base, head, tested].iter().all(|commit| is_sha(commit)) {
        return Err(format!("not three full SHAs: {base} {head} {tested}"));
    }
    let (fetched, _) = git(root, &["fetch", "--quiet", "--no-tags", "origin", base, head, tested])?;
    if !fetched {
        return Err(format!("git could not fetch {base}, {head} and {tested}"));
    }
    let (clean, printed) = git(root, &["merge-tree", "--write-tree", base, head])?;
    if !clean {
        return Ok(false);
    }
    let merged = printed.lines().next().unwrap_or_default().trim().to_owned();
    let (_, tree) = git(root, &["rev-parse", "--verify", &format!("{tested}^{{tree}}")])?;
    if !is_sha(&merged) || !is_sha(tree.trim()) {
        return Err(format!("git printed no tree ID: `{merged}`, `{}`", tree.trim()));
    }
    Ok(merged == tree.trim())
}

/// The command `git <arguments>` in `root`, without the filing token in its environment: every
/// read leaves it out (ADR-0023, rule 2). git needs no token here; it fetches as nobody.
fn git_command(root: &Path, arguments: &[&str]) -> Command {
    let mut command = claims::git_command(root, arguments, &[]);
    let _: &mut Command = command.env_remove(super::FILING_TOKEN);
    let removed =
        command.get_envs().any(|(name, value)| name == super::FILING_TOKEN && value.is_none());
    assert!(removed, "git never sees the filing token");
    command
}

/// Runs `git <arguments>` in `root` ([`git_command`]): `(true, stdout)` on exit 0, `(false,
/// stdout)` on exit 1 (a merge that conflicts).
///
/// # Errors
///
/// When git cannot start, exits otherwise, or prints what is not UTF-8.
fn git(root: &Path, arguments: &[&str]) -> Result<(bool, String), String> {
    let output = git_command(root, arguments)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    let stdout = String::from_utf8(output.stdout)
        .map_err(|_| format!("git {} printed invalid UTF-8", arguments.join(" ")))?;
    match output.status.code() {
        Some(0) => Ok((true, stdout)),
        Some(1) => Ok((false, stdout)),
        _ => Err(format!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(test)]
mod tests;
