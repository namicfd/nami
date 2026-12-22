//! What the CI review's model returns, read as untrusted data (ADR-0023, rule 4).
//!
//! The review job runs Claude Code on the pull request with read-only tools, and writes its
//! JSON result to a file. The model read the pull request, so everything it wrote is the pull
//! request's text as far as trust goes. This module reads that file strictly: the shape that
//! [`SCHEMA`] asks for, the reviewers it names, bounded lengths and counts. Anything else is
//! no verdict, never an approval. The text that is posted has its mentions broken, so that no
//! review notifies anyone ([`unmention`]).

use crate::json::{self, Value};

/// The reviewers that the CI review runs, as `.claude/agents/` names them.
pub const REVIEWERS: [&str; 2] = ["tigerstyle-reviewer", "numerics-verifier"];

/// Most blocking findings one review posts. A review with more is no verdict: the pull request
/// is too large to review in one run, or the model went wrong.
pub const BLOCKING_MAX: usize = 30;

/// Most suggestions one review lists.
const SUGGESTIONS_MAX: usize = 20;

/// Most characters of a finding's or a suggestion's text.
const TEXT_CHARS_MAX: usize = 4000;

/// Most characters of the review's summary.
const SUMMARY_CHARS_MAX: usize = 2000;

/// Most threads one review may mark as fixed: as many as the review gate reads on one page.
const FIXED_MAX: usize = 100;

/// Claude Code's `api_error` on a result whose request the subscription's usage limit refused
/// (ADR-20261205-0519). Claude Code sets it, never the model.
const USAGE_LIMIT: &str = "usage_limit_reached";

/// The field of Claude Code's result that counts the requests a safeguard flagged
/// (ADR-20261222-1109).
const SAFETY_STOPS: &str = "safety_stops";

/// The no-verdict reason for [`USAGE_LIMIT`]: nothing is wrong with the PR or the job, and a
/// re-run after the limit resets reviews the head.
const USAGE_LIMIT_REASON: &str = "subscription usage limit reached, re-run later: the \
     maintainer's Claude subscription, which the CI review shares with the maintainer's own \
     sessions, refused the run at one of its usage limits";

/// The JSON schema that the review job passes to Claude Code (`--json-schema`), so that the
/// model's last answer has the shape that [`read_result`] reads.
pub const SCHEMA: &str = r#"{
  "type": "object",
  "additionalProperties": false,
  "required": ["summary", "reviewers_run", "blocking", "suggestions", "fixed_threads", "dropped"],
  "properties": {
    "summary": {"type": "string", "maxLength": 2000},
    "reviewers_run": {
      "type": "array",
      "items": {"enum": ["tigerstyle-reviewer", "numerics-verifier"]}
    },
    "blocking": {
      "type": "array",
      "maxItems": 30,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["reviewer", "path", "line", "body"],
        "properties": {
          "reviewer": {"enum": ["tigerstyle-reviewer", "numerics-verifier"]},
          "path": {"type": "string"},
          "line": {"type": "integer", "minimum": 1},
          "body": {"type": "string", "maxLength": 4000}
        }
      }
    },
    "suggestions": {
      "type": "array",
      "maxItems": 20,
      "items": {"type": "string", "maxLength": 4000}
    },
    "fixed_threads": {"type": "array", "maxItems": 100, "items": {"type": "string"}},
    "dropped": {"type": "integer", "minimum": 0}
  }
}"#;

/// One blocking finding, as the model placed it: a file of the pull request and a line of
/// that file in the pull request's head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The reviewer that found it, one of [`REVIEWERS`].
    pub reviewer: String,
    /// The file, relative to the repository root.
    pub path: String,
    /// The line in the head's version of the file, from 1.
    pub line: u32,
    /// What is wrong, why it matters and what would fix it, with its mentions broken.
    pub body: String,
}

/// A review that ran to the end and answered in the schema's shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Findings {
    /// One paragraph on what was reviewed, with its mentions broken.
    pub summary: String,
    /// The reviewers that ran, each once, in [`REVIEWERS`] order.
    pub reviewers_run: Vec<String>,
    /// The blocking findings: each becomes a review thread.
    pub blocking: Vec<Finding>,
    /// The non-blocking suggestions, listed in the review's body.
    pub suggestions: Vec<String>,
    /// The IDs of the reviewer's open threads that the new head fixes.
    pub fixed_threads: Vec<String>,
    /// How many of the subagents' findings the lead dropped as unconfirmed.
    pub dropped: u32,
}

/// What the review job's result says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The review ran, and these are its findings.
    Reviewed(Findings),
    /// The review gave no verdict, for this reason: nothing is approved.
    NoVerdict(String),
}

/// The review job's result: its outcome, and what it cost as Claude Code reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The findings, or why there are none.
    pub outcome: Outcome,
    /// The run's cost in US dollars, as the number text that Claude Code printed, or `unknown`.
    pub cost: String,
}

/// Reads Claude Code's JSON result (`--output-format json`). Every way it can be wrong is a
/// [`Outcome::NoVerdict`] that says what was wrong, never an error and never a panic: the
/// text is untrusted.
#[must_use]
pub fn read_result(text: &str) -> Answer {
    let parsed = json::parse(text);
    let Ok(value) = parsed else {
        let outcome = Outcome::NoVerdict("the review job's result is not JSON".to_owned());
        return Answer { outcome, cost: "unknown".to_owned() };
    };
    let cost = match value.get("total_cost_usd") {
        Some(Value::Number(number)) => number.clone(),
        _ => "unknown".to_owned(),
    };
    let subtype = value.get("subtype").and_then(Value::as_str).unwrap_or("missing");
    let failed = value.get("is_error").and_then(Value::as_bool) != Some(false);
    let terminal = value.get("terminal_reason").and_then(Value::as_str);
    let api_error = value.get("api_error").and_then(Value::as_str);
    let outcome = if api_error == Some(USAGE_LIMIT) {
        Outcome::NoVerdict(USAGE_LIMIT_REASON.to_owned())
    } else if subtype == "error_max_budget_usd" {
        Outcome::NoVerdict("the review ran over its budget".to_owned())
    } else if let Some(flagged @ 1..) = count(value.get(SAFETY_STOPS)) {
        Outcome::NoVerdict(format!("a safeguard flagged {flagged} of the review's requests"))
    } else if failed && terminal == Some("api_error") {
        let reason = "the review could not reach the model: an API error, or a failed sign-in \
                      through the federation rule or with the subscription's token (the model \
                      job's log says which)";
        Outcome::NoVerdict(reason.to_owned())
    } else if subtype != "success" || failed {
        Outcome::NoVerdict(format!("the review stopped early (`{}`)", plain(subtype)))
    } else if let Some(reason) = why_incomplete(&value) {
        Outcome::NoVerdict(reason)
    } else {
        match value.get("structured_output").map(findings_from) {
            Some(Ok(findings)) => Outcome::Reviewed(findings),
            Some(Err(reason)) => Outcome::NoVerdict(format!("the review's answer {reason}")),
            None => Outcome::NoVerdict("the review gave no structured answer".to_owned()),
        }
    };
    assert!(!cost.is_empty(), "a cost is named, if only as unknown");
    Answer { outcome, cost }
}

/// Why a run that ended as a success still leaves no verdict, if it does: Claude Code counted a
/// failed reviewer, or gave no count of the failed reviewers or of the safeguards' flags
/// (ADR-20261222-1109).
///
/// The lead can still answer after a reviewer failed, and name it as run, so its answer alone
/// does not show the failure. Nor does it show a flag: Claude Code sends a flagged request once
/// more, and the run goes on when that one passes. [`read_result`] has refused a count of 1 flag
/// or more before it calls this.
fn why_incomplete(value: &Value) -> Option<String> {
    if count(value.get(SAFETY_STOPS)).is_none() {
        return Some("the result does not say whether a safeguard flagged a request".to_owned());
    }
    match count(value.get("subagent_stats").and_then(|stats| stats.get("failed"))) {
        Some(0) => None,
        Some(failed) => {
            Some(format!("{failed} of the reviewers failed, so the review is not complete"))
        }
        None => Some("the result does not say whether a reviewer failed".to_owned()),
    }
}

/// `text` if it is a short plain word, as Claude Code's `subtype` is; otherwise `other`, so
/// that no unexpected text reaches the review's body.
fn plain(text: &str) -> &str {
    let is_plain = !text.is_empty()
        && text.len() <= 40
        && text.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_');
    if is_plain { text } else { "other" }
}

/// The findings in `value`, in the shape of [`SCHEMA`]; or what is wrong with them, worded
/// to follow "the review's answer".
fn findings_from(value: &Value) -> Result<Findings, String> {
    let object = value.as_object().ok_or("is not an object")?;
    // The order of the fields does not matter:
    // #[gamma::skip(collection.reverse_array, reason = "only `contains` reads it")]
    let known = ["summary", "reviewers_run", "blocking", "suggestions", "fixed_threads", "dropped"];
    if let Some((key, _)) = object.iter().find(|(key, _)| !known.contains(&key.as_str())) {
        return Err(format!("has an unknown field `{}`", plain(key)));
    }
    let summary = text_at(value, "summary", SUMMARY_CHARS_MAX)?;
    let reviewers_run = reviewers_from(value.get("reviewers_run"))?;
    let blocking = list(value, "blocking", BLOCKING_MAX)?
        .iter()
        .map(finding_from)
        .collect::<Result<Vec<_>, _>>()?;
    let suggestions = list(value, "suggestions", SUGGESTIONS_MAX)?
        .iter()
        .map(|item| bounded(item, "a suggestion", TEXT_CHARS_MAX))
        .collect::<Result<Vec<_>, _>>()?;
    let fixed_threads = list(value, "fixed_threads", FIXED_MAX)?
        .iter()
        .map(thread_id)
        .collect::<Result<Vec<_>, _>>()?;
    let dropped = count(value.get("dropped")).ok_or("has no `dropped` count")?;
    assert!(blocking.len() <= BLOCKING_MAX, "the blocking findings are bounded");
    Ok(Findings { summary, reviewers_run, blocking, suggestions, fixed_threads, dropped })
}

/// The array at `key`, with at most `maximum` items.
fn list<'v>(value: &'v Value, key: &str, maximum: usize) -> Result<&'v [Value], String> {
    let items = value.get(key).and_then(Value::as_array).ok_or(format!("has no `{key}` list"))?;
    if items.len() > maximum {
        return Err(format!("has {} items in `{key}`, more than {maximum}", items.len()));
    }
    Ok(items)
}

/// The reviewers that ran: known names, each once, in [`REVIEWERS`] order; at least one.
fn reviewers_from(value: Option<&Value>) -> Result<Vec<String>, String> {
    let names = value.and_then(Value::as_array).ok_or("has no `reviewers_run` list")?;
    let mut run = Vec::new();
    for reviewer in REVIEWERS {
        let times = names.iter().filter(|name| name.as_str() == Some(reviewer)).count();
        if times > 1 {
            return Err(format!("names `{reviewer}` more than once"));
        }
        if times == 1 {
            run.push(reviewer.to_owned());
        }
    }
    if run.len() != names.len() {
        return Err("names a reviewer that the CI review does not run".to_owned());
    }
    if !run.iter().any(|name| name == "tigerstyle-reviewer") {
        return Err("does not say that `tigerstyle-reviewer` ran, which every review runs".into());
    }
    Ok(run)
}

/// Reads one of the answer's blocking findings: exactly the fields `reviewer`, `path`, `line`
/// and `body`, each checked.
fn finding_from(value: &Value) -> Result<Finding, String> {
    let fields = value.as_object().ok_or("has a finding that is not an object")?;
    if fields.len() != 4 {
        return Err("has a finding with fields other than reviewer, path, line and body".into());
    }
    let reviewer = value.get("reviewer").and_then(Value::as_str).unwrap_or_default();
    if !REVIEWERS.contains(&reviewer) {
        return Err("has a finding by an unknown reviewer".to_owned());
    }
    let path = value.get("path").and_then(Value::as_str).unwrap_or_default();
    if !is_repository_path(path) {
        return Err("has a finding whose path is not a file in the repository".to_owned());
    }
    let positive = count(value.get("line")).filter(|line| *line > 0);
    let line = positive.ok_or("has a finding without a line from 1 on")?;
    let body = text_at(value, "body", TEXT_CHARS_MAX)?;
    if body.trim().is_empty() {
        return Err("has a finding with no text".to_owned());
    }
    Ok(Finding { reviewer: reviewer.to_owned(), path: path.to_owned(), line, body })
}

/// True for a relative path of plain segments: no `..`, no `.`, no empty segment, nothing that
/// starts with `/` and no control character. Whether the pull request changes it is checked
/// when the finding is placed.
fn is_repository_path(path: &str) -> bool {
    // An empty path is one empty segment, which the last check refuses.
    path.len() <= 400
        && !path.chars().any(|character| character.is_control() || "`@\\".contains(character))
        && path.split('/').all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// A review thread's GraphQL node ID: short, and made of the characters GitHub uses.
fn thread_id(value: &Value) -> Result<String, String> {
    let thread_id = value.as_str().ok_or("has a fixed thread that is not a string")?;
    let is_id = !thread_id.is_empty()
        && thread_id.len() <= 100
        && thread_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if !is_id {
        return Err("has a fixed thread whose ID GitHub would not give".to_owned());
    }
    Ok(thread_id.to_owned())
}

/// The string at `key`, bounded and with its mentions broken.
fn text_at(value: &Value, key: &str, maximum: usize) -> Result<String, String> {
    let text = value.get(key).ok_or(format!("has no `{key}`"))?;
    bounded(text, &format!("`{key}`"), maximum)
}

/// The string `value`, at most `maximum` characters, with its mentions broken; `what` names
/// it in the error.
fn bounded(value: &Value, what: &str, maximum: usize) -> Result<String, String> {
    let text = value.as_str().ok_or(format!("has {what} that is not a string"))?;
    let length = text.chars().count();
    if length > maximum {
        return Err(format!("has {what} of {length} characters, more than {maximum}"));
    }
    Ok(unmention(text))
}

/// A non-negative integer that fits `u32`.
fn count(value: Option<&Value>) -> Option<u32> {
    match value {
        Some(Value::Number(text)) => text.parse::<u32>().ok(),
        _ => None,
    }
}

/// `text` with every `@` followed by a zero-width space, so that the review notifies nobody.
///
/// GitHub links `@name` and `@org/team` only when the name follows the `@` directly. Code
/// spans are no exception. Telling a code span from an unmatched backtick needs
/// `CommonMark`'s rules for backtick runs, and a wrong guess leaves a live mention. A zero-width
/// space in code shown in a review costs little.
#[must_use]
pub fn unmention(text: &str) -> String {
    let broken = text.replace('@', "@\u{200B}");
    assert_eq!(broken.matches('@').count(), text.matches('@').count(), "only spaces are added");
    broken
}

#[cfg(test)]
mod tests {
    use super::{Outcome, read_result, unmention};

    /// A result as Claude Code prints it, with `answer` as its structured output.
    fn result(answer: &str) -> String {
        format!(
            r#"{{"type": "result", "subtype": "success", "is_error": false,
                "total_cost_usd": 0.4125, "safety_stops": 0,
                "subagent_stats": {{"spawned": 1, "failed": 0}},
                "structured_output": {answer}}}"#
        )
    }

    const CLEAN: &str = r#"{"summary": "Reviewed the diff.", "reviewers_run":
        ["tigerstyle-reviewer"], "blocking": [], "suggestions": ["Name it `x`."],
        "fixed_threads": ["PRRT_kwDO1"], "dropped": 2}"#;

    /// A run that ended well, with no flag and no failed reviewer, but without an answer.
    const UNANSWERED: &str = r#"{"subtype": "success", "is_error": false, "safety_stops": 0,
        "subagent_stats": {"spawned": 1, "failed": 0}}"#;

    // Goal: a clean answer is read with every field, and its cost is kept as printed; a fixed
    // thread ID may hold a dash.
    #[test]
    fn a_clean_answer_is_read() {
        let read = read_result(&result(CLEAN));
        assert_eq!(read.cost, "0.4125");
        let Outcome::Reviewed(findings) = read.outcome else { panic!("reviewed: {read:?}") };
        assert_eq!(findings.summary, "Reviewed the diff.");
        assert_eq!(findings.suggestions, ["Name it `x`."]);
        assert_eq!(findings.reviewers_run, ["tigerstyle-reviewer"]);
        assert_eq!(findings.blocking, []);
        assert_eq!(findings.fixed_threads, ["PRRT_kwDO1"]);
        assert_eq!(findings.dropped, 2);
        let dashed = read_result(&result(&CLEAN.replace("PRRT_kwDO1", "PRRT_kw-DO1"))).outcome;
        let Outcome::Reviewed(with_dash) = dashed else { panic!("reviewed: {dashed:?}") };
        assert_eq!(with_dash.fixed_threads, ["PRRT_kw-DO1"]);
    }

    // Goal: a blocking finding is read with its place and reviewer, and its mentions broken.
    #[test]
    fn a_blocking_finding_is_read() {
        let blocking = CLEAN.replace(
            r#""blocking": []"#,
            r#""blocking": [{"reviewer": "numerics-verifier", "path": "crates/kernels/src/a.rs",
                "line": 42, "body": "**Blocking**: ask @someone"}]"#,
        );
        let answer = blocking.replace(
            r#"["tigerstyle-reviewer"]"#,
            r#"["numerics-verifier",
            "tigerstyle-reviewer"]"#,
        );
        let Outcome::Reviewed(findings) = read_result(&result(&answer)).outcome else {
            panic!("reviewed")
        };
        assert_eq!(findings.reviewers_run, ["tigerstyle-reviewer", "numerics-verifier"]);
        let finding = &findings.blocking[0];
        assert_eq!((finding.path.as_str(), finding.line), ("crates/kernels/src/a.rs", 42));
        assert_eq!(finding.body, "**Blocking**: ask @\u{200B}someone");
    }

    // Goal: every way the result can be wrong is no verdict, never a review: over budget,
    // stopped, not JSON, no structured output, a missing or unknown field, an unknown
    // reviewer, a path out of the repository or with a `.` segment, a backtick, `@` or a
    // control character, line 0, an empty body, too many findings, a thread ID that is empty
    // or has other characters, and a review without `tigerstyle-reviewer`.
    #[test]
    fn a_wrong_result_is_no_verdict() {
        let finding = |path: &str, line: &str, body: &str| {
            CLEAN.replace(
                r#""blocking": []"#,
                &format!(
                    r#""blocking": [{{"reviewer": "tigerstyle-reviewer", "path": "{path}",
                    "line": {line}, "body": "{body}"}}]"#
                ),
            )
        };
        let many = format!(
            r#""blocking": [{}]"#,
            vec![r#"{"reviewer": "tigerstyle-reviewer", "path": "a", "line": 1, "body": "b"}"#; 31]
                .join(",")
        );
        let cases = [
            r#"{"subtype": "error_max_budget_usd", "is_error": true}"#.to_owned(),
            r#"{"subtype": "error_during_execution", "is_error": true}"#.to_owned(),
            UNANSWERED.to_owned(),
            "not json".to_owned(),
            result("[]"),
            result(&CLEAN.replace(r#", "dropped": 2"#, "")),
            result(&CLEAN.replace(r#""dropped": 2"#, r#""dropped": 2, "approve": true"#)),
            result(&CLEAN.replace("tigerstyle-reviewer", "other-reviewer")),
            result(&CLEAN.replace(r#"["tigerstyle-reviewer"]"#, r#"["numerics-verifier"]"#)),
            result(&finding("../etc/passwd", "1", "x")),
            result(&finding("/abs", "1", "x")),
            result(&finding("a`b.rs", "1", "x")),
            result(&finding("a@b.rs", "1", "x")),
            result(&finding("a\\tb.rs", "1", "x")),
            result(&finding("a.rs", "0", "x")),
            result(&finding("a.rs", "1", " ")),
            result(&CLEAN.replace(r#""blocking": []"#, &many)),
            result(&CLEAN.replace("PRRT_kwDO1", "PRRT kw/DO1")),
            result(&CLEAN.replace(r#""fixed_threads": ["PRRT_kwDO1"], "#, "")),
            result(&CLEAN.replace(r#""summary": "Reviewed the diff.", "#, "")),
            result(&CLEAN.replace(r#""suggestions": ["Name it `x`."],"#, "")),
            result(&finding("./a.rs", "1", "x")),
            result(&CLEAN.replace("PRRT_kwDO1", "")),
        ];
        for case in cases {
            let read = read_result(&case);
            assert!(matches!(read.outcome, Outcome::NoVerdict(_)), "{case}: {read:?}");
        }
    }

    // Goal: a run that the subscription's usage limit stopped is no verdict that says so,
    // even with an answer in it or `is_error` false; another API error is worded as a fault.
    #[test]
    fn a_usage_limit_is_its_own_no_verdict() {
        let limit = r#"{"subtype": "success", "is_error": true, "terminal_reason": "api_error",
            "api_error": "usage_limit_reached", "result": "You've hit your limit"}"#;
        let Outcome::NoVerdict(reason) = read_result(limit).outcome else { panic!("no verdict") };
        assert!(reason.starts_with("subscription usage limit reached, re-run later"), "{reason}");
        let answered = result(CLEAN).replace(
            r#""is_error": false"#,
            r#""is_error": false, "api_error": "usage_limit_reached""#,
        );
        let Outcome::NoVerdict(also) = read_result(&answered).outcome else { panic!("no verdict") };
        assert_eq!(also, super::USAGE_LIMIT_REASON);
        let throttle = limit.replace("usage_limit_reached", "rate_limit");
        let Outcome::NoVerdict(other) = read_result(&throttle).outcome else {
            panic!("no verdict")
        };
        assert!(other.starts_with("the review could not reach the model"), "{other}");
    }

    // Goal: a clean answer is no verdict when Claude Code counted a failed reviewer, and when
    // the count is missing or cannot be read; only a count of 0 lets the answer be read.
    #[test]
    fn a_failed_reviewer_is_no_verdict() {
        let clean = result(CLEAN);
        assert!(matches!(read_result(&clean).outcome, Outcome::Reviewed(_)), "0 failed is read");
        let unknown = "the result does not say whether a reviewer failed";
        let cases = [
            (r#""failed": 1"#, "1 of the reviewers failed, so the review is not complete"),
            (r#""failed": 2"#, "2 of the reviewers failed, so the review is not complete"),
            (r#""failed": "0""#, unknown),
            (r#""completed": 1"#, unknown),
        ];
        for (stats, expected) in cases {
            let read = read_result(&clean.replace(r#""failed": 0"#, stats));
            assert_eq!(read.outcome, Outcome::NoVerdict(expected.to_owned()), "{stats}");
        }
        let without = read_result(&clean.replace("subagent_stats", "other_stats"));
        assert_eq!(without.outcome, Outcome::NoVerdict(unknown.to_owned()));
    }

    // Goal: a run in which a safeguard flagged a request is no verdict that says so, whether it
    // went on to a clean answer or ended in an error; a clean answer without a readable count of
    // the flags is no verdict either.
    #[test]
    fn a_flagged_run_is_no_verdict() {
        let went_on = result(CLEAN).replace(r#""safety_stops": 0"#, r#""safety_stops": 1"#);
        let ended = r#"{"subtype": "success", "is_error": true, "terminal_reason": "api_error",
            "safety_stops": 2, "result": "API Error: safeguards flagged this message"}"#;
        for (run, flagged) in [(went_on.as_str(), 1), (ended, 2)] {
            let reason = format!("a safeguard flagged {flagged} of the review's requests");
            assert_eq!(read_result(run).outcome, Outcome::NoVerdict(reason), "{run}");
        }
        let unknown = "the result does not say whether a safeguard flagged a request";
        for other in [r#""safety_stops": "0""#, r#""other_stops": 0"#] {
            let read = read_result(&result(CLEAN).replace(r#""safety_stops": 0"#, other));
            assert_eq!(read.outcome, Outcome::NoVerdict(unknown.to_owned()), "{other}");
        }
    }

    // Goal: the reason for no verdict never quotes the model's text beyond a plain subtype.
    #[test]
    fn a_reason_quotes_no_model_text() {
        let odd = r#"{"subtype": "@everyone look", "is_error": true}"#;
        let Outcome::NoVerdict(reason) = read_result(odd).outcome else { panic!("no verdict") };
        assert_eq!(reason, "the review stopped early (`other`)");
        // A failed sign-in, as Claude Code reports it: `subtype` success, `is_error` true.
        let sign_in = r#"{"subtype": "success", "is_error": true, "terminal_reason": "api_error",
            "result": "API Error: Token exchange failed with status 400"}"#;
        let Outcome::NoVerdict(api) = read_result(sign_in).outcome else { panic!("no verdict") };
        assert!(api.starts_with("the review could not reach the model"), "{api}");
        let key = result(&CLEAN.replace(r#""dropped""#, r#""@x""#));
        let Outcome::NoVerdict(field) = read_result(&key).outcome else { panic!("no verdict") };
        assert_eq!(field, "the review's answer has an unknown field `other`");
    }

    // Goal: a run that ended well but gave no structured output is no verdict that says so.
    #[test]
    fn a_run_without_an_answer_is_no_verdict() {
        let reason = "the review gave no structured answer".to_owned();
        assert_eq!(read_result(UNANSWERED).outcome, Outcome::NoVerdict(reason));
    }

    // Goal: the reason for no verdict names what is wrong with the answer: not an object, a
    // suggestion or a fixed thread that is not a string, no `dropped` count, a thread ID that
    // GitHub would not give.
    #[test]
    fn a_reason_names_what_is_wrong() {
        let cases = [
            ("[]".to_owned(), "is not an object"),
            (CLEAN.replace("[\"Name it `x`.\"]", "[1]"), "has a suggestion that is not a string"),
            (CLEAN.replace(r#"["PRRT_kwDO1"]"#, "[1]"), "has a fixed thread that is not a string"),
            (CLEAN.replace(r#", "dropped": 2"#, ""), "has no `dropped` count"),
            (
                CLEAN.replace("PRRT_kwDO1", "PRRT kw/DO1"),
                "has a fixed thread whose ID GitHub would not give",
            ),
        ];
        for (answer, wrong) in cases {
            let Outcome::NoVerdict(reason) = read_result(&result(&answer)).outcome else {
                panic!("no verdict: {answer}")
            };
            assert_eq!(reason, format!("the review's answer {wrong}"));
        }
    }

    // Goal: each cap on the answer is exact: at the cap the answer is read, one over it is no
    // verdict: the summary's and a suggestion's characters, the blocking findings, the
    // suggestions, the fixed threads, a path's length and a thread ID's length.
    #[test]
    fn the_answer_s_caps_are_exact() {
        let listed = |item: &str, count: usize| format!("[{}]", vec![item; count].join(","));
        let finding = r#"{"reviewer": "tigerstyle-reviewer", "path": "a", "line": 1, "body": "b"}"#;
        let blocking = |count| {
            CLEAN.replace("\"blocking\": []", &format!("\"blocking\": {}", listed(finding, count)))
        };
        let path = |chars: usize| {
            let long = format!(r#""path": "{}""#, "a".repeat(chars));
            blocking(1).replace(r#""path": "a""#, &long)
        };
        let summary = |chars: usize| CLEAN.replace("Reviewed the diff.", &"s".repeat(chars));
        let suggestion = |chars: usize| CLEAN.replace("Name it `x`.", &"s".repeat(chars));
        let suggestions = |count| CLEAN.replace("[\"Name it `x`.\"]", &listed("\"s\"", count));
        let fixed = |count| CLEAN.replace(r#"["PRRT_kwDO1"]"#, &listed("\"T\"", count));
        let thread = |chars: usize| CLEAN.replace("PRRT_kwDO1", &"T".repeat(chars));
        let caps = [
            (summary(super::SUMMARY_CHARS_MAX), summary(super::SUMMARY_CHARS_MAX + 1)),
            (suggestion(super::TEXT_CHARS_MAX), suggestion(super::TEXT_CHARS_MAX + 1)),
            (blocking(super::BLOCKING_MAX), blocking(super::BLOCKING_MAX + 1)),
            (suggestions(super::SUGGESTIONS_MAX), suggestions(super::SUGGESTIONS_MAX + 1)),
            (fixed(super::FIXED_MAX), fixed(super::FIXED_MAX + 1)),
            (path(400), path(401)),
            (thread(100), thread(101)),
        ];
        for (index, (at_cap, over)) in caps.iter().enumerate() {
            let read = read_result(&result(at_cap)).outcome;
            assert!(matches!(read, Outcome::Reviewed(_)), "cap {index}: {read:?}");
            let refused = read_result(&result(over)).outcome;
            assert!(matches!(refused, Outcome::NoVerdict(_)), "cap {index}: {refused:?}");
        }
    }

    // Goal: every mention is broken, also after an unmatched backtick, inside a
    // double-backtick span and inside a code span.
    #[test]
    fn every_mention_is_broken() {
        let zero_width = '\u{200B}';
        assert_eq!(unmention("@a and `x @ 1`"), format!("@{zero_width}a and `x @{zero_width} 1`"));
        assert_eq!(unmention("x ` @someone"), format!("x ` @{zero_width}someone"));
        assert_eq!(unmention("``a ` b`` @org/team"), format!("``a ` b`` @{zero_width}org/team"));
        assert_eq!(unmention("no mention"), "no mention");
    }
}
