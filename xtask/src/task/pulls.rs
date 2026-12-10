//! GitHub's pull requests for `check-pr` (ADR-20261129-1827, ADR-20261201-2013), through
//! `gh`: the head of a merge-queue entry. It only reads, as `GH_TOKEN`, in CI the workflow's own
//! read-only token.
//!
//! What GitHub's answers mean is decided by plain functions of its JSON, tested without gh.
//! [`GhProcess`] only runs the program.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::passes::{PullHead, Pulls};
use crate::issue::github::string_at;
use crate::json::{self, Value};

/// The gh calls that [`GitHubPulls`] makes, so that tests can answer them with fixed JSON.
pub trait Api {
    /// Runs `gh <arguments>` and returns what it printed.
    ///
    /// # Errors
    ///
    /// When gh cannot run or fails.
    fn call(&self, arguments: &[&str]) -> Result<String, String>;
}

/// [`Api`] through the gh program, run in the checkout at `root`, which decides the repository.
#[derive(Debug, Clone)]
pub struct GhProcess {
    /// The checkout that gh runs in, which decides the repository.
    root: PathBuf,
}

impl GhProcess {
    /// Runs gh in the checkout at `root`.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        assert!(!root.as_os_str().is_empty(), "gh runs in a checkout");
        Self { root: root.to_path_buf() }
    }
}

impl Api for GhProcess {
    // #[gamma::skip(reason = "only spawns gh; its command and its output's handling are tested")]
    fn call(&self, arguments: &[&str]) -> Result<String, String> {
        assert!(!arguments.is_empty(), "gh runs a command");
        let mut command = Command::new("gh");
        let _: &mut Command = command.args(arguments).current_dir(&self.root).stdin(Stdio::null());
        let output = command
            .output()
            .map_err(|error| format!("cannot run gh: {error}; install the GitHub CLI"))?;
        let ran = if output.status.success() { Ok(output.stdout) } else { Err(&output.stderr[..]) };
        printed(arguments, ran)
    }
}

/// What gh printed when it succeeded, or why `gh <arguments>` failed. `ran` is gh's stdout if
/// it succeeded, and its stderr if it failed.
///
/// # Errors
///
/// When gh failed, or printed something that is not UTF-8.
pub fn printed(arguments: &[&str], ran: Result<Vec<u8>, &[u8]>) -> Result<String, String> {
    match ran {
        Ok(stdout) => String::from_utf8(stdout).map_err(|_| "gh printed invalid UTF-8".to_owned()),
        Err(stderr) => {
            let reason = String::from_utf8_lossy(stderr);
            Err(format!("`gh {}` failed: {}", arguments.join(" "), reason.trim()))
        }
    }
}

/// [`Pulls`] that reads a pull request's head from GitHub's pulls API, with `gh api` through
/// an [`Api`].
#[derive(Clone, Copy)]
pub struct GitHubPulls<'api> {
    /// The API that every request goes through.
    api: &'api dyn Api,
}

/// The API is a trait object without `Debug`, so only the type is named.
impl fmt::Debug for GitHubPulls<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubPulls").finish_non_exhaustive()
    }
}

impl<'api> GitHubPulls<'api> {
    /// Pull requests through `api`.
    #[must_use]
    pub fn new(api: &'api dyn Api) -> Self {
        Self { api }
    }
}

impl Pulls for GitHubPulls<'_> {
    fn head(&self, number: u32) -> Result<PullHead, String> {
        assert!(number > 0, "pull requests are numbered from 1");
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}");
        let text = self.api.call(&["api", &path])?;
        let value = json::parse(&text)
            .map_err(|error| format!("gh printed invalid JSON: {}", error.message))?;
        head_from_json(&value)
    }
}

/// Reads a pull request's head branch and author from GitHub's pulls API.
///
/// A head in another repository is written `<owner>:<branch>`, and one in a deleted repository,
/// which GitHub sends as `head.repo: null`, `(unknown):<branch>`. Anything else that does not name
/// a repository as `<owner>/<name>` is an error, so that `check-pr` never takes an unreadable
/// head for a fork's: a merge-queue entry whose PR GitHub cannot name fails
/// (ADR-20261201-2013, point 2).
///
/// # Errors
///
/// Names the field that is missing, has the wrong type, or is not `<owner>/<name>`.
pub fn head_from_json(pull: &Value) -> Result<PullHead, String> {
    let branch = string_at(pull, &["head", "ref"])?;
    let base = repository_at(pull, &["base", "repo", "full_name"])?;
    let deleted = pull.get("head").and_then(|head| head.get("repo")) == Some(&Value::Null);
    let head =
        if deleted { String::new() } else { repository_at(pull, &["head", "repo", "full_name"])? };
    let author = string_at(pull, &["user", "login"])?;
    let pull_head = PullHead::from_event(&branch, &head, &base, &author);
    assert_eq!(pull_head.branch == branch, head == base, "a bare branch only from this repository");
    Ok(pull_head)
}

/// The repository full name at `path` in `value`: `<owner>/<name>`, both non-empty.
///
/// # Errors
///
/// When the field is not a string of that shape.
fn repository_at(value: &Value, path: &[&str]) -> Result<String, String> {
    let name = string_at(value, path)?;
    let parts = name.split_once('/');
    let valid = parts.is_some_and(|(owner, repository)| {
        !owner.is_empty() && !repository.is_empty() && !repository.contains('/')
    });
    if !valid {
        return Err(format!("GitHub sent `{name}` as `{}`, not `<owner>/<name>`", path.join(".")));
    }
    assert!(name.contains('/'), "an owner, then its repository");
    assert!(!name.starts_with('/'), "an owner, then its repository");
    Ok(name)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{Api, GitHubPulls, head_from_json, printed};
    use crate::json;
    use crate::task::passes::{PullHead, Pulls};

    /// A gh program with a fixed answer, which logs each call.
    struct Fake {
        answer: String,
        calls: RefCell<Vec<String>>,
    }

    impl Api for Fake {
        fn call(&self, arguments: &[&str]) -> Result<String, String> {
            self.calls.borrow_mut().push(arguments.join(" "));
            Ok(self.answer.clone())
        }
    }

    // Goal: a PR's head is read from the pulls API path that names it.
    #[test]
    fn heads_are_read_from_the_pull() {
        let answer = r#"{"user": {"login": "nami-agent[bot]"}, "base": {"repo": {"full_name":
            "o/n"}}, "head": {"ref": "task/a", "repo": {"full_name": "o/n"}}}"#;
        let cli = Fake { answer: answer.to_owned(), calls: RefCell::new(Vec::new()) };
        let head = GitHubPulls::new(&cli).head(9).expect("a head");
        assert_eq!(head.branch, "task/a");
        assert_eq!(cli.calls.borrow().as_slice(), ["api repos/{owner}/{repo}/pulls/9"]);
    }

    // Goal: a head in this repository gives its branch name, and a fork's gives
    // `<owner>:<branch>`, so a fork's `task/<id>` is never this repository's.
    #[test]
    fn heads_name_their_repository() {
        let pull = |head: &str| {
            json::parse(&format!(
                r#"{{"user": {{"login": "nami-agent[bot]"}}, "base": {{"repo": {{"full_name":
                "o/n"}}}}, "head": {{"ref": "task/a", "label": "x:task/a", "repo":
                {head}}}}}"#
            ))
            .expect("the fixture is JSON")
        };
        let own = head_from_json(&pull(r#"{"full_name": "o/n"}"#)).expect("valid");
        let expected =
            PullHead { branch: "task/a".to_owned(), author: "nami-agent[bot]".to_owned() };
        assert_eq!(own, expected);
        let fork = head_from_json(&pull(r#"{"full_name": "x/n"}"#)).expect("valid");
        assert_eq!(fork.branch, "x:task/a");
        let deleted = head_from_json(&pull("null")).expect("valid");
        assert_eq!(deleted.branch, "(unknown):task/a", "a deleted fork is not this repository");
        let gone = json::parse(r#"{"head": {"ref": "b"}}"#).expect("JSON");
        assert!(head_from_json(&gone).is_err(), "no base");
    }

    // Goal: only `head.repo: null` is a deleted fork. A head repository that is missing, or
    // whose name is not a string `<owner>/<name>` with both halves, is an error, never a fork's
    // head, so that `check-pr` cannot let a task PR's queue entry past as one; the base's name
    // is checked the same way (ADR-20261201-2013, point 2).
    #[test]
    fn unreadable_head_repositories_are_errors() {
        let pull = |head: &str| {
            json::parse(&format!(
                r#"{{"user": {{"login": "nami-agent[bot]"}}, "base": {{"repo": {{"full_name":
                "o/n"}}}}, "head": {{"ref": "task/a"{head}}}}}"#
            ))
            .expect("the fixture is JSON")
        };
        let deleted = head_from_json(&pull(r#", "repo": null"#)).expect("a deleted fork");
        assert_eq!(deleted.branch, "(unknown):task/a");
        let cases = [
            ("", "no string at `head.repo.full_name`"),
            (r#", "repo": {}"#, "no string at `head.repo.full_name`"),
            (r#", "repo": {"full_name": null}"#, "no string at `head.repo.full_name`"),
            (r#", "repo": {"full_name": 7}"#, "no string at `head.repo.full_name`"),
            (r#", "repo": "o/n""#, "no string at `head.repo.full_name`"),
        ];
        for name in ["", "n", "/n", "o/", "/", "o/n/x", "o//n"] {
            let head = format!(r#", "repo": {{"full_name": "{name}"}}"#);
            let error = head_from_json(&pull(&head)).expect_err(name);
            assert!(error.contains("as `head.repo.full_name`, not `<owner>/<name>`"), "{error}");
        }
        for (head, reason) in cases {
            let error = head_from_json(&pull(head)).expect_err(head);
            assert!(error.contains(reason), "{head}: {error}");
        }
        let no_base = r#"{"user": {"login": "a"}, "base": {"repo": {"full_name": ""}}, "head":
            {"ref": "task/a", "repo": {"full_name": "o/n"}}}"#;
        let error = head_from_json(&json::parse(no_base).expect("JSON")).expect_err("no base");
        assert!(error.contains("as `base.repo.full_name`, not"), "{error}");
    }

    // Goal: the hand-written `Debug` names the type and marks the API, which has no `Debug`, as
    // left out, without asking GitHub anything.
    #[test]
    fn pulls_debug_names_the_type() {
        let cli = Fake { answer: String::new(), calls: RefCell::new(Vec::new()) };
        let pulls = GitHubPulls::new(&cli);
        assert_eq!(format!("{pulls:?}"), "GitHubPulls { .. }");
        assert_eq!(format!("{pulls:#?}"), "GitHubPulls { .. }", "with no field, `#` adds no lines");
        assert!(cli.calls.borrow().is_empty(), "formatting calls no API");
    }

    // Goal: gh's output is returned only when it succeeded; a failure names the command and
    // what gh said, and output that is not UTF-8 is an error.
    #[test]
    fn gh_output_counts_only_on_success() {
        assert_eq!(printed(&["api", "x"], Ok(b"ok".to_vec())), Ok("ok".to_owned()));
        let failed = printed(&["api", "x"], Err(b" HTTP 404 \n"));
        assert_eq!(failed, Err("`gh api x` failed: HTTP 404".to_owned()));
        let invalid = printed(&["x"], Ok(vec![0xFF]));
        assert_eq!(invalid, Err("gh printed invalid UTF-8".to_owned()), "not UTF-8");
    }
}
