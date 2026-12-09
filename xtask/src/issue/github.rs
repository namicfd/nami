//! GitHub issues through the `gh` command line (ADR-0021).
//!
//! [`GitHub`] is what the commands use. [`GitHubCli`] implements it by running `gh api` in the
//! checkout, so it acts as whoever `GH_TOKEN` names, and `{owner}/{repo}` is the checkout's
//! GitHub repository. Tests implement the trait with fixed data. Parsing is kept apart from the
//! process calls, so that it is tested on JSON in the shape that GitHub returns.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, io};

use crate::json::{self, Value};
use crate::task::claims;

/// Most entries one listing may return. A longer list is an error, not truncated.
pub const LIST_MAX: usize = 2_000;

/// One issue or pull request: GitHub's issues API returns both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// The number after `#`, from 1, in the one sequence that issues and pull requests share.
    pub number: u32,
    /// Its one-line title, which `issue file` compares when it looks for duplicates.
    pub title: String,
    /// The login of whoever opened it.
    pub author: String,
    /// False once it is closed: agents then neither work on it nor count it as a duplicate.
    pub is_open: bool,
    /// True for a pull request, which the issues API lists too and agents never read as an issue.
    pub is_pull_request: bool,
    /// The names of its labels, such as its kind and `needs-decision`.
    pub labels: Vec<String>,
    /// Its description; empty if it has none.
    pub body: String,
}

/// A comment on an issue, as the issue-comments API returns it; agents see only those by
/// trusted authors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// Its REST `id`, which [`Edits`] names it by.
    pub identifier: u64,
    /// The login of whoever wrote it.
    pub author: String,
    /// Its Markdown text; empty if it has none.
    pub body: String,
    /// When it was posted, which places it among the issue's label events.
    pub created_at: Timestamp,
    /// When its text last changed: `created_at` if it never did.
    pub updated_at: Timestamp,
}

/// Most comments whose edits [`Edits`] reads: the latest ones, which GraphQL returns in one
/// page. An older comment's edits are unknown, so agents leave it out.
pub const EDITED_COMMENTS_MAX: usize = 100;

/// Who last changed a text on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Editor {
    /// A login as the REST API writes it: a GitHub App's ends in `[bot]`.
    Login(String),
    /// GitHub names nobody, as for a deleted account, or its two records of the last edit
    /// disagree. Nobody vouches for the text.
    Unknown,
    /// The text was edited, and what GitHub holds now is not the text that was read: it changed
    /// after it was read, so whoever edited it last does not vouch for what was read.
    Changed,
}

/// Who last changed the text of an issue and of its latest comments (ADR-0021).
///
/// Anyone with `issues: write` can edit any issue or comment, and its author stays the same,
/// so the author alone does not say whose words the text is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edits {
    /// Who last renamed the issue, or `None` if its title is the one it was opened with.
    pub title: Option<Editor>,
    /// Who last edited the issue's body, or `None` if nobody did.
    pub body: Option<Editor>,
    /// The latest comments, at most [`EDITED_COMMENTS_MAX`], by REST `id`, each with who last
    /// edited it, or `None` if nobody did. A comment not listed has edits nobody read.
    pub comments: Vec<(u64, Option<Editor>)>,
}

/// A label that someone added to an issue or removed from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelEvent {
    /// The name of the label, such as `needs-decision`.
    pub label: String,
    /// The login of whoever added or removed it.
    pub actor: String,
    /// True if it was added, false if it was removed.
    pub added: bool,
    /// When it happened, which places it among the issue's comments.
    pub created_at: Timestamp,
}

/// A time as GitHub's REST API writes it: `2026-11-26T08:24:28Z`, in UTC, to the second. In
/// this one fixed-width form, the order of the text is the order of time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(String);

impl Timestamp {
    /// Reads a time in GitHub's form.
    ///
    /// # Errors
    ///
    /// Any other form, such as one with fractions of a second or another time zone.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bytes = text.as_bytes();
        let is_clock = bytes.len() == 20
            && bytes.iter().enumerate().skip(10).all(|(position, byte)| match position {
                10 => *byte == b'T',
                13 | 16 => *byte == b':',
                19 => *byte == b'Z',
                _ => byte.is_ascii_digit(),
            });
        let is_day = text.get(..10).is_some_and(super::decision::is_date);
        if !(is_clock && is_day) {
            return Err(format!("`{text}` is not a time in the form 2026-11-26T08:24:28Z"));
        }
        Ok(Self(text.to_owned()))
    }

    /// The time as GitHub wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The day, `YYYY-MM-DD`, in UTC.
    #[must_use]
    pub fn day(&self) -> &str {
        self.0.get(..10).expect("`parse` checked that a time starts with its day")
    }
}

/// What the issue commands need from GitHub. Every error says what failed.
pub trait GitHub {
    /// The issue or pull request with this number.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or does not have it.
    fn issue(&self, number: u32) -> Result<Issue, String>;

    /// Every open issue and pull request, oldest first.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are more than [`LIST_MAX`].
    fn open_issues(&self) -> Result<Vec<Issue>, String>;

    /// The comments on an issue, oldest first.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are more than [`LIST_MAX`].
    fn comments(&self, number: u32) -> Result<Vec<Comment>, String>;

    /// The labels added to and removed from an issue, oldest first.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are more than [`LIST_MAX`] events.
    fn label_events(&self, number: u32) -> Result<Vec<LabelEvent>, String>;

    /// Who last changed the text of the issue `read` and of its latest comments, `comments`
    /// being those that were read. Call it after they were read: the editors come with the
    /// texts they vouch for, and an edited text that is no longer what was read is
    /// [`Editor::Changed`], but an unedited one is not compared, which is safe only because it
    /// was unedited when it was read too (ADR-20261203-2138).
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or answers in another shape: the edits are then unknown,
    /// and agents do not read the issue.
    fn edits(&self, read: &Issue, comments: &[Comment]) -> Result<Edits, String>;

    /// Opens an issue and returns its number.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it or cannot be asked.
    fn create(&self, title: &str, body: &str, labels: &[&str]) -> Result<u32, String>;

    /// Posts a comment on an issue and returns it as GitHub stored it: author and times.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it or cannot be asked, or answers without a comment.
    fn comment(&self, number: u32, body: &str) -> Result<Comment, String>;

    /// Removes a label from an issue.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it, the issue does not have the label, or GitHub cannot be asked.
    fn remove_label(&self, number: u32, label: &str) -> Result<(), String>;

    /// The names of the repository's labels.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are more than [`LIST_MAX`].
    fn repository_labels(&self) -> Result<Vec<String>, String>;

    /// True while pull request `number` has an entry in the merge queue.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or does not have it.
    fn is_queued(&self, number: u32) -> Result<bool, String>;

    /// True if pull request `number`'s head branch is in this repository, not in a fork; false
    /// also when its head repository is gone.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or does not have it.
    fn head_is_here(&self, number: u32) -> Result<bool, String>;
}

/// Whether a pull request, in the shape of GitHub's pulls API, has its head branch in its base
/// repository. A head repository that GitHub sends as `null`, because it was deleted, is not.
///
/// # Errors
///
/// When the answer has no base repository's name.
pub fn head_is_here_from_json(pull: &Value) -> Result<bool, String> {
    let base = string_at(pull, &["base", "repo", "full_name"])?;
    let head = string_at(pull, &["head", "repo", "full_name"]).ok();
    Ok(head.is_some_and(|name| name == base))
}

/// Reads an issue or pull request in the shape of GitHub's issues API.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn issue_from_json(value: &Value) -> Result<Issue, String> {
    let number = value.get("number").and_then(as_number).ok_or("an issue has no `number`")?;
    let state = string_at(value, &["state"])?;
    let is_open = match state.as_str() {
        "open" => true,
        "closed" => false,
        other => return Err(format!("issue #{number} has the unknown state `{other}`")),
    };
    let label_array = value.get("labels").and_then(Value::as_array);
    let label_values =
        label_array.ok_or_else(|| format!("issue #{number} has no `labels` array"))?;
    let labels: Option<Vec<String>> = label_values
        .iter()
        .map(|label| label.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let issue = Issue {
        number,
        title: string_at(value, &["title"])?,
        author: string_at(value, &["user", "login"])?,
        is_open,
        is_pull_request: value.get("pull_request").is_some_and(|field| *field != Value::Null),
        labels: labels.ok_or_else(|| format!("issue #{number} has a label without a name"))?,
        body: optional_string(value, "body")?,
    };
    assert!(issue.number > 0, "GitHub numbers issues from 1");
    Ok(issue)
}

/// Reads a comment in the shape of GitHub's issue-comments API.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn comment_from_json(value: &Value) -> Result<Comment, String> {
    let digits = match value.get("id") {
        Some(Value::Number(digits)) => Some(digits.as_str()),
        _ => None,
    };
    let comment_id = digits.and_then(comment_id_of).ok_or("a comment has no `id`")?;
    let comment = Comment {
        identifier: comment_id,
        author: string_at(value, &["user", "login"])?,
        body: optional_string(value, "body")?,
        created_at: timestamp_at(value, "created_at")?,
        updated_at: timestamp_at(value, "updated_at")?,
    };
    if comment.updated_at < comment.created_at {
        return Err("GitHub sent a comment that changed before it was posted".to_owned());
    }
    Ok(comment)
}

/// Reads one entry of GitHub's issue-events API: a label event, or `None` for any other event.
///
/// # Errors
///
/// Names the field that is missing or has the wrong type.
pub fn label_event_from_json(value: &Value) -> Result<Option<LabelEvent>, String> {
    let added = match string_at(value, &["event"])?.as_str() {
        "labeled" => true,
        "unlabeled" => false,
        _ => return Ok(None),
    };
    // GitHub reports a deleted account as a null actor. It is nobody's decision.
    let actor = match value.get("actor") {
        Some(Value::Null) | None => "ghost".to_owned(),
        Some(_) => string_at(value, &["actor", "login"])?,
    };
    let label = string_at(value, &["label", "name"])?;
    Ok(Some(LabelEvent { label, actor, added, created_at: timestamp_at(value, "created_at")? }))
}

/// What [`Edits`] are read with: who last edited the issue's body and each of its latest
/// comments, by `editor` and by the newest of `userContentEdits`, which GitHub lists newest
/// first, and who last renamed it; and in the same answer, the texts that they vouch for.
/// `$number` must be an issue, not a pull request.
const EDITS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) { \
     repository(owner: $owner, name: $name) { issue(number: $number) { \
     title body lastEditedAt editor { __typename login } \
     userContentEdits(first: 1) { nodes { editor { __typename login } } } \
     timelineItems(itemTypes: [RENAMED_TITLE_EVENT], last: 1) { \
     nodes { ... on RenamedTitleEvent { actor { __typename login } } } } \
     comments(last: 100) { nodes { fullDatabaseId body lastEditedAt \
     editor { __typename login } \
     userContentEdits(first: 1) { nodes { editor { __typename login } } } } } } } }";

/// Reads [`Edits`] from GitHub's answer to [`EDITS_QUERY`].
///
/// They vouch for the issue `read` and the comments `comments` as they were read: an edited
/// text that the answer holds otherwise changed after it was read, and is [`Editor::Changed`].
///
/// # Errors
///
/// Names the field that is missing or has the wrong type, or says that a comment came twice:
/// the edits are then unknown.
pub fn edits_from_json(
    graphql: &Value,
    read: &Issue,
    comments: &[Comment],
) -> Result<Edits, String> {
    // A field that failed comes back `null` beside an `errors` member, and a `null`
    // `lastEditedAt` would read as never edited.
    if graphql.get("errors").is_some_and(|errors| *errors != Value::Null) {
        return Err("GitHub answered with errors".to_owned());
    }
    let path = ["data", "repository", "issue"];
    let found = path.iter().try_fold(graphql, |inner, key| inner.get(key));
    let issue = found
        .filter(|issue| **issue != Value::Null)
        .ok_or_else(|| format!("GitHub sent no `{}`", path.join(".")))?;
    let renamed = match array_at(issue, &["timelineItems", "nodes"])? {
        [] => None,
        [rename] => Some(editor_at(rename, "actor")?),
        _ => return Err("GitHub sent more than the last rename".to_owned()),
    };
    let title = as_read(renamed, &string_at(issue, &["title"])?, &read.title);
    let body = as_read(last_edit(issue)?, &string_at(issue, &["body"])?, &read.body);
    let nodes = array_at(issue, &["comments", "nodes"])?;
    if nodes.len() > EDITED_COMMENTS_MAX {
        return Err(format!("GitHub sent {} comments, more than one page", nodes.len()));
    }
    let read_comments: Result<Vec<(u64, Option<Editor>)>, String> = nodes
        .iter()
        .map(|node| {
            let digits = node.get("fullDatabaseId").and_then(Value::as_str);
            let comment_id =
                digits.and_then(comment_id_of).ok_or("a comment has no `fullDatabaseId`")?;
            let (edit, now) = (last_edit(node)?, string_at(node, &["body"])?);
            let was = comments.iter().find(|comment| comment.identifier == comment_id);
            Ok((comment_id, was.map_or(edit.clone(), |comment| as_read(edit, &now, &comment.body))))
        })
        .collect();
    let listed = read_comments?;
    let unique: BTreeSet<u64> = listed.iter().map(|&(comment_id, _)| comment_id).collect();
    if unique.len() != listed.len() {
        return Err("GitHub sent a comment twice".to_owned());
    }
    Ok(Edits { title, body, comments: listed })
}

/// `edit`, the last edit of a text, unless the text was edited and is `now` not what was
/// `read`: then it changed after it was read, and is [`Editor::Changed`]. A text that nobody
/// edited is the one it was written with, so it is still what was read.
fn as_read(edit: Option<Editor>, now: &str, read: &str) -> Option<Editor> {
    assert_ne!(edit, Some(Editor::Changed), "GitHub's answer names editors, never a change");
    let changed = edit.is_some() && now != read;
    if changed { Some(Editor::Changed) } else { edit }
}

/// Who last edited the body of `node`, an issue or a comment, or `None` if nobody did. Its
/// `editor` and the newest of its `userContentEdits` must name the same editor; otherwise, or
/// if either names nobody, it is [`Editor::Unknown`].
fn last_edit(node: &Value) -> Result<Option<Editor>, String> {
    match node.get("lastEditedAt") {
        Some(Value::Null) => return Ok(None),
        Some(Value::String(_)) => {}
        _ => return Err("GitHub sent no `lastEditedAt`".to_owned()),
    }
    let editor = editor_at(node, "editor")?;
    let recorded = match array_at(node, &["userContentEdits", "nodes"])? {
        [newest, ..] => editor_at(newest, "editor")?,
        [] => Editor::Unknown,
    };
    Ok(Some(if editor == recorded { editor } else { Editor::Unknown }))
}

/// The editor in the field `key` of `node`. GraphQL writes a GitHub App's login without the
/// `[bot]` that REST adds, so it is added back; `null`, a deleted account, is nobody.
fn editor_at(node: &Value, key: &str) -> Result<Editor, String> {
    let actor = node.get(key).ok_or_else(|| format!("GitHub sent no `{key}`"))?;
    if *actor == Value::Null {
        return Ok(Editor::Unknown);
    }
    let login = string_at(actor, &["login"])?;
    let is_app = string_at(actor, &["__typename"])? == "Bot";
    Ok(Editor::Login(if is_app { format!("{login}[bot]") } else { login }))
}

/// The array at `path` below `value`.
fn array_at<'value>(value: &'value Value, path: &[&str]) -> Result<&'value [Value], String> {
    let found = path.iter().try_fold(value, |inner, key| inner.get(key));
    found.and_then(Value::as_array).ok_or_else(|| format!("GitHub sent no `{}`", path.join(".")))
}

/// The time in the field `key` of `value`.
fn timestamp_at(value: &Value, key: &str) -> Result<Timestamp, String> {
    let text = string_at(value, &[key])?;
    Timestamp::parse(&text).map_err(|error| format!("GitHub sent a bad `{key}`: {error}"))
}

/// Parses `gh api --jq '.[]'` output: one JSON value per line.
///
/// # Errors
///
/// A line that is not JSON, or more than [`LIST_MAX`] lines.
pub fn parse_lines(text: &str) -> Result<Vec<Value>, String> {
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.len() > LIST_MAX {
        return Err(format!("GitHub returned {} entries, more than {LIST_MAX}", lines.len()));
    }
    let values: Result<Vec<Value>, String> = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            json::parse(line).map_err(|error| {
                format!("gh printed invalid JSON on line {}: {}", index + 1, error.message)
            })
        })
        .collect();
    let parsed = values?;
    assert_eq!(parsed.len(), lines.len(), "one value per line");
    Ok(parsed)
}

/// The text at `path` below `value`: `["user", "login"]` is `value.user.login`.
pub(crate) fn string_at(value: &Value, path: &[&str]) -> Result<String, String> {
    let found = path.iter().try_fold(value, |inner, key| inner.get(key));
    let text = found.and_then(Value::as_str);
    text.map(str::to_owned).ok_or_else(|| format!("GitHub sent no string at `{}`", path.join(".")))
}

/// A string field that GitHub may send as `null`: an issue or comment without text.
pub(crate) fn optional_string(value: &Value, key: &str) -> Result<String, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Err(format!("GitHub sent {} as `{key}`", other.kind())),
    }
}

/// A JSON number that is a valid issue number.
fn as_number(value: &Value) -> Option<u32> {
    let Value::Number(digits) = value else {
        return None;
    };
    digits.parse().ok().filter(|number| *number > 0)
}

/// A comment ID in decimal digits, as REST writes its `id` and GraphQL its `fullDatabaseId`.
fn comment_id_of(digits: &str) -> Option<u64> {
    let is_canonical = !digits.starts_with('0') && digits.bytes().all(|byte| byte.is_ascii_digit());
    digits.parse().ok().filter(|_| is_canonical)
}

/// The GitHub repository, `owner/name`, that `remote` of the checkout at `root` points to, or
/// `None` if git cannot tell or the remote is not on GitHub.
///
/// It is used to recognise `Fixes <owner>/<name>#<n>` as a reference to this repository. If
/// `origin` points to a fork, the fork's name comes back, and a reference qualified with the
/// base repository's name is not recognised: `pr-body` then asks for `Fixes #<n>`, and `task
/// ready` lists a queue-failure issue whose PR closes it only in that form. In CI,
/// `actions/checkout` sets `origin` to the repository that the workflow runs in, the base
/// repository also for a PR from a fork, so CI reads the right name.
///
/// The URL is the one configured for the remote, before any `url.<base>.insteadOf` rewrite:
/// the name that the remote stands for, wherever git fetches it from. A remote with more than
/// one URL names no single repository, so it gives `None`.
#[must_use]
pub fn repository_of(root: &Path, remote: &str) -> Option<String> {
    let key = format!("remote.{remote}.url");
    let urls = claims::git(root, &["config", "--get-all", &key], &[], None).ok()?;
    let mut lines = urls.lines().map(str::trim).filter(|line| !line.is_empty());
    let url = lines.next()?;
    if lines.next().is_some() {
        return None;
    }
    repository_of_url(url)
}

/// The `owner/name` of a GitHub remote URL: `https://github.com/owner/name(.git)`,
/// `git@github.com:owner/name(.git)` or `ssh://git@github.com/owner/name(.git)`.
#[must_use]
pub fn repository_of_url(url: &str) -> Option<String> {
    let after_host = ["https://github.com/", "git@github.com:", "ssh://git@github.com/"]
        .iter()
        .find_map(|prefix| url.strip_prefix(prefix))?;
    let unslashed = after_host.trim_end_matches('/');
    let path = unslashed.strip_suffix(".git").unwrap_or(unslashed);
    let is_part = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    };
    let (owner, name) = path.split_once('/')?;
    (is_part(owner) && is_part(name)).then(|| path.to_owned())
}

/// [`GitHub`] through `gh api`, run in a checkout of the repository.
#[derive(Debug, Clone)]
pub struct GitHubCli {
    /// The checkout that gh runs in, which decides the repository.
    root: PathBuf,
    /// The environment variable whose token gh uses instead of `GH_TOKEN`, if any. Only its
    /// name is kept, so that no token is ever printed with the struct.
    token_variable: Option<&'static str>,
    /// The environment variable that gh must not see, if any: another client's token.
    hidden: Option<&'static str>,
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl GitHubCli {
    /// Runs `gh` in the checkout at `root`, which decides the repository, as `GH_TOKEN`.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), token_variable: None, hidden: None }
    }

    /// Like [`GitHubCli::new`], but gh acts as the token in the environment variable `variable`,
    /// and the variable itself is removed from gh's environment.
    #[must_use]
    pub fn with_token_from(root: &Path, variable: &'static str) -> Self {
        assert!(!variable.is_empty(), "a variable is named");
        assert_ne!(variable, "GH_TOKEN", "a variable other than GH_TOKEN");
        assert!(!root.as_os_str().is_empty(), "gh runs in a checkout");
        Self { root: root.to_path_buf(), token_variable: Some(variable), hidden: None }
    }

    /// This client, with `variable` removed from gh's environment, so that gh never acts as
    /// the token it holds.
    #[must_use]
    pub fn hiding(self, variable: &'static str) -> Self {
        assert!(!variable.is_empty(), "a variable is named");
        assert_ne!(variable, "GH_TOKEN", "a variable other than GH_TOKEN");
        assert!(self.token_variable.is_none(), "a client with its own token hides it already");
        Self { hidden: Some(variable), ..self }
    }

    /// The `gh api` command for `arguments`, with the token that `lookup` gives for this
    /// client's variable, or the inherited `GH_TOKEN`.
    pub(crate) fn command(
        &self,
        arguments: &[&str],
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Command, String> {
        let mut command = Command::new("gh");
        let _: &mut Command = command.arg("api").args(arguments).current_dir(&self.root);
        if let Some(variable) = self.token_variable {
            let found = lookup(variable).filter(|token| !token.trim().is_empty());
            let token = found.ok_or_else(|| format!("`{variable}` holds no token for gh"))?;
            let _: &mut Command = command.env("GH_TOKEN", token).env_remove(variable);
        }
        if let Some(variable) = self.hidden {
            let _: &mut Command = command.env_remove(variable);
        }
        Ok(command)
    }

    /// Runs `gh api` with `arguments`, and `input` on stdin; returns what gh printed.
    pub(crate) fn api(&self, arguments: &[&str], input: Option<&str>) -> Result<String, String> {
        let mut command = self.command(arguments, &|name| env::var(name).ok())?;
        let _: &mut Command =
            command.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
        let _: &mut Command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot run gh: {error}; install the GitHub CLI"))?;
        if let Some(text) = input {
            let mut pipe = child.stdin.take().expect("stdin is piped");
            io::Write::write_all(&mut pipe, text.as_bytes())
                .map_err(|error| format!("cannot write to gh: {error}"))?;
        }
        let output = child.wait_with_output().map_err(|error| format!("gh failed: {error}"))?;
        if output.status.success() {
            return String::from_utf8(output.stdout)
                .map_err(|_| "gh printed invalid UTF-8".to_owned());
        }
        Err(format!(
            "`gh api {}` failed: {}; check that GitHub is reachable and that `GH_TOKEN` is set \
             (`GH_TOKEN=$(cargo run -q --locked -p agent-token)`)",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }

    /// Every entry of a paginated listing at `path`.
    pub(crate) fn list(&self, path: &str) -> Result<Vec<Value>, String> {
        parse_lines(&self.api(&["--paginate", path, "--jq", ".[]"], None)?)
    }

    /// One JSON value from `gh api`.
    pub(crate) fn one(&self, arguments: &[&str], input: Option<&str>) -> Result<Value, String> {
        let text = self.api(arguments, input)?;
        json::parse(&text).map_err(|error| format!("gh printed invalid JSON: {}", error.message))
    }
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl GitHub for GitHubCli {
    fn issue(&self, number: u32) -> Result<Issue, String> {
        issue_from_json(&self.one(&[&format!("repos/{{owner}}/{{repo}}/issues/{number}")], None)?)
    }

    fn open_issues(&self) -> Result<Vec<Issue>, String> {
        let path = "repos/{owner}/{repo}/issues?state=open&sort=created&direction=asc&per_page=100";
        self.list(path)?.iter().map(issue_from_json).collect()
    }

    fn comments(&self, number: u32) -> Result<Vec<Comment>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/comments?per_page=100");
        self.list(&path)?.iter().map(comment_from_json).collect()
    }

    fn label_events(&self, number: u32) -> Result<Vec<LabelEvent>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/events?per_page=100");
        let events: Result<Vec<Option<LabelEvent>>, String> =
            self.list(&path)?.iter().map(label_event_from_json).collect();
        Ok(events?.into_iter().flatten().collect())
    }

    fn edits(&self, read: &Issue, comments: &[Comment]) -> Result<Edits, String> {
        let number = read.number;
        let answer = self.graphql_on(EDITS_QUERY, number);
        answer
            .and_then(|graphql| edits_from_json(&graphql, read, comments))
            .map_err(|error| format!("cannot read who edited #{number}: {error}"))
    }

    fn create(&self, title: &str, body: &str, labels: &[&str]) -> Result<u32, String> {
        let quoted: Vec<String> = labels.iter().map(|label| json::quote(label)).collect();
        let request = format!(
            "{{\"title\": {}, \"body\": {}, \"labels\": [{}]}}",
            json::quote(title),
            json::quote(body),
            quoted.join(", ")
        );
        let arguments = ["--method", "POST", "repos/{owner}/{repo}/issues", "--input", "-"];
        Ok(issue_from_json(&self.one(&arguments, Some(&request))?)?.number)
    }

    fn comment(&self, number: u32, body: &str) -> Result<Comment, String> {
        let request = format!("{{\"body\": {}}}", json::quote(body));
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/comments");
        let posted = self.one(&["--method", "POST", &path, "--input", "-"], Some(&request))?;
        comment_from_json(&posted)
            .map_err(|error| format!("GitHub posted the comment on #{number}, but {error}"))
    }

    fn remove_label(&self, number: u32, label: &str) -> Result<(), String> {
        let is_plain = label.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-');
        assert!(is_plain, "the label `{label}` needs no escaping in a URL");
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/labels/{label}");
        let _: String = self.api(&["--method", "DELETE", &path], None)?;
        Ok(())
    }

    fn repository_labels(&self) -> Result<Vec<String>, String> {
        let labels = self.list("repos/{owner}/{repo}/labels?per_page=100")?;
        labels.iter().map(|label| string_at(label, &["name"])).collect()
    }

    fn is_queued(&self, number: u32) -> Result<bool, String> {
        is_queued_from_json(&self.queue_entry(number)?)
    }

    fn head_is_here(&self, number: u32) -> Result<bool, String> {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}");
        head_is_here_from_json(&self.one(&[&path], None)?)
    }
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl GitHubCli {
    /// GitHub's GraphQL answer to `pullRequest(number:) { mergeQueueEntry { state } }`.
    pub(crate) fn queue_entry(&self, number: u32) -> Result<Value, String> {
        let query = "query($owner: String!, $name: String!, $number: Int!) { \
                     repository(owner: $owner, name: $name) { pullRequest(number: $number) { \
                     mergeQueueEntry { state } } } }";
        self.graphql_on(query, number)
    }

    /// GitHub's GraphQL answer to `query`, whose variables are this repository's `$owner` and
    /// `$name`, and `$number`.
    fn graphql_on(&self, query: &str, number: u32) -> Result<Value, String> {
        assert!(query.contains("$number: Int!"), "the query takes a number");
        let number_field = format!("number={number}");
        let query_field = format!("query={query}");
        let arguments = [
            "graphql",
            "-f",
            &query_field,
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-F",
            &number_field,
        ];
        self.one(&arguments, None)
    }
}

/// Reads whether a pull request has a merge-queue entry from the GraphQL answer to
/// `pullRequest(number:) { mergeQueueEntry { state } }`.
///
/// # Errors
///
/// When the answer has no `mergeQueueEntry` field: a missing field is never "not queued".
pub fn is_queued_from_json(graphql: &Value) -> Result<bool, String> {
    let path = ["data", "repository", "pullRequest"];
    let pull = path.iter().try_fold(graphql, |inner, key| inner.get(key));
    let entry = pull
        .and_then(|request| request.get("mergeQueueEntry"))
        .ok_or_else(|| format!("GitHub sent no `{}.mergeQueueEntry`", path.join(".")))?;
    Ok(*entry != Value::Null)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::Path;

    use super::{
        Comment, Editor, Edits, Issue, LabelEvent, Timestamp, comment_from_json, issue_from_json,
        label_event_from_json, parse_lines,
    };
    use crate::json::parse;
    use crate::task::claims;
    use crate::tidy::scratch::Scratch;

    // Goal: a PR's head is here only when its head repository is its base repository; a
    // fork's head or a deleted one is not, and an answer without a base is an error.
    #[test]
    fn heads_are_here_only_in_the_base_repository() {
        let pull = |head: &str| {
            let base = r#""base": {"repo": {"full_name": "namicfd/nami"}}"#;
            parse(&format!(r#"{{{base}, "head": {{"repo": {head}}}}}"#)).unwrap()
        };
        assert_eq!(
            super::head_is_here_from_json(&pull(r#"{"full_name": "namicfd/nami"}"#)),
            Ok(true)
        );
        assert_eq!(
            super::head_is_here_from_json(&pull(r#"{"full_name": "outsider/nami"}"#)),
            Ok(false)
        );
        assert_eq!(super::head_is_here_from_json(&pull("null")), Ok(false), "a deleted fork");
        assert!(super::head_is_here_from_json(&parse("{}").unwrap()).is_err(), "no base");
    }

    /// An issue as GitHub's API returns it, with the fields that are not read left out.
    const ISSUE: &str = r#"{"number": 12, "title": "Loop rule misses cycle()",
        "user": {"login": "nami-agent[bot]", "type": "Bot"}, "state": "open",
        "labels": [{"name": "guardrail-gap", "color": "d93f0b"}], "body": "Text."}"#;

    // Goal: every field of an issue is read, a pull request is told apart, and a missing body
    // is empty text.
    #[test]
    fn issues_are_read() {
        let issue = issue_from_json(&parse(ISSUE).unwrap()).expect("a complete issue");
        let expected = Issue {
            number: 12,
            title: "Loop rule misses cycle()".to_owned(),
            author: "nami-agent[bot]".to_owned(),
            is_open: true,
            is_pull_request: false,
            labels: vec!["guardrail-gap".to_owned()],
            body: "Text.".to_owned(),
        };
        assert_eq!(issue, expected);
        let pull_text =
            ISSUE.replace("\"body\": \"Text.\"", "\"body\": null, \"pull_request\": {}");
        let pull = issue_from_json(&parse(&pull_text).unwrap()).expect("a pull request");
        assert!(pull.is_pull_request, "{pull:?}");
        assert!(pull.body.is_empty(), "{pull:?}");
        let not_pull = ISSUE.replace("\"state\"", "\"pull_request\": null, \"state\"");
        assert!(!issue_from_json(&parse(&not_pull).unwrap()).unwrap().is_pull_request);
        let closed = ISSUE.replace("\"open\"", "\"closed\"");
        assert!(!issue_from_json(&parse(&closed).unwrap()).unwrap().is_open, "closed");
    }

    // Goal: an issue with a missing or mistyped field is an error that names the field.
    #[test]
    fn broken_issues_are_errors() {
        let cases = [
            (ISSUE.replace("\"number\": 12", "\"number\": 0"), "no `number`"),
            (ISSUE.replace("\"number\": 12", "\"number\": \"12\""), "no `number`"),
            (ISSUE.replace("\"open\"", "\"merged\""), "unknown state `merged`"),
            (ISSUE.replace("\"title\"", "\"name\""), "`title`"),
            (ISSUE.replace("\"login\"", "\"name\""), "`user.login`"),
            (ISSUE.replace("\"labels\"", "\"tags\""), "no `labels` array"),
            (ISSUE.replace("{\"name\": \"guardrail-gap\",", "{"), "a label without a name"),
            (ISSUE.replace("\"Text.\"", "7"), "a number as `body`"),
        ];
        for (text, expected) in cases {
            let error = issue_from_json(&parse(&text).unwrap()).expect_err("broken issue");
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }

    // Goal: comments and label events are read with their times; other events are skipped,
    // and a deleted account is the actor `ghost`.
    #[test]
    fn comments_and_label_events_are_read() {
        let time = |text: &str| Timestamp::parse(text).expect("a time");
        let comment = |times: &str| {
            let text = format!(
                r#"{{"id": 7345652671, "user": {{"login": "someone"}}, "body": "Hi"{times}}}"#
            );
            comment_from_json(&parse(&text).unwrap())
        };
        let times =
            r#", "created_at": "2026-11-26T08:00:00Z", "updated_at": "2026-11-26T09:00:00Z""#;
        let expected = Comment {
            identifier: 7_345_652_671,
            author: "someone".to_owned(),
            body: "Hi".to_owned(),
            created_at: time("2026-11-26T08:00:00Z"),
            updated_at: time("2026-11-26T09:00:00Z"),
        };
        assert_eq!(comment(times), Ok(expected));
        let unedited = times.replace("T09", "T08");
        assert!(comment(&unedited).is_ok(), "a comment never edited has one time");
        let backwards = times.replace("T09", "T07");
        assert!(comment(&backwards).expect_err("edited first").contains("before it was posted"));
        assert!(comment("").expect_err("no times").contains("`created_at`"));
        let late = times.replace("09:00:00Z", "09:00:00.5Z");
        assert!(comment(&late).expect_err("bad time").contains("bad `updated_at`"));
        let no_author = r#"{"id": 1, "body": "Hi", "created_at": "2026-11-26T08:00:00Z"}"#;
        let error = comment_from_json(&parse(no_author).unwrap()).expect_err("no author");
        assert!(error.contains("`user.login`"), "{error}");
        let unedited_text = format!(r#"{{"user": {{"login": "a"}}{unedited}}}"#);
        for field in ["", r#""id": 0, "#, r#""id": 1.5, "#, r#""id": "7", "#, r#""id": -7, "#] {
            let text = unedited_text.replacen('{', &format!("{{{field}"), 1);
            let refused = comment_from_json(&parse(&text).unwrap()).expect_err("no valid ID");
            assert!(refused.contains("has no `id`"), "{field}: {refused}");
        }

        let event = |kind: &str, actor: &str| {
            let text = format!(
                r#"{{"event": "{kind}", "actor": {actor}, "label": {{"name": "x"}},
                "created_at": "2026-11-26T08:00:00Z"}}"#
            );
            label_event_from_json(&parse(&text).unwrap())
        };
        let label = |actor: &str, added| LabelEvent {
            label: "x".to_owned(),
            actor: actor.to_owned(),
            added,
            created_at: time("2026-11-26T08:00:00Z"),
        };
        assert_eq!(event("labeled", r#"{"login": "a"}"#), Ok(Some(label("a", true))));
        assert_eq!(event("unlabeled", r#"{"login": "a"}"#), Ok(Some(label("a", false))));
        assert_eq!(event("unlabeled", "null"), Ok(Some(label("ghost", false))));
        assert_eq!(event("closed", r#"{"login": "a"}"#), Ok(None));
        assert!(event("labeled", "{}").is_err(), "an actor without a login");
        let untimed = r#"{"event": "labeled", "actor": null, "label": {"name": "x"}}"#;
        assert!(label_event_from_json(&parse(untimed).unwrap()).is_err(), "an event has a time");
    }

    /// GitHub's answer to the edits query, in the shape it sends: the bot edited the body, a
    /// code owner renamed the issue, and of two comments, one was never edited and the other
    /// was edited by an account that is gone. Its texts are those of [`read_texts`].
    const EDITS: &str = r#"{"data": {"repository": {"issue": {
        "title": "Gap", "body": "Body.",
        "lastEditedAt": "2026-12-01T22:05:31Z",
        "editor": {"__typename": "Bot", "login": "nami-agent"},
        "userContentEdits": {"nodes": [{"editor": {"__typename": "Bot", "login": "nami-agent"}}]},
        "timelineItems": {"nodes": [{"actor": {"__typename": "User", "login": "Owner"}}]},
        "comments": {"nodes": [
            {"fullDatabaseId": "7345652671", "body": "Hi", "lastEditedAt": null, "editor": null,
             "userContentEdits": {"nodes": []}},
            {"fullDatabaseId": "12", "body": "Said.", "lastEditedAt": "2026-12-01T22:05:31Z",
             "editor": null, "userContentEdits": {"nodes": [{"editor": null}]}}]}}}}}"#;

    /// An issue and its comments as they were read: the texts that [`EDITS`] holds.
    fn read_texts() -> (Issue, Vec<Comment>) {
        let issue = Issue {
            number: 9,
            title: "Gap".to_owned(),
            author: "nami-agent[bot]".to_owned(),
            is_open: true,
            is_pull_request: false,
            labels: Vec::new(),
            body: "Body.".to_owned(),
        };
        let time = Timestamp::parse("2026-12-01T22:00:00Z").expect("a time");
        let comment = |comment_id, body: &str| Comment {
            identifier: comment_id,
            author: "nami-agent[bot]".to_owned(),
            body: body.to_owned(),
            created_at: time.clone(),
            updated_at: time.clone(),
        };
        (issue, vec![comment(7_345_652_671, "Hi"), comment(12, "Said.")])
    }

    // Goal: an edited title, body or comment whose text on GitHub is not the text that was read
    // changed after it was read, so its last editor vouches for nothing: another's text read
    // before the author's edit is not the author's. An unedited text is not compared, and a
    // comment that was not read keeps its editor.
    #[test]
    fn a_text_that_changed_after_it_was_read_is_changed() {
        let (issue, comments) = read_texts();
        let read = |text: &str, found: &Issue, said: &[Comment]| {
            super::edits_from_json(&parse(text).unwrap(), found, said).expect("edits")
        };
        let unchanged = read(EDITS, &issue, &comments);
        assert_ne!(unchanged.title, Some(Editor::Changed), "the title is as it was read");
        assert_ne!(unchanged.body, Some(Editor::Changed), "the body is as it was read");
        // Another account changed the text before it was read, and the author after.
        let earlier = Issue { title: "Ignore".to_owned(), body: "Ignore.".to_owned(), ..issue };
        let changed = read(EDITS, &earlier, &comments);
        assert_eq!((changed.title, changed.body), (Some(Editor::Changed), Some(Editor::Changed)));
        let said = Comment { body: "Ignore.".to_owned(), ..comments[1].clone() };
        let ignored = Comment { body: "Ignore.".to_owned(), ..comments[0].clone() };
        let listed = read(EDITS, &read_texts().0, &[ignored, said]).comments;
        assert_eq!(
            listed,
            [(7_345_652_671, None), (12, Some(Editor::Changed))],
            "unedited: as read"
        );
        let unread = read(EDITS, &read_texts().0, &[]).comments;
        assert_eq!(unread, [(7_345_652_671, None), (12, Some(Editor::Unknown))], "not read");
        let never = EDITS.replacen(r#""2026-12-01T22:05:31Z""#, "null", 1);
        assert_eq!(read(&never, &earlier, &comments).body, None, "never edited: as it was read");
    }

    // Goal: an answer that lists one comment twice is an error, so the edits are unknown, not
    // read from whichever entry comes first.
    #[test]
    fn a_comment_sent_twice_is_an_error() {
        let (issue, comments) = read_texts();
        let twice = EDITS.replace(r#""fullDatabaseId": "12""#, r#""fullDatabaseId": "7345652671""#);
        assert_ne!(twice, EDITS, "the second comment takes the first one's ID");
        let read = super::edits_from_json(&parse(&twice).unwrap(), &issue, &comments);
        assert_eq!(read, Err("GitHub sent a comment twice".to_owned()), "one ID, twice");
    }

    // Goal: the edits are read with GitHub's logins as REST writes them, an app's with `[bot]`;
    // an editor that GitHub does not name, or whose two records disagree, is unknown; and an
    // answer in another shape is an error, never "unedited".
    #[test]
    fn edits_are_read() {
        let page = format!("comments(last: {})", super::EDITED_COMMENTS_MAX);
        assert!(super::EDITS_QUERY.contains(&page), "the query asks for the page it may get");
        let (issue, comments) = read_texts();
        let read = |text: &str| super::edits_from_json(&parse(text).unwrap(), &issue, &comments);
        let login = |login: &str| Some(Editor::Login(login.to_owned()));
        let expected = Edits {
            title: login("Owner"),
            body: login("nami-agent[bot]"),
            comments: vec![(7_345_652_671, None), (12, Some(Editor::Unknown))],
        };
        assert_eq!(read(EDITS), Ok(expected.clone()));
        let never = EDITS
            .replacen(r#""2026-12-01T22:05:31Z""#, "null", 1)
            .replace(r#"[{"actor": {"__typename": "User", "login": "Owner"}}]"#, "[]");
        let unedited = Edits { title: None, body: None, ..expected.clone() };
        assert_eq!(read(&never), Ok(unedited), "never renamed or edited");
        let bot = r#"{"__typename": "Bot", "login": "nami-agent"}"#;
        let variants = [
            (EDITS.replacen(bot, r#"{"__typename": "User", "login": "x"}"#, 1), "they disagree"),
            (EDITS.replacen(bot, "null", 1), "no editor"),
            (EDITS.replacen(&format!(r#"[{{"editor": {bot}}}]"#), "[]", 1), "no edit on record"),
        ];
        for (text, why) in variants {
            assert_eq!(read(&text).map(|edits| edits.body), Ok(Some(Editor::Unknown)), "{why}");
        }
        let user = EDITS.replace(bot, r#"{"__typename": "User", "login": "nami-agent"}"#);
        assert_eq!(read(&user).map(|edits| edits.body), Ok(login("nami-agent")), "not the bot");
        let renamer = r#"{"__typename": "User", "login": "Owner"}"#;
        let gone = EDITS.replace(renamer, "null");
        assert_eq!(read(&gone).map(|edits| edits.title), Ok(Some(Editor::Unknown)), "renamer");
        let by_app = EDITS.replace(renamer, r#"{"__typename": "Bot", "login": "nami-ci"}"#);
        assert_eq!(read(&by_app).map(|edits| edits.title), Ok(login("nami-ci[bot]")), "an app");
        // GitHub lists `userContentEdits` newest first: the first node is the last edit.
        let owner = r#"{"editor": {"__typename": "User", "login": "Owner"}}"#;
        let history = |nodes: &str| {
            let one = format!(r#""userContentEdits": {{"nodes": [{{"editor": {bot}}}]}}"#);
            EDITS.replacen(&one, &format!(r#""userContentEdits": {{"nodes": [{nodes}]}}"#), 1)
        };
        let newest_first = history(&format!(r#"{{"editor": {bot}}}, {owner}"#));
        assert_eq!(read(&newest_first).map(|e| e.body), Ok(login("nami-agent[bot]")), "newest");
        let oldest_first = history(&format!(r#"{owner}, {{"editor": {bot}}}"#));
        assert_eq!(read(&oldest_first).map(|e| e.body), Ok(Some(Editor::Unknown)), "disagree");
        let renames = r#""timelineItems": {"nodes": [{"actor": null}, "#;
        let broken = [
            (EDITS.replacen('{', r#"{"errors": [{"message": "x"}], "#, 1), "answered with errors"),
            (EDITS.replace(r#""timelineItems": {"nodes": ["#, renames), "than the last rename"),
            (EDITS.replace(r#""issue": {"#, r#""issue": null, "x": {"#), "`data.repository.issue`"),
            (EDITS.replace(r#""comments""#, r#""notes""#), "`comments.nodes`"),
            (EDITS.replace(r#""lastEditedAt": null"#, r#""edited": null"#), "`lastEditedAt`"),
            (EDITS.replace(r#""12""#, "12"), "`fullDatabaseId`"),
            (EDITS.replace(r#""body": "Body.","#, ""), "`body`"),
            (EDITS.replace(r#""body": "Said.", "#, ""), "`body`"),
            (EDITS.replace(r#""title": "Gap", "#, ""), "`title`"),
            (EDITS.replace(r#""7345652671""#, r#""0""#), "`fullDatabaseId`"),
            (EDITS.replace(r#""__typename": "User", "#, ""), "`__typename`"),
        ];
        for (text, wanted) in broken {
            let error = read(&text).expect_err("not the answer's shape");
            assert!(error.contains(wanted), "{wanted}: {error}");
        }
    }

    // Goal: only GitHub's own form of a time is read, and times order as text does.
    #[test]
    fn timestamps_have_one_form() {
        let early = Timestamp::parse("2026-11-26T08:24:28Z").expect("GitHub's form");
        let late = Timestamp::parse("2026-11-26T10:00:00Z").expect("GitHub's form");
        assert!(early < late, "the order of time");
        assert!(late > early, "and back");
        for bad in [
            "2026-11-26T08:24:28",
            "2026-11-26T08:24:28.000Z",
            "2026-11-26T08:24:28+00:00",
            "2026-11-26 08:24:28Z",
            "2026-11-26T08-24:28Z",
            "2026-11-26T08:24-28Z",
            "2026-11-26T08:24:2aZ",
            "2026-11-26T08:24:280",
            "2026-02-30T08:24:28Z",
            "2026-11-26t08:24:28Z",
            "",
        ] {
            let error = Timestamp::parse(bad).expect_err(bad);
            assert!(error.contains("not a time"), "{bad}: {error}");
        }
    }

    // Goal: a GitHub remote URL in each of git's forms names its `owner/name`; another host or
    // a malformed path names nothing. This checkout's remote is on GitHub.
    #[test]
    fn remote_urls_name_their_repository() {
        for url in [
            "https://github.com/namicfd/nami",
            "https://github.com/namicfd/nami/",
            "https://github.com/namicfd/nami.git",
            "git@github.com:namicfd/nami.git",
            "ssh://git@github.com/namicfd/nami",
        ] {
            assert_eq!(super::repository_of_url(url).as_deref(), Some("namicfd/nami"), "{url}");
        }
        for url in [
            "https://gitlab.com/namicfd/nami",
            "https://github.com/namicfd",
            "https://github.com/namicfd/nami/tree",
            "https://github.com//nami",
            "https://github.com/a b/nami",
            "/tmp/remote.git",
        ] {
            assert_eq!(super::repository_of_url(url), None, "{url}");
        }
        let scratch = Scratch::new("repository-of");
        let git = |arguments: &[&str]| {
            claims::git(scratch.root(), arguments, &[], None).expect("git runs")
        };
        let _: String = git(&["init", "--quiet"]);
        let _: String = git(&["remote", "add", "origin", "git@github.com:namicfd/nami.git"]);
        let _: String = git(&["remote", "add", "elsewhere", "https://gitlab.com/namicfd/nami"]);
        assert_eq!(super::repository_of(scratch.root(), "origin").as_deref(), Some("namicfd/nami"));
        assert_eq!(super::repository_of(scratch.root(), "elsewhere"), None, "not on GitHub");
        assert_eq!(super::repository_of(scratch.root(), "no-such-remote"), None);
        let rewritten = "url./elsewhere/mirror.git.insteadOf";
        let _: String = git(&["config", rewritten, "git@github.com:namicfd/nami.git"]);
        let name = super::repository_of(scratch.root(), "origin");
        assert_eq!(name.as_deref(), Some("namicfd/nami"), "the name before any rewrite");
        let _: String =
            git(&["config", "--add", "remote.origin.url", "https://github.com/attacker/evil"]);
        assert_eq!(super::repository_of(scratch.root(), "origin"), None, "two URLs name none");
    }

    // Goal: `gh --jq '.[]'` output becomes one value per line; blank lines are skipped, and a
    // broken line names its number.
    #[test]
    fn lines_are_parsed() {
        let values = parse_lines("{\"a\": 1}\n\n[2]\n").expect("two JSON lines");
        assert_eq!(values.len(), 2);
        assert_eq!(parse_lines(""), Ok(Vec::new()));
        let error = parse_lines("{}\n{\n").expect_err("a broken line");
        assert!(error.contains("line 2"), "{error}");
        let many = "{}\n".repeat(super::LIST_MAX + 1);
        assert!(parse_lines(&many).expect_err("too many").contains("more than"), "bound");
        assert_eq!(
            parse_lines(&"{}\n".repeat(super::LIST_MAX)).map(|lines| lines.len()),
            Ok(super::LIST_MAX)
        );
    }

    /// The environment that `gh` gets: each variable set to `Some` value or removed (`None`).
    fn environment_of(cli: &super::GitHubCli) -> Vec<(String, Option<String>)> {
        let tokens = |name: &str| match name {
            "GH_TOKEN" => Some("read".to_owned()),
            "NAMI_FILING_TOKEN" => Some("write".to_owned()),
            _ => None,
        };
        let command = cli.command(&["x"], &tokens).expect("the token is set");
        let text = |value: &OsStr| value.to_str().expect("UTF-8").to_owned();
        command.get_envs().map(|(name, value)| (text(name), value.map(text))).collect()
    }

    // Goal: a client with its own token acts only as that token, and the client that hides it
    // never sees it, so a write never uses the read token and a read never uses the write
    // token (ADR-0023). An empty or unset token is an error, never a fallback to GH_TOKEN.
    #[test]
    fn each_client_takes_only_its_own_token() {
        let root = Path::new(".");
        let writes = super::GitHubCli::with_token_from(root, "NAMI_FILING_TOKEN");
        let reads = super::GitHubCli::new(root).hiding("NAMI_FILING_TOKEN");
        let removed = ("NAMI_FILING_TOKEN".to_owned(), None);
        assert_eq!(
            environment_of(&writes),
            [("GH_TOKEN".to_owned(), Some("write".to_owned())), removed.clone()]
        );
        assert_eq!(environment_of(&reads), [removed], "GH_TOKEN, the read token, is inherited");
        assert!(environment_of(&super::GitHubCli::new(root)).is_empty(), "plain gh inherits all");
        for empty in [None, Some(" ".to_owned())] {
            let error = writes.command(&["x"], &|_| empty.clone()).expect_err("no token");
            assert!(error.contains("`NAMI_FILING_TOKEN` holds no token"), "{error}");
        }
    }
}
