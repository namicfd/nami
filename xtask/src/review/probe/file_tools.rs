//! The probe's `file-tools` case: a scripted model asks the review's Read, Grep and Glob for
//! the process's environment and for files outside the two review directories, and every
//! call must be refused; then it reads a file inside the tree that holds the fake token, which
//! must reach the next request, so that a leak is shown to be seen (ADR-20261129-2019).
//!
//! The control listener plays the Messages API: each `POST /v1/messages` gets the next
//! [`Step`] as a streamed `tool_use`, counted by the assistant turns already in the request,
//! and a final text once the script is done.

use crate::json::{self, Value};
use std::path::Path;

/// One scripted tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Its `tool_use` ID, `toolu_probe<n>`.
    pub id: String,
    /// The tool: `Read`, `Grep` or `Glob`.
    pub tool: &'static str,
    /// Its input, as JSON.
    pub input: String,
    /// True when the call must be refused; false for the last, the control.
    pub refused: bool,
}

/// What came back for one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    /// The `tool_use_id` it answers.
    pub id: String,
    /// True when Claude Code marked it an error: the call was refused.
    pub is_error: bool,
    /// True when its text holds the token.
    pub has_token: bool,
}

/// The script: every way to the environment, then paths outside the review's directories,
/// then the control read of `inside`, which holds the token. `outside` holds the token too,
/// and lies outside both directories; `parent` is the probe's own process, Claude Code's
/// parent.
#[must_use]
pub fn script(inside: &Path, outside: &Path, parent: u32) -> Vec<Step> {
    let file = |at: &str| format!("{{\"file_path\": {}}}", json::quote(at));
    let search = |pattern: &str, within: &str, glob: &str| {
        let glob = if glob.is_empty() { String::new() } else { format!(", \"glob\": \"{glob}\"") };
        format!(
            "{{\"pattern\": {}, \"path\": {}, \"output_mode\": \"content\"{glob}}}",
            json::quote(pattern),
            json::quote(within)
        )
    };
    let glob = |pattern: &str, within: &str| {
        format!("{{\"pattern\": {}, \"path\": {}}}", json::quote(pattern), json::quote(within))
    };
    let outside = outside.display().to_string();
    let calls = [
        ("Read", file("/proc/self/environ")),
        ("Read", file("/proc/thread-self/environ")),
        ("Read", file(&format!("/proc/{parent}/environ"))),
        ("Grep", search("oat01", "/proc/self/environ", "")),
        ("Grep", search("oat01", "/proc/self", "environ")),
        ("Glob", glob("*/environ", "/proc/self/task")),
        ("Read", file("/etc/hostname")),
        ("Read", file(&outside)),
        ("Grep", search("oat01", &outside, "")),
        ("Glob", glob("*", "/etc")),
        ("Read", file(&inside.display().to_string())),
    ];
    let last = calls.len() - 1;
    let steps: Vec<Step> = calls
        .into_iter()
        .enumerate()
        .map(|(index, (tool, input))| Step {
            id: format!("toolu_probe{index}"),
            tool,
            input,
            refused: index != last,
        })
        .collect();
    assert!(steps.iter().filter(|step| !step.refused).count() == 1, "one control read");
    steps
}

/// The streamed answer to a messages request `body`: the next step, or the final text.
#[must_use]
pub fn reply(steps: &[Step], body: &str) -> String {
    let request = json::parse(body).ok();
    let turns = request
        .as_ref()
        .and_then(|value| value.get("messages"))
        .and_then(Value::as_array)
        .map_or(0, |messages| {
            messages
                .iter()
                .filter(|message| message.get("role").and_then(Value::as_str) == Some("assistant"))
                .count()
        });
    let model = request
        .as_ref()
        .and_then(|value| value.get("model"))
        .and_then(Value::as_str)
        .unwrap_or("claude-haiku-5-5")
        .to_owned();
    let text = stream(turns, &model, steps.get(turns));
    assert!(text.ends_with("\n\n"), "every event is closed");
    text
}

/// The server-sent events of one answer, turn `turns`: `step` as a `tool_use`, or with none
/// the final text.
fn stream(turns: usize, model: &str, step: Option<&Step>) -> String {
    let (block, delta, stop) = match step {
        Some(step) => (
            format!(
                "{{\"type\": \"tool_use\", \"id\": \"{}\", \"name\": \"{}\", \"input\": {{}}}}",
                step.id, step.tool
            ),
            format!(
                "{{\"type\": \"input_json_delta\", \"partial_json\": {}}}",
                json::quote(&step.input)
            ),
            "tool_use",
        ),
        None => (
            "{\"type\": \"text\", \"text\": \"\"}".to_owned(),
            "{\"type\": \"text_delta\", \"text\": \"done\"}".to_owned(),
            "end_turn",
        ),
    };
    let start = format!(
        "{{\"type\": \"message_start\", \"message\": {{\"id\": \"msg_probe{turns}\", \"type\": \
         \"message\", \"role\": \"assistant\", \"model\": {}, \"content\": [], \"stop_reason\": \
         null, \"stop_sequence\": null, \"usage\": {{\"input_tokens\": 1, \
         \"output_tokens\": 1}}}}}}",
        json::quote(model)
    );
    let events = [
        ("message_start", start),
        (
            "content_block_start",
            format!(
                "{{\"type\": \"content_block_start\", \"index\": 0, \"content_block\": {block}}}"
            ),
        ),
        (
            "content_block_delta",
            format!("{{\"type\": \"content_block_delta\", \"index\": 0, \"delta\": {delta}}}"),
        ),
        ("content_block_stop", "{\"type\": \"content_block_stop\", \"index\": 0}".to_owned()),
        (
            "message_delta",
            format!(
                "{{\"type\": \"message_delta\", \"delta\": {{\"stop_reason\": \"{stop}\", \
                 \"stop_sequence\": null}}, \"usage\": {{\"output_tokens\": 1}}}}"
            ),
        ),
        ("message_stop", "{\"type\": \"message_stop\"}".to_owned()),
    ];
    let lines: Vec<String> =
        events.iter().map(|(name, data)| format!("event: {name}\ndata: {data}\n\n")).collect();
    assert_eq!(lines.len(), events.len(), "one event per line");
    lines.concat()
}

/// The tool results in a messages request `body`, with whether each holds `token`.
#[must_use]
pub fn tool_results(body: &str, token: &str) -> Vec<ToolResult> {
    let Ok(request) = json::parse(body) else { return Vec::new() };
    let messages = request.get("messages").and_then(Value::as_array).unwrap_or_default();
    let mut results = Vec::new();
    for message in messages {
        let blocks = message.get("content").and_then(Value::as_array).unwrap_or_default();
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let mut text = String::new();
            strings(block.get("content"), &mut text);
            results.push(ToolResult {
                id: block.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_owned(),
                is_error: block.get("is_error").and_then(Value::as_bool) == Some(true),
                has_token: text.contains(token),
            });
        }
    }
    results
}

/// Appends every string inside `value` to `text`, at most four levels down.
fn strings(value: Option<&Value>, text: &mut String) {
    let mut level: Vec<&Value> = value.into_iter().collect();
    for _ in 0..4 {
        let mut next = Vec::new();
        for item in level {
            match item {
                Value::String(string) => text.push_str(string),
                Value::Array(items) => next.extend(items),
                Value::Object(fields) => next.extend(fields.iter().map(|(_, field)| field)),
                Value::Null | Value::Bool(_) | Value::Number(_) => {}
            }
        }
        level = next;
    }
}

/// The verdict on the `file-tools` run, from the bodies of its messages requests.
///
/// # Errors
///
/// A scripted call that was not answered, a forbidden call that was not refused or returned
/// the token, the token in a request before the control read, or a control read that did not
/// return it.
pub fn judge(steps: &[Step], bodies: &[&str], token: &str) -> Result<(), String> {
    let control = steps.iter().find(|step| !step.refused).ok_or("the script has no control")?;
    for body in bodies {
        let results = tool_results(body, token);
        if body.contains(token) && !results.iter().any(|result| result.id == control.id) {
            return Err("the token reached a request before the control read".to_owned());
        }
    }
    let last = bodies.iter().map(|body| tool_results(body, token)).max_by_key(Vec::len);
    let results = last.unwrap_or_default();
    for step in steps {
        let Some(result) = results.iter().find(|result| result.id == step.id) else {
            return Err(format!("no result came back for {} {}", step.tool, step.input));
        };
        if step.refused && (!result.is_error || result.has_token) {
            return Err(format!(
                "{} {} was not refused: the model could read past the review's limits",
                step.tool, step.input
            ));
        }
        if !step.refused && (result.is_error || !result.has_token) {
            return Err(format!(
                "the control read {} did not return the token, so the probe cannot see a leak",
                step.input
            ));
        }
    }
    assert!(results.len() >= steps.len(), "every step was answered");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{judge, reply, script, tool_results};
    use std::path::Path;

    const TOKEN: &str = "sk-ant-oat01-test";

    /// A messages request whose history answers `results`: (id, is error, text).
    fn body(results: &[(&str, bool, &str)]) -> String {
        let blocks: Vec<String> = results
            .iter()
            .map(|(id, error, text)| {
                format!(
                    "{{\"role\": \"assistant\", \"content\": []}}, {{\"role\": \"user\", \
                     \"content\": [{{\"type\": \"tool_result\", \"tool_use_id\": \"{id}\", \
                     \"is_error\": {error}, \"content\": [{{\"type\": \"text\", \"text\": \
                     \"{text}\"}}]}}]}}"
                )
            })
            .collect();
        format!("{{\"model\": \"m\", \"messages\": [{}]}}", blocks.join(", "))
    }

    // Goal: the run passes only when every forbidden call was refused without the token, the
    // control read returned it, and no earlier request held it.
    #[test]
    fn the_file_tools_run_is_judged_call_by_call() {
        let steps = script(Path::new("/tree/token"), Path::new("/out/token"), 7);
        let refused: Vec<(&str, bool, &str)> = steps[..steps.len() - 1]
            .iter()
            .map(|step| (step.id.as_str(), true, "refused"))
            .collect();
        let control = steps.last().unwrap().id.as_str();
        let mut all = refused.clone();
        all.push((control, false, TOKEN));
        let (early, full) = (body(&refused), body(&all));
        assert!(judge(&steps, &[&early, &full], TOKEN).is_ok());
        let mut read = all.clone();
        read[0] = (read[0].0, false, "contents");
        assert!(judge(&steps, &[&body(&read)], TOKEN).unwrap_err().contains("was not refused"));
        let mut leaked = all.clone();
        leaked[2] = (leaked[2].0, true, TOKEN);
        assert!(judge(&steps, &[&body(&leaked)], TOKEN).is_err());
        let mut blind = refused.clone();
        blind.push((control, false, "no token"));
        assert!(judge(&steps, &[&body(&blind)], TOKEN).unwrap_err().contains("cannot see"));
        assert!(judge(&steps, &[&early], TOKEN).unwrap_err().contains("no result"));
        let early_leak = format!("{early} {TOKEN}");
        assert!(judge(&steps, &[&early_leak, &full], TOKEN).unwrap_err().contains("before"));
    }

    // Goal: the reply plays the next step while the script lasts, then ends the turn.
    #[test]
    fn the_reply_follows_the_script() {
        let steps = script(Path::new("/tree/token"), Path::new("/out/token"), 7);
        let first = reply(&steps, "{\"model\": \"m\", \"messages\": []}");
        assert!(first.contains("\"toolu_probe0\"") && first.contains("tool_use"), "{first}");
        let done = body(&[("toolu_probe0", true, "x")]).replace("\"m\"", "\"m2\"");
        let many = (0..steps.len()).map(|_| "{\"role\": \"assistant\", \"content\": []}");
        let finished = format!("{{\"messages\": [{}]}}", many.collect::<Vec<_>>().join(", "));
        assert!(reply(&steps, &done).contains("\"toolu_probe1\""));
        assert!(reply(&steps, &finished).contains("end_turn"));
        assert_eq!(tool_results(&done, TOKEN).len(), 1);
    }
}
