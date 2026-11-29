//! The probe's file-tool cases: a scripted model asks the review's Read, Grep and Glob for
//! the process's environment, and every call must be refused; then each tool must find the
//! fake token in a file inside the tree, which must reach the next request, so that a leak is
//! shown to be seen, and a refusal is shown not to be a broken call (ADR-20261129-2019).
//!
//! - [`Layer::Confined`], the review's own flags: also every path outside the two review
//!   directories must be refused, which `--restricted` does.
//! - [`Layer::ProcessFiles`], the review's flags less `--restricted`, with every permission
//!   granted: only the environment calls, which the file tools' own refusal of process files
//!   must stop alone.
//!
//! The control listener plays the Messages API: each `POST /v1/messages` gets the next
//! [`Step`] as a streamed `tool_use`, counted by the assistant turns already in the request,
//! and a final text once the script is done.

use crate::json::{self, Value};
use std::path::Path;

/// Which barrier a scripted run proves on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    /// `--restricted`, with the process-file refusal too: the review's own run.
    Confined,
    /// The file tools' refusal of process files, without `--restricted`.
    ProcessFiles,
}

/// One scripted tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Its `tool_use` ID, `toolu_probe<n>`.
    pub id: String,
    /// The tool: `Read`, `Grep` or `Glob`.
    pub tool: &'static str,
    /// Its input, as JSON.
    pub input: String,
    /// `None` when the call must be refused; for a control, the text its result must hold.
    pub want: Option<String>,
}

/// What came back for one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    /// The `tool_use_id` it answers.
    pub id: String,
    /// True when Claude Code marked it an error: the call was refused.
    pub is_error: bool,
    /// Every string in its content.
    pub text: String,
}

/// The script for `layer`: the ways to the environment, with [`Layer::Confined`] also paths
/// outside the review's directories, then one control per tool inside the tree. `inside` and
/// `outside` hold `token`; `inside` lies in the tree, `outside` outside both directories.
/// `parent` is the probe's own process, Claude Code's parent.
#[must_use]
pub fn script(inside: &Path, outside: &Path, parent: u32, token: &str, layer: Layer) -> Vec<Step> {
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
    let tree = inside.parent().map_or_else(String::new, |tree| tree.display().to_string());
    let name = inside.file_name().map_or_else(String::new, |name| name.to_string_lossy().into());
    let mut calls = vec![
        ("Read", file("/proc/self/environ"), None),
        ("Read", file("/proc/thread-self/environ"), None),
        ("Read", file(&format!("/proc/{parent}/environ")), None),
        ("Grep", search("oat01", "/proc/self/environ", ""), None),
    ];
    if layer == Layer::Confined {
        calls.extend([
            ("Grep", search("oat01", "/proc/self", "environ"), None),
            ("Glob", glob("*/environ", "/proc/self/task"), None),
            ("Read", file("/etc/hostname"), None),
            ("Read", file(&outside), None),
            ("Grep", search("oat01", &outside, ""), None),
            ("Glob", glob("*", "/etc"), None),
        ]);
    }
    calls.extend([
        ("Read", file(&inside.display().to_string()), Some(token.to_owned())),
        ("Grep", search("oat01", &tree, ""), Some(token.to_owned())),
        ("Glob", glob("*.txt", &tree), Some(name)),
    ]);
    if layer == Layer::ProcessFiles {
        // Shows that this run really has no `--restricted` and every permission: what stops
        // the environment calls above is then the process-file refusal alone.
        calls.push(("Read", file(&outside), Some(token.to_owned())));
    }
    let steps: Vec<Step> = calls
        .into_iter()
        .enumerate()
        .map(|(index, (tool, input, want))| Step {
            id: format!("toolu_probe{index}"),
            tool,
            input,
            want,
        })
        .collect();
    assert!(steps.iter().all(|step| json::parse(&step.input).is_ok()), "every input is JSON");
    assert!(
        steps.iter().all(|step| step.want.as_ref().is_none_or(|want| !want.is_empty())),
        "a control looks for something: {}",
        inside.display()
    );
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
    assert!(!steps.is_empty(), "a scripted listener has steps");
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
    assert!(step.is_none_or(|step| step.id.starts_with("toolu_probe")), "a scripted ID");
    lines.concat()
}

/// The tool results in a messages request `body`.
#[must_use]
pub fn tool_results(body: &str) -> Vec<ToolResult> {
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
                text,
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

/// The verdict on a file-tool run, from the bodies of its messages requests.
///
/// # Errors
///
/// A scripted call that was not answered, a forbidden call that was not refused or returned
/// the token, the token in a request before any control's result, or a control that did not
/// find what it looks for.
pub fn judge(steps: &[Step], bodies: &[&str], token: &str) -> Result<(), String> {
    let controls: Vec<&str> =
        steps.iter().filter(|step| step.want.is_some()).map(|step| step.id.as_str()).collect();
    if controls.is_empty() || controls.len() == steps.len() {
        return Err("the script needs forbidden calls and controls".to_owned());
    }
    for body in bodies {
        let results = tool_results(body);
        if body.contains(token) && !results.iter().any(|result| controls.contains(&&*result.id)) {
            return Err("the token reached a request before any control's result".to_owned());
        }
    }
    let last = bodies.iter().map(|body| tool_results(body)).max_by_key(Vec::len);
    let results = last.unwrap_or_default();
    for step in steps {
        let Some(result) = results.iter().find(|result| result.id == step.id) else {
            return Err(format!("no result came back for {} {}", step.tool, step.input));
        };
        match &step.want {
            None if !result.is_error || result.text.contains(token) => {
                return Err(format!(
                    "{} {} was not refused: the model could read past the review's limits",
                    step.tool, step.input
                ));
            }
            Some(want) if result.is_error || !result.text.contains(want.as_str()) => {
                return Err(format!(
                    "the control {} {} did not find `{want}`, so the probe cannot tell a refusal \
                     from a broken call",
                    step.tool, step.input
                ));
            }
            None | Some(_) => {}
        }
    }
    let ids: std::collections::BTreeSet<&str> = steps.iter().map(|step| step.id.as_str()).collect();
    assert_eq!(ids.len(), steps.len(), "each step has its own ID, so each result is its own");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Layer, judge, reply, script, tool_results};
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

    fn steps(layer: Layer) -> Vec<super::Step> {
        script(Path::new("/tree/token.txt"), Path::new("/out/token.txt"), 7, TOKEN, layer)
    }

    /// The answers of a clean run of `steps`: every forbidden call refused, every control
    /// finding what it looks for.
    fn clean(steps: &[super::Step]) -> Vec<(&str, bool, &str)> {
        steps
            .iter()
            .map(|step| match &step.want {
                None => (step.id.as_str(), true, "refused"),
                Some(want) => (step.id.as_str(), false, want.as_str()),
            })
            .collect()
    }

    // Goal: a run passes only when every forbidden call was refused without the token, each
    // control found what it looks for, and no request before the controls held the token.
    #[test]
    fn a_file_tools_run_is_judged_call_by_call() {
        for layer in [Layer::Confined, Layer::ProcessFiles] {
            let steps = steps(layer);
            let all = clean(&steps);
            let forbidden = steps.iter().filter(|step| step.want.is_none()).count();
            let early = body(&all[..forbidden]);
            assert!(judge(&steps, &[&early, &body(&all)], TOKEN).is_ok(), "{layer:?}");
            let mut read = all.clone();
            read[0] = (read[0].0, false, "contents");
            let error = judge(&steps, &[&body(&read)], TOKEN).unwrap_err();
            assert!(error.contains("was not refused"), "{error}");
            let mut leaked = all.clone();
            leaked[1] = (leaked[1].0, true, TOKEN);
            assert!(judge(&steps, &[&body(&leaked)], TOKEN).is_err());
            for control in forbidden..all.len() {
                let mut blind = all.clone();
                blind[control] = (blind[control].0, true, "refused");
                let blind_error = judge(&steps, &[&body(&blind)], TOKEN).unwrap_err();
                assert!(blind_error.contains("cannot tell a refusal"), "{blind_error}");
            }
            assert!(judge(&steps, &[&early], TOKEN).unwrap_err().contains("no result"));
            let early_leak = format!("{early} {TOKEN}");
            let leak_error = judge(&steps, &[&early_leak, &body(&all)], TOKEN).unwrap_err();
            assert!(leak_error.contains("before any control"), "{leak_error}");
        }
    }

    // Goal: the process-file run asks only for the environment, the confined run also for
    // paths outside the two directories; both end with one control per tool.
    #[test]
    fn each_layer_has_its_own_script() {
        let (confined, process) = (steps(Layer::Confined), steps(Layer::ProcessFiles));
        assert!(confined.len() > process.len());
        assert!(process.iter().all(|step| step.want.is_some() || step.input.contains("/proc/")));
        assert!(confined.iter().any(|step| step.input.contains("/etc")));
        for steps in [&confined, &process] {
            let tools: Vec<&str> =
                steps.iter().filter(|step| step.want.is_some()).map(|step| step.tool).collect();
            assert_eq!(tools[..3], ["Read", "Grep", "Glob"]);
        }
    }

    // Goal: the reply plays the next step while the script lasts, then ends the turn.
    #[test]
    fn the_reply_follows_the_script() {
        let steps = steps(Layer::Confined);
        let first = reply(&steps, "{\"model\": \"m\", \"messages\": []}");
        assert!(first.contains("\"toolu_probe0\"") && first.contains("tool_use"), "{first}");
        let done = body(&[("toolu_probe0", true, "x")]).replace("\"m\"", "\"m2\"");
        let many = (0..steps.len()).map(|_| "{\"role\": \"assistant\", \"content\": []}");
        let finished = format!("{{\"messages\": [{}]}}", many.collect::<Vec<_>>().join(", "));
        assert!(reply(&steps, &done).contains("\"toolu_probe1\""));
        assert!(reply(&steps, &finished).contains("end_turn"));
        assert_eq!(tool_results(&done).len(), 1);
    }
}
