//! What `cargo xtask review` reads from GitHub, and writes there as the reviewer app.
//!
//! It reads a pull request's facts, its changed files with their patches, the reviewer app's
//! open threads, its earlier reviews and the issues its description lists; as the reviewer app, it
//! resolves a thread and posts a review.
//!
//! [`Forge`] reads and [`Poster`] writes; [`GitHubCli`] implements both with `gh api`, as whoever
//! its token names. The commands read through one client and write through another, so that no
//! read acts as the reviewer app and no write as the workflow's token (ADR-0023, rule 2).
//! Parsing is kept apart from the process calls, so that it is tested on JSON in the shape
//! that GitHub returns.

use super::scope::{EarlierReview, review_from_json};
use crate::issue::github::{
    Comment, Edits, GitHub, GitHubCli, Issue, LabelEvent, optional_string, string_at,
};
use crate::json::{self, Value};

/// What the review weighs a described issue's workability by, as `cargo xtask task ready` does
/// ([`Forge::issue_history`]). None of it reaches the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueHistory {
    /// Its label events, oldest first.
    pub events: Vec<LabelEvent>,
    /// Its comments, by anyone, oldest first.
    pub comments: Vec<Comment>,
    /// Who last changed its text and its comments' texts, read after the comments.
    pub edits: Edits,
}

/// What the review commands read about a pull request. Its title and body are the author's
/// text: the review reads them as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullFacts {
    /// The login of whoever opened it.
    pub author: String,
    /// True when the author is a GitHub App (`user.type` `Bot`).
    pub author_is_app: bool,
    /// False once it is closed, and the review then skips it.
    pub is_open: bool,
    /// True while it is a draft, which the review skips until it is marked ready.
    pub is_draft: bool,
    /// The commit its branch points to.
    pub head_sha: String,
    /// Its branch's name.
    pub head_ref: String,
    /// The `owner/name` of its branch's repository; `None` when that repository is gone.
    pub head_repository: Option<String>,
    /// The `owner/name` of the repository it merges into.
    pub base_repository: String,
    /// The name of the branch it merges into; the review runs only on pull requests into `main`.
    pub base_ref: String,
    /// The commit of the base branch that GitHub compares it with.
    pub base_sha: String,
    /// Its title, which the model reads among the pull request's facts.
    pub title: String,
    /// Its description: the model reads it as the author's text, with the issues that it lists.
    pub body: String,
    /// The names of its labels: one named `changes-results` keeps the app from approving it.
    pub labels: Vec<String>,
}

/// A file that the pull request changes, with GitHub's patch of it, if GitHub sent one: it
/// sends none for a binary file or a very large diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Its path in the head.
    pub path: String,
    /// The unified diff of its hunks, without file headers.
    pub patch: Option<String>,
    /// Its path in the base, when GitHub reports it as renamed from there.
    pub previous_path: Option<String>,
}

/// A review thread that the reviewer app opened and has not resolved itself.
///
/// A thread that someone else resolved is among them, a code owner's included: the commands
/// drop the code owners' from [`OpenThread::resolver`] (`review::unsettled`), as only the
/// reviewer and the code owners resolve its threads (ADR-20261129-2029), so the author cannot
/// clear a finding by resolving it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenThread {
    /// Its GraphQL node ID, which resolves it.
    pub identifier: String,
    /// The file it is on, relative to the repository root; the model sees it with the finding.
    pub path: String,
    /// The line it is on in the current diff, if GitHub still places it.
    pub line: Option<u32>,
    /// Its first comment's text: the finding.
    pub body: String,
    /// True when someone other than the reviewer app edited the first comment last, or an
    /// account GitHub no longer names did: its text is then not the reviewer's finding. The
    /// review clears it for a code owner's edit, which it trusts (`review::owner_edits`).
    pub body_edited_by_other: bool,
    /// Who edited the first comment last, if anyone did ([`Reply::editor`]).
    pub body_editor: Option<String>,
    /// The later comments: the author's answers, for example why the finding is wrong. Anyone
    /// can reply on a public repository, so the commands keep only trusted authors' replies
    /// before the model sees them.
    pub replies: Vec<Reply>,
    /// True when the thread has more comments than were read ([`COMMENTS_MAX`]).
    pub more_replies: bool,
    /// True when someone other than the reviewer resolved it: the reviewer opens it again,
    /// or resolves it itself if the head fixes it. A code owner's resolution sets it too; the
    /// commands then drop the thread (`review::unsettled`).
    pub resolved_by_other: bool,
    /// Who resolved it, if someone other than the reviewer did, as GitHub reports the account:
    /// an app's login ends in `[bot]`. `None` while it is open, or for a deleted account.
    pub resolver: Option<String>,
}

/// A later comment on one of the reviewer's threads, such as the author's answer to the
/// finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// Its author's login, with `[bot]` for an app, so that an app and a user whose login
    /// looks the same are never confused.
    pub author: String,
    /// Its Markdown text, which the model sees only if its author is trusted and it is still
    /// theirs.
    pub body: String,
    /// Who last edited it, as [`Reply::author`] names an account, if anyone did. GitHub lets
    /// anyone with write access edit another's comment without changing its author.
    pub editor: Option<String>,
}

/// A comment on the pull request outside the reviewer's open threads.
///
/// It is a comment on its conversation, the body of a review, or a reply on a thread that the
/// reviewer resolved. The review keeps only the code owners' before the model sees any
/// (ADR-20261129-1954).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullComment {
    /// Its author's login, with `[bot]` for an app, as GitHub's API names it.
    pub author: String,
    /// Where it is, in the review's words: never the author's.
    pub place: String,
    /// Its Markdown text, which the model sees only for a code owner's comment that is still
    /// theirs.
    pub body: String,
    /// Who last edited it, if anyone did ([`Reply::editor`]).
    pub editor: Option<String>,
    /// When it was written, as GitHub writes a time (`2026-11-29T19:54:00Z`), which sorts.
    pub created_at: String,
}

/// What the review commands read from GitHub. Every error says what failed.
pub trait Forge {
    /// Pull request `number`.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or answers in another shape.
    fn pull(&self, number: u32) -> Result<PullFacts, String>;

    /// The files that pull request `number` changes.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are too many.
    fn files(&self, number: u32) -> Result<Vec<ChangedFile>, String>;

    /// The threads on pull request `number` whose first comment is by the app `reviewer` (its
    /// login with `[bot]`), and which that app has not resolved ([`OpenThread`]).
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or there are more threads than one page holds.
    fn open_threads(&self, number: u32, reviewer: &str) -> Result<Vec<OpenThread>, String>;

    /// Issue `number`, or pull request: GitHub's issues API returns both. Its title and body
    /// are its author's text, which may be anyone's.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or has no issue `number`.
    fn issue(&self, number: u32) -> Result<Issue, String>;

    /// Every [`PullComment`] on pull request `number`, oldest first within each kind: its
    /// conversation's comments, its reviews' bodies, and the replies on the threads that the
    /// app `reviewer` opened and resolved.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or answers in another shape.
    fn comments(&self, number: u32, reviewer: &str) -> Result<Vec<PullComment>, String>;

    /// The label events of issue `read`, as [`Forge::issue`] read it, oldest first, its
    /// comments, and who last changed its text and its comments' texts, read in that order: the
    /// edits vouch for `read` and those comments as they were read, and a text that changed
    /// since is nobody's ([`GitHub::edits`]). What `cargo xtask task ready` judges a pending
    /// decision and an edited issue by (ADR-20261203-2138); the review never writes them out.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or answers in another shape.
    fn issue_history(&self, read: &Issue) -> Result<IssueHistory, String>;

    /// Every review on pull request `number`, oldest first, as REST lists them: what
    /// [`super::scope`] finds the reviewer app's verdicts in.
    ///
    /// # Errors
    ///
    /// When GitHub cannot be asked, or answers in another shape.
    fn reviews(&self, number: u32) -> Result<Vec<EarlierReview>, String>;
}

/// What the review commands do as the reviewer app.
pub trait Poster {
    /// Resolves the review thread `thread_id`.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it.
    fn resolve(&self, thread_id: &str) -> Result<(), String>;

    /// Opens the review thread `thread_id` again.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it.
    fn unresolve(&self, thread_id: &str) -> Result<(), String>;

    /// Posts the review `request` (the JSON body of `POST /pulls/{number}/reviews`) on pull
    /// request `number`; returns the review's URL.
    ///
    /// # Errors
    ///
    /// When GitHub refuses it.
    fn review(&self, number: u32, request: &str) -> Result<String, String>;
}

/// Most threads read: one page. A pull request with more fails the command.
const THREADS_MAX: u32 = 100;

/// Most comments read of one thread: the finding and its replies.
const COMMENTS_MAX: u32 = 30;

/// The open threads query: the first [`THREADS_MAX`] threads, each with who resolved it and
/// its first [`COMMENTS_MAX`] comments.
fn threads_query() -> String {
    let comments =
        format!("comments(first:{COMMENTS_MAX}){{pageInfo{{hasNextPage}}nodes{{{COMMENT}}}}}");
    let thread = format!("id isResolved resolvedBy{{__typename login}} path line {comments}");
    format!(
        "query($owner:String!,$name:String!,$number:Int!){{repository(owner:$owner,name:$name)\
         {{pullRequest(number:$number){{reviewThreads(first:{THREADS_MAX}){{pageInfo\
         {{hasNextPage}}nodes{{{thread}}}}}}}}}}}"
    )
}

/// What the review reads of every comment: who wrote it, who last edited it, its text and
/// when it was written.
const COMMENT: &str =
    "author{__typename login} editor{__typename login} lastEditedAt body createdAt";

/// Most conversation comments, and most reviews, read: the latest ones.
const CONVERSATION_MAX: u32 = 100;

/// The conversation query: the pull request's latest [`CONVERSATION_MAX`] comments and reviews.
fn conversation_query() -> String {
    format!(
        "query($owner:String!,$name:String!,$number:Int!){{repository(owner:$owner,name:$name)\
         {{pullRequest(number:$number){{comments(last:{CONVERSATION_MAX}){{nodes{{{COMMENT}}}}}\
         reviews(last:{CONVERSATION_MAX}){{nodes{{{COMMENT} state}}}}}}}}}}"
    )
}

/// A GraphQL mutation on the review thread whose node ID is `$id`, the field it answers in, and
/// whether the thread is resolved after it.
struct ThreadMutation {
    /// The mutation.
    query: &'static str,
    /// The field that the mutation answers in.
    field: &'static str,
    /// True if the mutation leaves the thread resolved.
    resolves: bool,
}

/// Resolves one thread; a review runs it for each of its earlier threads that the new head
/// fixes.
const RESOLVE: ThreadMutation = ThreadMutation {
    query: "mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{isResolved}}}",
    field: "resolveReviewThread",
    resolves: true,
};

/// Opens one thread again.
const UNRESOLVE: ThreadMutation = ThreadMutation {
    query: "mutation($id:ID!){unresolveReviewThread(input:{threadId:$id}){thread{isResolved}}}",
    field: "unresolveReviewThread",
    resolves: false,
};

/// Which of the reviewer app's threads [`reviewer_thread`] keeps, by who resolved them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResolvedBy {
    /// The threads that the app did not resolve itself: open, or resolved by someone else.
    Other,
    /// The threads that the app resolved itself.
    Reviewer,
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl Forge for GitHubCli {
    fn pull(&self, number: u32) -> Result<PullFacts, String> {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}");
        pull_from_json(&self.one(&[&path], None)?)
    }

    fn files(&self, number: u32) -> Result<Vec<ChangedFile>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/files?per_page=100");
        self.list(&path)?.iter().map(file_from_json).collect()
    }

    fn open_threads(&self, number: u32, reviewer: &str) -> Result<Vec<OpenThread>, String> {
        let query = format!("query={}", threads_query());
        let number_field = format!("number={number}");
        let arguments = [
            "graphql",
            "-f",
            &query,
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-F",
            &number_field,
        ];
        threads_from_json(&self.one(&arguments, None)?, reviewer)
    }

    fn issue(&self, number: u32) -> Result<Issue, String> {
        GitHub::issue(self, number)
    }

    fn issue_history(&self, read: &Issue) -> Result<IssueHistory, String> {
        let events = GitHub::label_events(self, read.number)?;
        let comments = GitHub::comments(self, read.number)?;
        let edits = GitHub::edits(self, read, &comments)?;
        Ok(IssueHistory { events, comments, edits })
    }

    fn comments(&self, number: u32, reviewer: &str) -> Result<Vec<PullComment>, String> {
        let number_field = format!("number={number}");
        let ask = |query: String| {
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
        };
        let mut found = conversation_from_json(&ask(conversation_query())?)?;
        found.extend(settled_replies_from_json(&ask(threads_query())?, reviewer)?);
        Ok(found)
    }

    fn reviews(&self, number: u32) -> Result<Vec<EarlierReview>, String> {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/reviews?per_page=100");
        self.list(&path)?.iter().map(review_from_json).collect()
    }
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl Poster for GitHubCli {
    fn resolve(&self, thread_id: &str) -> Result<(), String> {
        self.set_resolved(thread_id, &RESOLVE)
    }

    fn unresolve(&self, thread_id: &str) -> Result<(), String> {
        self.set_resolved(thread_id, &UNRESOLVE)
    }

    fn review(&self, number: u32, request: &str) -> Result<String, String> {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/reviews");
        let posted = self.one(&["--method", "POST", &path, "--input", "-"], Some(request))?;
        string_at(&posted, &["html_url"])
    }
}

// #[gamma::skip(reason = "runs gh api; its parsing is tested on JSON, the trait on fakes")]
impl GitHubCli {
    /// Runs `mutation` on thread `thread_id`, and checks that the thread's `isResolved` is then
    /// what the mutation leaves.
    fn set_resolved(&self, thread_id: &str, mutation: &ThreadMutation) -> Result<(), String> {
        let ThreadMutation { query: text, field, resolves: resolved } = *mutation;
        assert!(text.contains(field), "the mutation names its field");
        let query = format!("query={text}");
        let id_field = format!("id={thread_id}");
        let answer = self.one(&["graphql", "-f", &query, "-f", &id_field], None)?;
        let path = ["data", field, "thread", "isResolved"];
        let state = path.iter().try_fold(&answer, |inner, key| inner.get(key));
        if state.and_then(Value::as_bool) == Some(resolved) {
            return Ok(());
        }
        Err(format!("GitHub did not change thread {thread_id} with {field}"))
    }
}

/// Reads `GET /repos/{owner}/{repo}/pulls/{number}`.
///
/// # Errors
///
/// When a field the commands need is missing or has another type.
pub fn pull_from_json(value: &Value) -> Result<PullFacts, String> {
    let flag = |key: &str| {
        value.get(key).and_then(Value::as_bool).ok_or_else(|| format!("GitHub sent no `{key}`"))
    };
    let head_repository = match value.get("head").and_then(|head| head.get("repo")) {
        Some(Value::Null) => None,
        Some(repository) => Some(string_at(repository, &["full_name"])?),
        None => return Err("GitHub sent no `head.repo`".to_owned()),
    };
    let state = string_at(value, &["state"])?;
    // A missing array or a label without a name is an error, never "no labels": the review
    // must not approve a pull request whose labels it could not read.
    let label_values = value.get("labels").and_then(Value::as_array);
    let labels = label_values
        .ok_or("GitHub sent no `labels` array")?
        .iter()
        .map(|label| string_at(label, &["name"]))
        .collect::<Result<Vec<String>, String>>()?;
    let facts = PullFacts {
        author: string_at(value, &["user", "login"])?,
        author_is_app: string_at(value, &["user", "type"])? == "Bot",
        is_open: state == "open",
        is_draft: flag("draft")?,
        head_sha: string_at(value, &["head", "sha"])?,
        head_ref: string_at(value, &["head", "ref"])?,
        head_repository,
        base_repository: string_at(value, &["base", "repo", "full_name"])?,
        base_ref: string_at(value, &["base", "ref"])?,
        base_sha: string_at(value, &["base", "sha"])?,
        title: string_at(value, &["title"])?,
        body: optional_string(value, "body")?,
        labels,
    };
    assert!(!facts.head_sha.is_empty(), "a pull request has a head commit");
    Ok(facts)
}

/// Reads one entry of `GET /repos/{owner}/{repo}/pulls/{number}/files`.
///
/// # Errors
///
/// When the entry has no file name, or a patch that is not text.
pub fn file_from_json(value: &Value) -> Result<ChangedFile, String> {
    let path = string_at(value, &["filename"])?;
    let patch = match value.get("patch") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(other) => return Err(format!("GitHub sent {} as a file's patch", other.kind())),
    };
    let previous_path = match value.get("previous_filename") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(other) => return Err(format!("GitHub sent {} as a file's old name", other.kind())),
    };
    assert!(!path.is_empty(), "a changed file has a name");
    assert_ne!(previous_path.as_deref(), Some(""), "a renamed file had a name");
    Ok(ChangedFile { path, patch, previous_path })
}

/// Reads the answer to [`THREADS_QUERY`]: the open threads that the app `reviewer` started.
///
/// Those are the threads whose first comment's author is that app, and which it has not
/// resolved ([`OpenThread`]). GraphQL names an author app as `__typename` `Bot` with its login
/// without `[bot]`, so a user whose login looks the same is never taken for the app; it names
/// `resolvedBy` as a `User` whose login already ends in `[bot]` (as
/// `xtask/src/ratchet/review.rs` reads it too).
///
/// # Errors
///
/// When the answer has another shape, or more threads than one page holds. A thread with
/// more comments than one page is not an error: [`OpenThread::more_replies`] says so.
pub fn threads_from_json(answer: &Value, reviewer: &str) -> Result<Vec<OpenThread>, String> {
    if !reviewer.ends_with("[bot]") {
        return Err("the reviewer is an app's login with [bot]".to_owned());
    }
    let path = ["data", "repository", "pullRequest", "reviewThreads"];
    let reached = path.iter().try_fold(answer, |inner, key| inner.get(key));
    let threads = reached.ok_or_else(|| format!("GitHub sent no `{}`", path.join(".")))?;
    let more = threads.get("pageInfo").and_then(|page| page.get("hasNextPage"));
    if more.and_then(Value::as_bool) != Some(false) {
        return Err(format!("the pull request has more than {THREADS_MAX} review threads"));
    }
    let nodes = threads.get("nodes").and_then(Value::as_array).ok_or("GitHub sent no threads")?;
    let mut open = Vec::new();
    for node in nodes {
        if let Some(thread) = reviewer_thread(node, reviewer, ResolvedBy::Other)? {
            open.push(thread);
        }
    }
    assert!(open.len() <= nodes.len(), "only threads that GitHub sent");
    Ok(open)
}

/// The threads of the answer to [`threads_query`] that the app `reviewer` opened and resolved
/// itself, as one [`PullComment`] per reply: what was said on a thread it resolved.
///
/// # Errors
///
/// As [`threads_from_json`].
pub fn settled_replies_from_json(
    answer: &Value,
    reviewer: &str,
) -> Result<Vec<PullComment>, String> {
    if !reviewer.ends_with("[bot]") {
        return Err("the reviewer is an app's login with [bot]".to_owned());
    }
    let path = ["data", "repository", "pullRequest", "reviewThreads", "nodes"];
    let reached = path.iter().try_fold(answer, |inner, key| inner.get(key));
    let nodes = reached.and_then(Value::as_array).ok_or("GitHub sent no threads")?;
    let mut replies = Vec::new();
    for node in nodes {
        let found = reviewer_thread(node, reviewer, ResolvedBy::Reviewer)?;
        let Some(thread) = found else { continue };
        let listed = node.get("comments").and_then(|listing| listing.get("nodes"));
        let comments = listed.and_then(Value::as_array).unwrap_or_default();
        for comment in comments.iter().skip(1) {
            let place = format!("a reply on the reviewer's resolved thread on `{}`", thread.path);
            replies.push(comment_of(comment, place)?);
        }
    }
    assert!(replies.iter().all(|reply| !reply.place.is_empty()), "every reply says where");
    Ok(replies)
}

/// Reads the answer to [`conversation_query`]: one [`PullComment`] per conversation comment,
/// and per review with a body.
///
/// # Errors
///
/// When the answer has another shape.
pub fn conversation_from_json(answer: &Value) -> Result<Vec<PullComment>, String> {
    let path = ["data", "repository", "pullRequest"];
    let reached = path.iter().try_fold(answer, |inner, key| inner.get(key));
    let pull = reached.ok_or_else(|| format!("GitHub sent no `{}`", path.join(".")))?;
    let nodes = |key: &str| {
        let found = pull.get(key).and_then(|listing| listing.get("nodes"));
        found.and_then(Value::as_array).ok_or_else(|| format!("GitHub sent no `{key}`"))
    };
    let mut found = Vec::new();
    for node in nodes("comments")? {
        found.push(comment_of(node, "a comment on the pull request's conversation".to_owned())?);
    }
    for node in nodes("reviews")? {
        let state = optional_string(node, "state")?.to_ascii_lowercase().replace('_', " ");
        let review = comment_of(node, format!("the body of a review ({state})"))?;
        if !review.body.trim().is_empty() {
            found.push(review);
        }
    }
    assert!(found.iter().all(|comment| !comment.place.is_empty()), "every comment says where");
    Ok(found)
}

/// One comment `node` in the shape of [`COMMENT`], found at `place`.
fn comment_of(node: &Value, place: String) -> Result<PullComment, String> {
    Ok(PullComment {
        author: actor(node, "author").unwrap_or_default(),
        place,
        body: optional_string(node, "body")?,
        editor: editor_of(node),
        created_at: string_at(node, &["createdAt"])?,
    })
}

/// Who last edited a comment `node`: `None` when it was never edited, and GitHub's `ghost`,
/// whom nobody trusts, when it was edited by an account that GitHub no longer names, such as a
/// deleted one: a `null` editor alone does not show that nobody edited it.
fn editor_of(node: &Value) -> Option<String> {
    let edited = node.get("lastEditedAt").is_some_and(|time| *time != Value::Null);
    let editor = actor(node, "editor");
    let unknown = edited && editor.is_none();
    if unknown { Some(GHOST.to_owned()) } else { editor }
}

/// The login GitHub gives an account it no longer names.
const GHOST: &str = "ghost";

/// The account at `key` of a GraphQL node, with `[bot]` for an app, as REST names it: GraphQL
/// names an app `__typename` `Bot`, with its login without `[bot]`. `None` when there is none:
/// a comment never edited, or a deleted account.
fn actor(node: &Value, key: &str) -> Option<String> {
    let account = node.get(key).filter(|account| **account != Value::Null)?;
    let login = account.get("login").and_then(Value::as_str)?;
    let is_app = account.get("__typename").and_then(Value::as_str) == Some("Bot");
    Some(if is_app { format!("{login}[bot]") } else { login.to_owned() })
}

/// The thread `node` if the app `reviewer`, a login with `[bot]`, opened it, and the app
/// resolved it itself exactly when `kept` is [`ResolvedBy::Reviewer`].
fn reviewer_thread(
    node: &Value,
    reviewer: &str,
    kept: ResolvedBy,
) -> Result<Option<OpenThread>, String> {
    let bare =
        reviewer.strip_suffix("[bot]").expect("the callers checked that it is an app's login");
    let listed = node.get("comments").and_then(|comments| comments.get("nodes"));
    let comments = listed.and_then(Value::as_array).unwrap_or_default();
    let Some((first, later)) = comments.split_first() else { return Ok(None) };
    let author = |comment: &Value, key: &str| {
        let found = comment.get("author").and_then(|author| author.get(key));
        found.and_then(Value::as_str).unwrap_or_default().to_owned()
    };
    if author(first, "__typename") != "Bot" || author(first, "login") != bare {
        return Ok(None);
    }
    let flag = node.get("isResolved").and_then(Value::as_bool);
    let resolved = flag.ok_or("GitHub sent a thread without `isResolved`")?;
    let resolved_by = node.get("resolvedBy").filter(|resolver| **resolver != Value::Null);
    // GraphQL names an app here as a `User` whose login ends in `[bot]`; one named as a `Bot`
    // gets the `[bot]` too, so that no app is ever taken for a code owner.
    let resolved_by_app =
        resolved_by.and_then(|resolver| resolver.get("__typename")).and_then(Value::as_str)
            == Some("Bot");
    let resolver_login =
        resolved_by.and_then(|resolver| resolver.get("login")).and_then(Value::as_str);
    let resolver = resolver_login.filter(|_| resolved).map(|name| {
        if resolved_by_app && !name.ends_with("[bot]") {
            format!("{name}[bot]")
        } else {
            name.to_owned()
        }
    });
    let resolved_by_it = resolver.as_deref() == Some(reviewer);
    if resolved_by_it != (kept == ResolvedBy::Reviewer) {
        return Ok(None);
    }
    let more = node.get("comments").and_then(|listing| listing.get("pageInfo"));
    let more_replies = more.and_then(|page| page.get("hasNextPage")).and_then(Value::as_bool);
    let replies = later
        .iter()
        .map(|reply| {
            Ok(Reply {
                author: actor(reply, "author").unwrap_or_default(),
                body: optional_string(reply, "body")?,
                editor: editor_of(reply),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Some(OpenThread {
        identifier: string_at(node, &["id"])?,
        path: string_at(node, &["path"])?,
        line: node.get("line").and_then(line_of),
        body: optional_string(first, "body")?,
        body_edited_by_other: editor_of(first).is_some_and(|editor| editor != reviewer),
        body_editor: editor_of(first),
        replies,
        more_replies: more_replies != Some(false),
        // A thread kept for `ResolvedBy::Other` has `resolved_by_it` false, so `resolved`
        // alone gives the same. One kept for `ResolvedBy::Reviewer` gives `true` without
        // `!resolved_by_it`, but `settled_replies_from_json`, which alone keeps those, never
        // reads this field:
        // #[gamma::skip(logical.and_remove_right, reason = "no caller reads it then")]
        resolved_by_other: resolved && !resolved_by_it,
        resolver: resolver.filter(|_| !resolved_by_it),
    }))
}

/// A thread's line, which GitHub sends as `null` once the thread is outdated.
fn line_of(value: &Value) -> Option<u32> {
    let Value::Number(text) = value else { return None };
    let line: u32 = text.parse().ok()?;
    assert!(line > 0, "GitHub counts lines from 1");
    Some(line)
}

/// The JSON request body of a review: `event` on `commit`, with `body`, and one inline
/// comment per `(path, line, text)`, on the head's side.
#[must_use]
pub fn review_request(
    commit: &str,
    event: &str,
    body: &str,
    comments: &[(String, u32, String)],
) -> String {
    assert!(matches!(event, "APPROVE" | "COMMENT"), "the reviewer approves or comments, only");
    assert!(!commit.is_empty(), "a review names the commit it reviewed");
    let rendered: Vec<String> = comments
        .iter()
        .map(|(path, line, text)| {
            format!(
                "{{\"path\": {}, \"line\": {line}, \"side\": \"RIGHT\", \"body\": {}}}",
                json::quote(path),
                json::quote(text)
            )
        })
        .collect();
    format!(
        "{{\"commit_id\": {}, \"event\": {}, \"body\": {}, \"comments\": [{}]}}",
        json::quote(commit),
        json::quote(event),
        json::quote(body),
        rendered.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Reply, conversation_from_json, file_from_json, pull_from_json, review_request,
        settled_replies_from_json, threads_from_json,
    };
    use crate::json::{Value, parse};

    /// A pull request as `GET /repos/{owner}/{repo}/pulls/{number}` answers.
    const PULL: &str = r#"{"user": {"login": "nami-ci[bot]", "type": "Bot"}, "state": "open",
        "draft": false, "title": "t", "body": null,
        "labels": [{"name": "changes-results", "color": "d93f0b"}, {"name": "docs"}],
        "head": {"sha": "abc", "ref": "bot/passes", "repo": {"full_name": "o/n"}},
        "base": {"ref": "main", "sha": "def", "repo": {"full_name": "o/n"}}}"#;

    // Goal: a pull request is read with its author's kind, its draft state, both repositories
    // and its labels' names; a deleted head repository is `None`; a missing field, a missing
    // `labels` array or a label without a name is an error, never "no labels".
    #[test]
    fn pulls_are_read() {
        let pull = PULL;
        let facts = pull_from_json(&parse(pull).unwrap()).unwrap();
        assert!(facts.author_is_app);
        assert!(facts.is_open);
        assert!(!facts.is_draft);
        assert_eq!((facts.head_ref.as_str(), facts.body.as_str()), ("bot/passes", ""));
        assert_eq!(facts.head_repository.as_deref(), Some("o/n"));
        assert_eq!(facts.labels, ["changes-results", "docs"]);
        let both = r#"{"name": "changes-results", "color": "d93f0b"}, {"name": "docs"}"#;
        let unlabelled = pull.replace(both, "");
        let none: [&str; 0] = [];
        assert_eq!(pull_from_json(&parse(&unlabelled).unwrap()).unwrap().labels, none);
        let no_labels = pull.replace(r#""labels": ["#, r#""tags": ["#);
        let refused = pull_from_json(&parse(&no_labels).unwrap());
        assert_eq!(refused, Err("GitHub sent no `labels` array".to_owned()));
        let nameless = pull.replace(r#"{"name": "docs"}"#, r#"{"color": "fff"}"#);
        assert!(pull_from_json(&parse(&nameless).unwrap()).is_err());
        let gone = pull.replace(r#""repo": {"full_name": "o/n"}},"#, r#""repo": null},"#);
        assert_eq!(pull_from_json(&parse(&gone).unwrap()).unwrap().head_repository, None);
        let no_draft = pull.replace(r#""draft": false,"#, "");
        assert!(pull_from_json(&parse(&no_draft).unwrap()).is_err());
    }

    // Goal: a pull request's body is read when it has one, and a body that is not a string is
    // an error, as is each other field the commands need when it is missing: the author's
    // login and kind, the state, the title, the head's and the base's commit, branch and
    // repository.
    #[test]
    fn a_pull_without_a_field_is_an_error() {
        let read = |answer: &str| pull_from_json(&parse(answer).unwrap());
        let with_body = PULL.replace(r#""body": null"#, r#""body": "Why""#);
        assert_eq!(read(&with_body).unwrap().body, "Why");
        let head_repo = r#""ref": "bot/passes", "repo": {"full_name": "o/n"}"#;
        let no_head_repo = PULL.replace(head_repo, r#""ref": "bot/passes""#);
        assert_eq!(read(&no_head_repo), Err("GitHub sent no `head.repo`".to_owned()));
        let wrong = [
            (r#""login": "nami-ci[bot]", "#, ""),
            (r#", "type": "Bot""#, ""),
            (r#""state": "open","#, ""),
            (r#""title": "t","#, ""),
            (r#""body": null"#, r#""body": 1"#),
            (r#""sha": "abc", "#, ""),
            (r#""ref": "bot/passes", "#, ""),
            (head_repo, r#""ref": "bot/passes", "repo": {}"#),
            (r#""ref": "main", "#, ""),
            (r#""sha": "def", "#, ""),
            (r#""sha": "def", "repo": {"full_name": "o/n"}"#, r#""sha": "def", "repo": {}"#),
        ];
        for (field, replacement) in wrong {
            let changed = PULL.replace(field, replacement);
            assert_ne!(changed, PULL, "{field} is in the pull request");
            assert!(read(&changed).is_err(), "without {field}");
        }
    }

    // Goal: a file's patch is read when GitHub sends one, and is `None` when it does not.
    #[test]
    fn files_are_read() {
        let file = parse(r#"{"filename": "a.rs", "patch": "@@ -1 +1 @@\n-a\n+b"}"#).unwrap();
        assert_eq!(file_from_json(&file).unwrap().patch.as_deref(), Some("@@ -1 +1 @@\n-a\n+b"));
        let binary = parse(r#"{"filename": "a.bin"}"#).unwrap();
        assert_eq!(file_from_json(&binary).unwrap().patch, None);
    }

    // Goal: a renamed file keeps its old name, an unrenamed one has none, and an old name that
    // is not a string is an error, never "not renamed".
    #[test]
    fn a_renamed_file_keeps_its_old_name() {
        let renamed = parse(r#"{"filename": "b.txt", "previous_filename": "a.txt"}"#).unwrap();
        let read = file_from_json(&renamed).unwrap();
        assert_eq!((read.path.as_str(), read.previous_path.as_deref()), ("b.txt", Some("a.txt")));
        let kept = parse(r#"{"filename": "a.rs"}"#).unwrap();
        assert_eq!(file_from_json(&kept).unwrap().previous_path, None);
        let odd = parse(r#"{"filename": "b.txt", "previous_filename": 1}"#).unwrap();
        assert!(file_from_json(&odd).is_err(), "a number is no old name");
    }

    // Goal: the open threads are the reviewer app's threads that the app has not resolved: not
    // one it resolved, not one by a user with the same bare login, not another app's; a thread
    // that the author resolved is still open, marked as resolved by another, with its replies
    // and who resolved it, an app with `[bot]` however GraphQL names it; a second page is an
    // error.
    #[test]
    fn only_the_reviewer_s_open_threads_count() {
        let thread = |key: &str, resolver: &str, kind: &str, login: &str| {
            let (resolved, actor) = if resolver.is_empty() {
                ("false", "null".to_owned())
            } else {
                // `Bot:<login>` is an app named as GraphQL names an author.
                let (by_kind, by_login) = resolver.split_once(':').unwrap_or(("User", resolver));
                let actor_json = format!(r#"{{"__typename": "{by_kind}", "login": "{by_login}"}}"#);
                ("true", actor_json)
            };
            format!(
                r#"{{"id": "{key}", "isResolved": {resolved}, "resolvedBy": {actor}, "path": "a.rs",
                "line": 3, "comments": {{"pageInfo": {{"hasNextPage": false}}, "nodes": [{{
                "author": {{"__typename": "{kind}", "login": "{login}"}},
                "body": "**Blocking** x", "createdAt": "2026-11-29T00:00:00Z"}}, {{"author":
                {{"__typename": "Bot", "login": "nami-agent"}}, "editor": {{"__typename": "User",
                "login": "owner"}}, "body": "Not a bug: see a.rs:9",
                "createdAt": "2026-11-29T00:01:00Z"}}]}}}}"#
            )
        };
        let answer = |more: bool, nodes: &[String]| {
            parse(&format!(
                r#"{{"data": {{"repository": {{"pullRequest": {{"reviewThreads": {{"pageInfo":
                {{"hasNextPage": {more}}}, "nodes": [{}]}}}}}}}}}}"#,
                nodes.join(",")
            ))
            .unwrap()
        };
        let nodes = [
            thread("T1", "", "Bot", "nami-reviewer"),
            thread("T2", "nami-reviewer[bot]", "Bot", "nami-reviewer"),
            thread("T3", "", "User", "nami-reviewer"),
            thread("T4", "", "Bot", "nami-agent"),
            thread("T5", "nami-agent[bot]", "Bot", "nami-reviewer"),
            thread("T6", "owner", "Bot", "nami-reviewer"),
            thread("T7", "Bot:owner", "Bot", "nami-reviewer"),
        ];
        let open = threads_from_json(&answer(false, &nodes), "nami-reviewer[bot]").unwrap();
        let ids: Vec<(&str, bool)> =
            open.iter().map(|found| (found.identifier.as_str(), found.resolved_by_other)).collect();
        assert_eq!(ids, [("T1", false), ("T5", true), ("T6", true), ("T7", true)]);
        let resolvers: Vec<_> = open.iter().map(|found| found.resolver.as_deref()).collect();
        assert_eq!(resolvers, [None, Some("nami-agent[bot]"), Some("owner"), Some("owner[bot]")]);
        assert_eq!(open[0].line, Some(3));
        let reply = Reply {
            author: "nami-agent[bot]".to_owned(),
            body: "Not a bug: see a.rs:9".to_owned(),
            editor: Some("owner".to_owned()),
        };
        assert_eq!(open[1].replies, [reply]);
        assert!(!open[1].more_replies, "every comment was read");
        assert!(super::threads_query().contains("reviewThreads(first:100)"));
        assert!(super::threads_query().contains("comments(first:30)"));
        assert!(threads_from_json(&answer(true, &nodes), "nami-reviewer[bot]").is_err());
        assert!(threads_from_json(&answer(false, &nodes), "nami-reviewer").is_err());
        let read = settled_replies_from_json(&answer(false, &nodes), "nami-reviewer[bot]");
        let settled = read.unwrap();
        assert_eq!(settled.len(), 1, "only T2, the thread the reviewer resolved: {settled:?}");
        assert_eq!(settled[0].author, "nami-agent[bot]");
        assert_eq!(settled[0].editor.as_deref(), Some("owner"));
        assert_eq!(settled[0].created_at, "2026-11-29T00:01:00Z");
        assert!(settled[0].place.ends_with("resolved thread on `a.rs`"), "{settled:?}");
    }

    /// An open thread's fields, before its comments.
    const THREAD: &str =
        r#""id": "T1", "isResolved": false, "resolvedBy": null, "path": "a.rs", "line": 3"#;

    /// The first comment of a thread that the reviewer app opened, never edited.
    const FIRST: &str = r#"{"author": {"__typename": "Bot", "login": "nami-reviewer"},
        "editor": null, "body": "**Blocking** x", "createdAt": "2026-11-29T00:00:00Z"}"#;

    /// The answer to the threads query with one thread: its fields `thread`, and `comments`.
    fn one_thread(thread: &str, comments: &str) -> Value {
        parse(&format!(
            r#"{{"data": {{"repository": {{"pullRequest": {{"reviewThreads": {{"pageInfo":
            {{"hasNextPage": false}}, "nodes": [{{{thread}, "comments": {{"pageInfo":
            {{"hasNextPage": false}}, "nodes": [{comments}]}}}}]}}}}}}}}}}"#
        ))
        .unwrap()
    }

    // Goal: a thread's first comment counts as edited by another only when someone other
    // than the reviewer app edited it, who is named; with no editor, or the app itself as the
    // editor, it does not.
    #[test]
    fn a_first_comment_edited_by_another_is_marked() {
        let read = |editor: &str| {
            let first = FIRST.replace(r#""editor": null"#, &format!(r#""editor": {editor}"#));
            threads_from_json(&one_thread(THREAD, &first), "nami-reviewer[bot]").unwrap()
        };
        let unedited = read("null");
        assert!(!unedited[0].body_edited_by_other, "its first comment has no editor");
        assert_eq!(unedited[0].body_editor, None);
        let by_itself = read(r#"{"__typename": "Bot", "login": "nami-reviewer"}"#);
        assert!(!by_itself[0].body_edited_by_other, "the reviewer app edited it itself");
        let edited = read(r#"{"__typename": "User", "login": "owner"}"#);
        assert!(edited[0].body_edited_by_other, "the owner edited its first comment");
        assert_eq!(edited[0].body_editor.as_deref(), Some("owner"));
    }

    // Goal: a thread is read whole or is an error: its first comment's body is read; a thread
    // without comments is nobody's; no `isResolved` is an error that says so; no `id`, no
    // `path`, or a body of the first comment or of a reply that is not a string is an error.
    // An app that resolved it is named with one `[bot]`, also when GraphQL already adds it.
    #[test]
    fn threads_are_read_whole_or_not_at_all() {
        let read = |thread: &str, comments: &str| {
            threads_from_json(&one_thread(thread, comments), "nami-reviewer[bot]")
        };
        let reply = r#"{"author": {"__typename": "User", "login": "owner"}, "body": "Fixed.",
            "createdAt": "2026-11-29T00:01:00Z"}"#;
        let found = read(THREAD, &format!("{FIRST}, {reply}")).unwrap();
        assert_eq!(
            (found[0].body.as_str(), found[0].replies[0].body.as_str()),
            ("**Blocking** x", "Fixed.")
        );
        assert_eq!(read(THREAD, ""), Ok(vec![]), "a thread without comments is nobody's");
        let unflagged = read(&THREAD.replace(r#""isResolved": false, "#, ""), FIRST);
        assert_eq!(unflagged, Err("GitHub sent a thread without `isResolved`".to_owned()));
        let wrong = [
            read(&THREAD.replace(r#""id": "T1", "#, ""), FIRST),
            read(&THREAD.replace(r#""path": "a.rs", "#, ""), FIRST),
            read(THREAD, &FIRST.replace(r#""**Blocking** x""#, "1")),
            read(THREAD, &format!("{FIRST}, {}", reply.replace(r#""Fixed.""#, "1"))),
        ];
        for (index, answer) in wrong.iter().enumerate() {
            assert!(answer.is_err(), "case {index}: {answer:?}");
        }
        let by_app = THREAD.replace(
            r#""isResolved": false, "resolvedBy": null"#,
            r#""isResolved": true, "resolvedBy": {"__typename": "Bot", "login": "owner[bot]"}"#,
        );
        let resolved = read(&by_app, FIRST).unwrap();
        assert_eq!(resolved[0].resolver.as_deref(), Some("owner[bot]"));
    }

    // Goal: a conversation of another shape is an error: no comments or reviews listing, a
    // review whose state is not a string, a comment or review without `createdAt`.
    #[test]
    fn a_conversation_of_another_shape_is_an_error() {
        let comment = r#"{"author": null, "body": "x", "createdAt": "2026-11-29T01:00:00Z"}"#;
        let review = r#"{"author": null, "body": "y", "state": "COMMENTED", "createdAt": "t"}"#;
        let answer = |comments: &str, reviews: &str| {
            let listing = |key: &str, node: &str| format!(r#""{key}": {{"nodes": [{node}]}}"#);
            let both = [listing("comments", comments), listing("reviews", reviews)].join(", ");
            format!(r#"{{"data": {{"repository": {{"pullRequest": {{{both}}}}}}}}}"#)
        };
        let read = |text: &str| conversation_from_json(&parse(text).unwrap());
        assert_eq!(read(&answer(comment, review)).unwrap().len(), 2);
        let wrong = [
            answer(comment, review).replace(r#""comments""#, r#""notes""#),
            answer(comment, review).replace(r#""reviews""#, r#""notes""#),
            answer(comment, &review.replace(r#""COMMENTED""#, "1")),
            answer(&comment.replace("createdAt", "created"), review),
            answer(comment, &review.replace("createdAt", "created")),
        ];
        for (index, text) in wrong.iter().enumerate() {
            assert!(read(text).is_err(), "case {index}: {text}");
        }
    }

    // Goal: the conversation's comments and the reviews' bodies are read with their authors,
    // an app's with `[bot]`, and who last edited them; a review without a body is no comment.
    #[test]
    fn conversations_are_read() {
        let answer = parse(
            r#"{"data": {"repository": {"pullRequest": {"comments": {"nodes": [{"author":
            {"__typename": "User", "login": "owner"}, "editor": {"__typename": "Bot",
            "login": "nami-agent"}, "body": "Confirmed.", "createdAt": "2026-11-29T01:00:00Z"}]},
            "reviews": {"nodes": [{"author": {"__typename": "User", "login": "owner"},
            "editor": null, "body": "Keep it.", "state": "CHANGES_REQUESTED",
            "createdAt": "2026-11-29T02:00:00Z"}, {"author": {"__typename": "User",
            "login": "owner"}, "editor": null, "body": "", "state": "APPROVED",
            "createdAt": "2026-11-29T03:00:00Z"}, {"author": {"__typename": "User",
            "login": "owner"}, "editor": null, "lastEditedAt": "2026-11-29T05:00:00Z",
            "body": "Edited by a deleted account.", "state": "COMMENTED",
            "createdAt": "2026-11-29T04:00:00Z"}]}}}}}"#,
        )
        .unwrap();
        let found = conversation_from_json(&answer).unwrap();
        assert_eq!(found.len(), 3, "the empty review is no comment: {found:?}");
        assert_eq!(found[2].editor.as_deref(), Some("ghost"), "an unnamed editor is untrusted");
        assert_eq!(found[0].editor.as_deref(), Some("nami-agent[bot]"));
        assert_eq!(found[0].place, "a comment on the pull request's conversation");
        assert_eq!(found[1].place, "the body of a review (changes requested)");
        assert_eq!((found[1].body.as_str(), found[1].editor.as_deref()), ("Keep it.", None));
        assert!(super::conversation_query().contains("comments(last:100)"));
        assert!(super::conversation_query().contains("editor{__typename login} lastEditedAt"));
        assert!(conversation_from_json(&parse("{}").unwrap()).is_err());
    }

    // Goal: a review request is valid JSON with the commit, the event and every comment on
    // the head's side, its text quoted.
    #[test]
    fn review_requests_are_json() {
        let comments = [("a.rs".to_owned(), 7, "say \"why\"".to_owned())];
        let request = review_request("abc", "COMMENT", "body", &comments);
        let value = parse(&request).unwrap();
        assert_eq!(value.get("event").and_then(|event| event.as_str()), Some("COMMENT"));
        let comment = &value.get("comments").unwrap().as_array().unwrap()[0];
        assert_eq!(comment.get("side").and_then(|side| side.as_str()), Some("RIGHT"));
        assert_eq!(comment.get("body").and_then(|body| body.as_str()), Some("say \"why\""));
    }
}
