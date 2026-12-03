//! What `cargo xtask queue` needs from GitHub beyond issues: pull requests, their files and
//! comments, the runs and jobs of a workflow, and putting a pull request back in the merge
//! queue.
//!
//! [`Forge`] is what the commands use; [`GitHubCli`] implements it with `gh api`, as whoever
//! `GH_TOKEN` names. Parsing is kept apart from the process calls, so that it is tested on JSON
//! in the shape that GitHub returns.

use crate::issue::github::{
    GitHubCli, is_queued_from_json, optional_string, parse_lines, string_at,
};
use crate::json::{self, Value};
use crate::tidy::ADR_DIRECTORIES;

/// An open pull request: only its number and author are read, never its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    /// Its number: the clash check reads its files by it, and the lower of two numbers keeps an
    /// ADR ID that both pull requests add.
    pub number: u32,
    /// The login of whoever opened it.
    pub author: String,
}

/// One of the files that a pull request changes, from which the clash check learns the ADRs
/// that it adds and removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullFile {
    /// Its path after the change, relative to the repository root.
    pub path: String,
    /// GitHub's status: `added`, `removed`, `modified`, `renamed`, `copied`, ...
    pub status: String,
    /// The path before a rename or copy.
    pub previous: Option<String>,
}

/// A comment on a pull request, with the ID that edits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullComment {
    /// The comment's ID.
    pub identifier: u64,
    /// The login of whoever wrote it.
    pub author: String,
    /// Its Markdown text; the queue's own clash comment is the one by one of the queue's
    /// comment authors that starts with [`MARKER`](super::clashes::MARKER).
    pub body: String,
}

/// A run of a workflow: `queue failed` reads the failed merge-queue run, and the newer runs
/// that may have tested the same pull request again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The run's ID.
    pub identifier: u64,
    /// The ID of the workflow it belongs to.
    pub workflow_id: u64,
    /// The event that started it, such as `merge_group`.
    pub event: String,
    /// `success`, `failure`, ...; `None` while it runs.
    pub conclusion: Option<String>,
    /// The branch it ran on; for the merge queue, `gh-readonly-queue/<base>/pr-<n>-<sha>`.
    pub head_branch: String,
    /// The commit it tested; for the merge queue, the group's base plus its pull requests.
    pub head_sha: String,
    /// The workflow file it ran, such as `.github/workflows/ci.yml`.
    pub path: String,
    /// When it was created, as GitHub writes it: `2026-11-26T08:24:28Z`, which sorts by time.
    pub created_at: String,
}

/// A job of a workflow run. Its name and its steps' names come from the tested tree's workflow
/// file, so they are a PR's text until checked against `main`'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The job's ID, which names its log.
    pub identifier: u64,
    /// The job's name, as the workflow gives it.
    pub name: String,
    /// `success`, `failure`, `cancelled`, ...; `None` while it runs.
    pub conclusion: Option<String>,
    /// The names of its steps that failed, in the order they ran; an issue quotes only those
    /// that `main`'s workflows define.
    pub failed_steps: Vec<String>,
}

/// Where a pull request whose queue run failed stands.
///
/// Merged, closed or queued again decides whether it is still in play, and its author whether
/// agents may push to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullState {
    /// The login of whoever opened it.
    pub author: String,
    /// False once it is closed, whether or not it merged.
    pub is_open: bool,
    /// True once it has merged.
    pub is_merged: bool,
    /// True while it has an entry in the merge queue.
    pub is_queued: bool,
    /// The commit its branch points to; empty when GitHub sent none.
    pub head_sha: String,
    /// Its GraphQL node ID, which the merge queue takes; empty when GitHub sent none.
    pub node_id: String,
}

/// What the queue commands need from GitHub. Every error says what failed.
pub trait Forge {
    /// The file names (not paths) in `docs/design/` and `docs/decisions/` on `branch`.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked.
    fn adr_names_on(&self, branch: &str) -> Result<Vec<String>, String>;

    /// Every open pull request.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are too many.
    fn open_pulls(&self) -> Result<Vec<Pull>, String>;

    /// The files that pull request `number` changes.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are too many.
    fn pull_files(&self, number: u32) -> Result<Vec<PullFile>, String>;

    /// The comments on pull request `number`, oldest first.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are too many.
    fn pull_comments(&self, number: u32) -> Result<Vec<PullComment>, String>;

    /// Posts a comment on pull request `number`.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it or cannot be asked.
    fn post_comment(&self, number: u32, body: &str) -> Result<(), String>;

    /// Replaces the text of comment `comment_id`.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it or cannot be asked.
    fn edit_comment(&self, comment_id: u64, body: &str) -> Result<(), String>;

    /// The workflow run `run_id`.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or does not have it.
    fn run(&self, run_id: u64) -> Result<Run, String>;

    /// The jobs of workflow run `run_id`.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked.
    fn jobs(&self, run_id: u64) -> Result<Vec<Job>, String>;

    /// The log of job `job_id`, as plain text.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or the log has expired.
    fn job_log(&self, job_id: u64) -> Result<String, String>;

    /// The commit messages on `head` that `base` does not have, oldest first.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked.
    fn commit_messages(&self, base: &str, head: &str) -> Result<Vec<String>, String>;

    /// Where pull request `number` stands: open, merged, in the merge queue.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or does not have it.
    fn pull_state(&self, number: u32) -> Result<PullState, String>;

    /// The merge-queue runs created at or after `created_at`, of every workflow.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are too many.
    fn queue_runs_since(&self, created_at: &str) -> Result<Vec<Run>, String>;

    /// The repository as `owner/name`.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked.
    fn repository(&self) -> Result<String, String>;

    /// Puts the pull request whose node ID is `node_id` in the merge queue, only while its head
    /// is still `head` (ADR-20261202-0658).
    ///
    /// # Errors
    ///
    /// When GitHub refuses it: another head, a conflict, a missing approval or permission.
    fn enqueue(&self, node_id: &str, head: &str) -> Result<(), String>;

    /// True when git merges `base` with `head` into exactly the tree of `tested`, in this
    /// checkout ([`super::requeue::merges_to`]).
    ///
    /// # Errors
    ///
    /// When git fails otherwise than with a merge that conflicts.
    fn merges_to(&self, base: &str, head: &str, tested: &str) -> Result<bool, String>;
}

/// Puts a pull request in the merge queue, pinned to its head.
const ENQUEUE_MUTATION: &str = "mutation($id:ID!,$head:GitObjectID!){enqueuePullRequest(input:\
     {pullRequestId:$id,expectedHeadOid:$head}){mergeQueueEntry{id}}}";

/// Reads a pull request from GitHub's pulls API.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn pull_from_json(value: &Value) -> Result<Pull, String> {
    let found = value.get("number").and_then(as_id).and_then(|number| u32::try_from(number).ok());
    let number = found.ok_or("a pull request has no `number`")?;
    Ok(Pull { number, author: string_at(value, &["user", "login"])? })
}

/// Reads one entry of GitHub's pull-request files API.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn pull_file_from_json(value: &Value) -> Result<PullFile, String> {
    let previous = optional_string(value, "previous_filename")?;
    Ok(PullFile {
        path: string_at(value, &["filename"])?,
        status: string_at(value, &["status"])?,
        previous: (!previous.is_empty()).then_some(previous),
    })
}

/// Reads a comment from GitHub's issue-comments API, with its ID.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn pull_comment_from_json(value: &Value) -> Result<PullComment, String> {
    Ok(PullComment {
        identifier: value.get("id").and_then(as_id).ok_or("a comment has no `id`")?,
        author: string_at(value, &["user", "login"])?,
        body: optional_string(value, "body")?,
    })
}

/// Reads a workflow run from GitHub's actions API.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn run_from_json(value: &Value) -> Result<Run, String> {
    let conclusion = optional_string(value, "conclusion")?;
    let created_at = string_at(value, &["created_at"])?;
    if !is_utc_time(&created_at) {
        return Err(format!("GitHub sent `created_at` in an unknown form: `{created_at}`"));
    }
    Ok(Run {
        identifier: value.get("id").and_then(as_id).ok_or("a run has no `id`")?,
        workflow_id: value
            .get("workflow_id")
            .and_then(as_id)
            .ok_or("a run has no `workflow_id`")?,
        event: string_at(value, &["event"])?,
        conclusion: (!conclusion.is_empty()).then_some(conclusion),
        head_branch: string_at(value, &["head_branch"])?,
        head_sha: string_at(value, &["head_sha"])?,
        path: string_at(value, &["path"])?,
        created_at,
    })
}

/// True for `YYYY-MM-DDTHH:MM:SSZ`, the one form in which text order is time order.
fn is_utc_time(text: &str) -> bool {
    let shape = "dddd-dd-ddTdd:dd:ddZ";
    text.len() == shape.len()
        && text.bytes().zip(shape.bytes()).all(|(byte, expected)| match expected {
            b'd' => byte.is_ascii_digit(),
            _ => byte == expected,
        })
}

/// Reads a job from GitHub's actions API.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn job_from_json(value: &Value) -> Result<Job, String> {
    let conclusion = optional_string(value, "conclusion")?;
    let steps = value.get("steps").and_then(Value::as_array).unwrap_or_default();
    let mut failed_steps = Vec::new();
    for step in steps {
        if optional_string(step, "conclusion")? == "failure" {
            failed_steps.push(string_at(step, &["name"])?);
        }
    }
    Ok(Job {
        identifier: value.get("id").and_then(as_id).ok_or("a job has no `id`")?,
        name: string_at(value, &["name"])?,
        conclusion: (!conclusion.is_empty()).then_some(conclusion),
        failed_steps,
    })
}

/// Reads where a pull request stands from GitHub's pulls API (`rest`) and the GraphQL answer
/// to `pullRequest(number:) { mergeQueueEntry { state } }` (`graphql`).
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn pull_state_from_json(rest: &Value, graphql: &Value) -> Result<PullState, String> {
    let is_open = match string_at(rest, &["state"])?.as_str() {
        "open" => true,
        "closed" => false,
        other => return Err(format!("a pull request has the unknown state `{other}`")),
    };
    let is_merged = rest.get("merged").and_then(Value::as_bool).ok_or("no boolean `merged`")?;
    Ok(PullState {
        author: string_at(rest, &["user", "login"])?,
        is_open,
        is_merged,
        is_queued: is_queued_from_json(graphql)?,
        head_sha: rest
            .get("head")
            .map_or(Ok(String::new()), |head| optional_string(head, "sha"))?,
        node_id: optional_string(rest, "node_id")?,
    })
}

/// Reads the full name of a repository, `owner/name`, and checks that it is one: it goes into
/// links in issues, so it may hold nothing but GitHub's name characters.
///
/// # Errors
///
/// When the text is not `owner/name`.
pub fn repository_from_text(text: &str) -> Result<String, String> {
    let name = text.trim();
    let is_part = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    };
    let is_full_name =
        name.split_once('/').is_some_and(|(owner, repo)| is_part(owner) && is_part(repo));
    if !is_full_name {
        return Err(format!("`{name}` is not a repository's `owner/name`"));
    }
    Ok(name.to_owned())
}

/// Reads the `jobs` array of GitHub's run-jobs API.
///
/// # Errors
///
/// When there is no `jobs` array, or a job is broken.
pub fn jobs_from_json(value: &Value) -> Result<Vec<Job>, String> {
    let jobs = value.get("jobs").and_then(Value::as_array).ok_or("GitHub sent no `jobs` array")?;
    jobs.iter().map(job_from_json).collect()
}

/// Reads a JSON array of strings, such as the commit messages that `commit_messages` asks for.
///
/// # Errors
///
/// When the value is not an array of strings.
pub fn strings_from_json(value: &Value) -> Result<Vec<String>, String> {
    let items =
        value.as_array().ok_or_else(|| format!("expected an array, not {}", value.kind()))?;
    let strings: Option<Vec<String>> =
        items.iter().map(|item| item.as_str().map(str::to_owned)).collect();
    strings.ok_or_else(|| "expected an array of strings".to_owned())
}

/// A JSON number that is a positive ID.
fn as_id(value: &Value) -> Option<u64> {
    let Value::Number(digits) = value else {
        return None;
    };
    digits.parse().ok().filter(|parsed| *parsed > 0)
}

/// The JSON that posts or edits a comment whose text is `body`: `{"body": <text>}`.
fn body_request(body: &str) -> String {
    format!("{{\"body\": {}}}", json::quote(body))
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl Forge for GitHubCli {
    fn adr_names_on(&self, branch: &str) -> Result<Vec<String>, String> {
        // `docs/decisions/` may not exist yet, and GitHub answers a missing directory with an
        // error, so only the directories that `docs/` lists are read.
        let docs = format!("repos/{{owner}}/{{repo}}/contents/docs?ref={branch}");
        let listed = parse_lines(&self.api(&[&docs, "--jq", ".[]"], None)?)?;
        let present: Vec<String> =
            listed.iter().map(|entry| string_at(entry, &["path"])).collect::<Result<_, _>>()?;
        let mut names = Vec::new();
        for directory in ADR_DIRECTORIES {
            if !present.iter().any(|path| path == directory) {
                continue;
            }
            let path = format!("repos/{{owner}}/{{repo}}/contents/{directory}?ref={branch}");
            for entry in parse_lines(&self.api(&[&path, "--jq", ".[]"], None)?)? {
                names.push(string_at(&entry, &["name"])?);
            }
        }
        match names.iter().find(|name| name.contains('/')) {
            Some(name) => {
                Err(format!("GitHub listed `{name}` in an ADR directory, not a file name"))
            }
            None => Ok(names),
        }
    }

    fn open_pulls(&self) -> Result<Vec<Pull>, String> {
        let path = "repos/{owner}/{repo}/pulls?state=open&per_page=100";
        self.list(path)?.iter().map(pull_from_json).collect()
    }

    fn pull_files(&self, number: u32) -> Result<Vec<PullFile>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/files?per_page=100");
        self.list(&path)?.iter().map(pull_file_from_json).collect()
    }

    fn pull_comments(&self, number: u32) -> Result<Vec<PullComment>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/comments?per_page=100");
        self.list(&path)?.iter().map(pull_comment_from_json).collect()
    }

    fn post_comment(&self, number: u32, body: &str) -> Result<(), String> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/comments");
        let _: Value =
            self.one(&["--method", "POST", &path, "--input", "-"], Some(&body_request(body)))?;
        Ok(())
    }

    fn edit_comment(&self, comment_id: u64, body: &str) -> Result<(), String> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/comments/{comment_id}");
        let _: Value =
            self.one(&["--method", "PATCH", &path, "--input", "-"], Some(&body_request(body)))?;
        Ok(())
    }

    fn run(&self, run_id: u64) -> Result<Run, String> {
        run_from_json(
            &self.one(&[&format!("repos/{{owner}}/{{repo}}/actions/runs/{run_id}")], None)?,
        )
    }

    fn jobs(&self, run_id: u64) -> Result<Vec<Job>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/actions/runs/{run_id}/jobs?per_page=100");
        jobs_from_json(&self.one(&[&path], None)?)
    }

    fn job_log(&self, job_id: u64) -> Result<String, String> {
        // Our logs are coloured (`CARGO_TERM_COLOR: always`); gh refuses escapes unless told.
        let path = format!("repos/{{owner}}/{{repo}}/actions/jobs/{job_id}/logs");
        self.api(&["--allow-escape-sequences", &path], None)
    }

    fn pull_state(&self, number: u32) -> Result<PullState, String> {
        let rest = self.one(&[&format!("repos/{{owner}}/{{repo}}/pulls/{number}")], None)?;
        pull_state_from_json(&rest, &self.queue_entry(number)?)
    }

    fn queue_runs_since(&self, created_at: &str) -> Result<Vec<Run>, String> {
        assert!(is_utc_time(created_at), "a run's creation time is `YYYY-MM-DDTHH:MM:SSZ`");
        let path = format!(
            "repos/{{owner}}/{{repo}}/actions/runs?event=merge_group&created=%3E%3D{created_at}\
             &per_page=100"
        );
        let runs = self.api(&["--paginate", &path, "--jq", ".workflow_runs[]"], None)?;
        parse_lines(&runs)?.iter().map(run_from_json).collect()
    }

    fn repository(&self) -> Result<String, String> {
        repository_from_text(&self.api(&["repos/{owner}/{repo}", "--jq", ".full_name"], None)?)
    }

    fn commit_messages(&self, base: &str, head: &str) -> Result<Vec<String>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/compare/{base}...{head}?per_page=100");
        strings_from_json(&self.one(&[&path, "--jq", "[.commits[].commit.message]"], None)?)
    }

    fn enqueue(&self, node_id: &str, head: &str) -> Result<(), String> {
        let query = format!("query={ENQUEUE_MUTATION}");
        let (node_line, expected) = (format!("id={node_id}"), format!("head={head}"));
        let answer =
            self.one(&["graphql", "-f", &query, "-f", &node_line, "-f", &expected], None)?;
        let path = ["data", "enqueuePullRequest", "mergeQueueEntry", "id"];
        let entry = path.iter().try_fold(&answer, |inner, key| inner.get(key));
        if entry.and_then(Value::as_str).is_some_and(|queued| !queued.is_empty()) {
            return Ok(());
        }
        Err(format!("GitHub put no queue entry for {node_id} at {head}"))
    }

    fn merges_to(&self, base: &str, head: &str, tested: &str) -> Result<bool, String> {
        super::requeue::merges_to(self.root(), base, head, tested)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Job, PullFile, PullState, job_from_json, jobs_from_json, pull_comment_from_json,
        pull_file_from_json, pull_from_json, pull_state_from_json, repository_from_text,
        run_from_json, strings_from_json,
    };
    use crate::json::{Value, parse};

    /// A job as GitHub's run-jobs API returns it, trimmed to the fields that matter.
    const JOB: &str = r#"{"id": 5123456789, "name": "gate", "conclusion": "failure",
        "html_url": "https://github.com/o/r/actions/runs/1/job/5123456789",
        "steps": [{"name": "Set up job", "conclusion": "success"},
                  {"name": "just check-full", "conclusion": "failure"},
                  {"name": "Post", "conclusion": null}]}"#;

    // Goal: pull requests, their files and their comments are read with the fields that the
    // clash check needs; a missing previous name is `None`, and broken entries are errors.
    #[test]
    fn pulls_files_and_comments_are_read() {
        let parsed = parse(r#"{"number": 45, "user": {"login": "nami-agent[bot]"}, "title": "x"}"#);
        let pull = pull_from_json(&parsed.unwrap()).expect("a pull request");
        assert_eq!((pull.number, pull.author.as_str()), (45, "nami-agent[bot]"));
        assert!(
            pull_from_json(&parse(r#"{"number": 0, "user": {"login": "a"}}"#).unwrap())
                .expect_err("number 0")
                .contains("`number`")
        );
        assert!(
            pull_from_json(&parse(r#"{"number": 4294967296, "user": {"login": "a"}}"#).unwrap())
                .is_err()
        );

        let renamed_text = r#"{"filename": "docs/design/0023-x.md", "status": "renamed",
            "previous_filename": "docs/design/0022-x.md"}"#;
        let renamed = pull_file_from_json(&parse(renamed_text).unwrap()).expect("a renamed file");
        assert_eq!(
            renamed,
            PullFile {
                path: "docs/design/0023-x.md".to_owned(),
                status: "renamed".to_owned(),
                previous: Some("docs/design/0022-x.md".to_owned()),
            }
        );
        let added = parse(r#"{"filename": "a.md", "status": "added"}"#).unwrap();
        assert_eq!(pull_file_from_json(&added).unwrap().previous, None);
        assert!(pull_file_from_json(&parse(r#"{"status": "added"}"#).unwrap()).is_err());

        let comment_text =
            r#"{"id": 9876543210, "user": {"login": "github-actions[bot]"}, "body": "b"}"#;
        let comment = pull_comment_from_json(&parse(comment_text).unwrap()).expect("a comment");
        assert_eq!(
            (comment.identifier, comment.author.as_str()),
            (9_876_543_210, "github-actions[bot]")
        );
        let no_id = parse(r#"{"user": {"login": "a"}, "body": "b"}"#).unwrap();
        assert!(pull_comment_from_json(&no_id).expect_err("no id").contains("`id`"));
    }

    // Goal: a run is read with its IDs, event, conclusion, branch, commit and creation time; a
    // run still in progress has no conclusion, and a time in another form is an error, because
    // newer runs are found by comparing the text.
    #[test]
    fn runs_are_read() {
        let text = r#"{"id": 45782890699, "workflow_id": 429670223, "event": "merge_group",
            "conclusion": "failure", "head_branch": "gh-readonly-queue/main/pr-51-abc",
            "head_sha": "abc", "created_at": "2026-11-26T08:24:28Z",
            "path": ".github/workflows/ci.yml",
            "html_url": "https://github.com/o/r/actions/runs/7"}"#;
        let run = run_from_json(&parse(text).unwrap()).expect("a run");
        assert_eq!((run.identifier, run.workflow_id), (45_782_890_699, 429_670_223));
        assert_eq!(run.path, ".github/workflows/ci.yml");
        assert_eq!(run.event, "merge_group");
        assert_eq!(run.conclusion.as_deref(), Some("failure"));
        assert_eq!(
            (run.head_branch.as_str(), run.head_sha.as_str()),
            ("gh-readonly-queue/main/pr-51-abc", "abc")
        );
        assert_eq!(run.created_at, "2026-11-26T08:24:28Z");
        let running = text.replace("\"failure\"", "null");
        assert_eq!(run_from_json(&parse(&running).unwrap()).unwrap().conclusion, None);
        for (from, target, expected) in [
            ("\"head_sha\"", "\"sha\"", "head_sha"),
            ("\"id\": 45782890699, ", "", "`id`"),
            ("\"workflow_id\": 429670223", "\"workflow_id\": 0", "`workflow_id`"),
            ("08:24:28Z", "08:24:28.5Z", "unknown form"),
            ("08:24:28Z", "08:24:28+01", "unknown form"),
            ("2026-11-26T", "2026-11-26 ", "unknown form"),
            ("2026-11-26T", "2026-1x-26T", "unknown form"),
        ] {
            let broken = text.replace(from, target);
            let error = run_from_json(&parse(&broken).unwrap()).expect_err(&broken);
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }

    // Goal: a pull request is open, merged or queued as GitHub's two APIs say; a missing queue
    // field or an unknown state is an error, never "not queued".
    #[test]
    fn pull_states_are_read() {
        let rest =
            parse(r#"{"state": "open", "merged": false, "user": {"login": "nami-agent[bot]"}}"#)
                .unwrap();
        let answer = |entry: &str| {
            parse(&format!(
                "{{\"data\": {{\"repository\": {{\"pullRequest\": {{\"mergeQueueEntry\": \
                 {entry}}}}}}}}}"
            ))
            .unwrap()
        };
        let queued = answer(r#"{"state": "QUEUED"}"#);
        let free = answer("null");
        let state = |pull: &Value, graphql| pull_state_from_json(pull, graphql);
        assert_eq!(
            state(&rest, &queued),
            Ok(PullState {
                author: "nami-agent[bot]".to_owned(),
                is_open: true,
                is_merged: false,
                is_queued: true,
                head_sha: String::new(),
                node_id: String::new(),
            })
        );
        assert!(!state(&rest, &free).unwrap().is_queued);
        let with_head = parse(
            r#"{"state": "open", "merged": false, "user": {"login": "a"}, "node_id": "PR_x",
            "head": {"sha": "0123456789abcdef0123456789abcdef01234567"}}"#,
        )
        .unwrap();
        let read = state(&with_head, &free).unwrap();
        let pinned = (read.head_sha.as_str(), read.node_id.as_str());
        assert_eq!(pinned, ("0123456789abcdef0123456789abcdef01234567", "PR_x"));
        let merged_pull = parse(r#"{"state": "closed", "merged": true, "user": {"login": "a"}}"#);
        let merged = state(&merged_pull.unwrap(), &free).unwrap();
        assert!(!merged.is_open, "{merged:?}");
        assert!(merged.is_merged, "{merged:?}");
        let empty = parse(r#"{"data": {"repository": {"pullRequest": {}}}}"#).unwrap();
        assert!(state(&rest, &empty).expect_err("no entry").contains("mergeQueueEntry"));
        let draft = parse(r#"{"state": "draft", "merged": false, "user": {"login": "a"}}"#);
        assert!(state(&draft.unwrap(), &free).expect_err("state").contains("`draft`"));
        let no_merged = parse(r#"{"state": "open", "user": {"login": "a"}}"#).unwrap();
        assert!(state(&no_merged, &free).expect_err("merged").contains("`merged`"));
    }

    // Goal: a repository name goes into links only as `owner/name` in GitHub's name characters.
    #[test]
    fn repository_names_are_checked() {
        assert_eq!(repository_from_text("namicfd/nami\n"), Ok("namicfd/nami".to_owned()));
        assert_eq!(repository_from_text("a-b_c.d/e.f-g_h"), Ok("a-b_c.d/e.f-g_h".to_owned()));
        for bad in ["nami", "/nami", "namicfd/", "a/b/c", "a/b c", "a/b)[x](y", "a/`b`"] {
            assert!(repository_from_text(bad).is_err(), "{bad}");
        }
    }

    // Goal: a job is read with the names of its failed steps only; a job list without `jobs` is
    // an error.
    #[test]
    fn jobs_are_read() {
        let job = job_from_json(&parse(JOB).unwrap()).expect("a job");
        assert_eq!(
            job,
            Job {
                identifier: 5_123_456_789,
                name: "gate".to_owned(),
                conclusion: Some("failure".to_owned()),
                failed_steps: vec!["just check-full".to_owned()],
            }
        );
        let list = parse(&format!("{{\"total_count\": 1, \"jobs\": [{JOB}]}}")).unwrap();
        assert_eq!(jobs_from_json(&list).expect("one job").len(), 1);
        assert!(jobs_from_json(&parse("{}").unwrap()).expect_err("no jobs").contains("`jobs`"));
        let unnamed = JOB.replace("\"name\": \"just check-full\", ", "");
        assert!(job_from_json(&parse(&unnamed).unwrap()).is_err(), "a failed step without a name");
        let no_steps = parse(r#"{"id": 1, "name": "g", "conclusion": null, "html_url": "u"}"#);
        assert_eq!(job_from_json(&no_steps.unwrap()).unwrap().failed_steps, Vec::<String>::new());
    }

    // Goal: a comment's request body is a JSON object whose `body` is the text, quotes and line
    // breaks included.
    #[test]
    fn comment_requests_carry_the_text() {
        let request = parse(&super::body_request("say \"hi\"\nthen go")).expect("valid JSON");
        let body = request.get("body").and_then(Value::as_str);
        assert_eq!(body, Some("say \"hi\"\nthen go"));
        assert_eq!(request.as_object().map(<[_]>::len), Some(1), "only the body");
    }

    // Goal: commit messages arrive as a JSON array of strings; anything else is an error.
    #[test]
    fn strings_are_read() {
        let messages = strings_from_json(&parse(r#"["a (#1)\n\nbody", "b (#2)"]"#).unwrap());
        assert_eq!(messages, Ok(vec!["a (#1)\n\nbody".to_owned(), "b (#2)".to_owned()]));
        assert!(
            strings_from_json(&parse("{}").unwrap()).expect_err("object").contains("an object")
        );
        assert!(strings_from_json(&parse("[1]").unwrap()).is_err(), "not a string");
    }
}
