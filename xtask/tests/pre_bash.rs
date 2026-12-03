//! `cargo xtask hook pre-bash` as Claude Code runs it: the payload on stdin, the verdict in the
//! exit code, and the refusal on stderr.

use std::env;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use xtask::json;

/// Runs the built binary's `hook pre-bash` with `payload` on stdin.
fn pre_bash(payload: &str) -> Output {
    let xtask = env::var_os("CARGO_BIN_EXE_xtask")
        .expect("cargo and nextest set CARGO_BIN_EXE_xtask when they run a test");
    let mut child = Command::new(xtask)
        .args(["hook", "pre-bash"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("xtask starts");
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin.write_all(payload.as_bytes()).expect("the payload is written");
    drop(stdin);
    let output = child.wait_with_output().expect("xtask ends");
    assert!(output.stdout.is_empty(), "the hook writes nothing to stdout");
    output
}

/// A `PreToolUse` payload for the Bash `command`, as Claude Code sends it.
fn bash_payload(command: &str) -> String {
    let quoted = json::quote(command);
    let payload = format!(
        "{{\"session_id\":\"s1\",\"cwd\":\"/\",\"hook_event_name\":\"PreToolUse\",\
         \"tool_name\":\"Bash\",\"tool_input\":{{\"command\":{quoted},\"description\":\"d\"}}}}"
    );
    assert!(json::parse(&payload).is_ok(), "the payload is JSON: {payload}");
    payload
}

// Goal: a command with a heredoc is refused with exit code 2, which blocks it, and a message that
// names the operator, the Write tool and `-F <file>`; a command without one runs.
#[test]
fn a_heredoc_is_refused_and_the_rest_runs() {
    let refused = pre_bash(&bash_payload("git commit -F - <<'MSG'\nSubject\n\nBody\nMSG\n"));
    let message = String::from_utf8(refused.stderr).expect("the message is UTF-8");
    assert_eq!(refused.status.code(), Some(2), "refused: {message}");
    assert!(message.starts_with("hook pre-bash: this command holds a heredoc (`<<'MSG'`)"));
    assert!(message.contains("the Write tool"), "names the Write tool: {message}");
    assert!(message.contains("-F <file>"), "names `-F <file>`: {message}");

    for allowed in [
        "git commit -F .claude/worktrees/msg.txt",
        "grep -c x <<< \"$text\"",
        "gh api repos/o/r/pulls --jq '.[] | .n << 2'",
        "echo $((1 << 3))",
    ] {
        let output = pre_bash(&bash_payload(allowed));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{allowed:?} runs: {stderr}");
        assert!(stderr.is_empty(), "{allowed:?} draws no message: {stderr}");
    }
}

// Goal: the hook fails open. A payload that is not JSON, or holds no command, lets the command
// run, so a change in Claude Code's payload can never block every Bash command.
#[test]
fn an_unreadable_payload_lets_the_command_run() {
    for payload in [
        "",
        "not json <<EOF",
        "{\"tool_input\": {\"command\": \"cat <<EOF\"",
        r#"{"tool_name":"Bash"}"#,
        r#"{"tool_input":{"command":42}}"#,
        r#"{"tool_input":"cat <<EOF"}"#,
    ] {
        let output = pre_bash(payload);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{payload:?} lets it run: {stderr}");
    }
}
