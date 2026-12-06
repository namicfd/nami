//! `agent-token`: mints the GitHub App tokens that nami's bots act with. The library's docs say
//! how to use it (ADR-20261206-1451).

use std::io::Write;
use std::process::ExitCode;
use std::{env, io};

use agent_token::Curl;

fn main() -> ExitCode {
    let arguments: Vec<String> =
        env::args_os().skip(1).map(|argument| argument.to_string_lossy().into_owned()).collect();
    let stdin = io::stdin();
    let outcome =
        agent_token::run(&arguments, &|name| env::var_os(name), &mut stdin.lock(), &mut Curl);
    // The tests cover `report`, not this call: under Bazel a package's tests cannot run its own
    // binary, so keep stdout and stderr in this order by reading it.
    ExitCode::from(report(outcome, &mut io::stdout().lock(), &mut io::stderr().lock()))
}

/// Writes `outcome` as the callers expect, and returns the exit code: the output alone on
/// `stdout` and 0, or the refusal on `stderr`, after `agent-token: `, with nothing on `stdout`,
/// and 1; 2 if stderr cannot be written either. Callers capture stdout as the token
/// (`GH_TOKEN=$(...)`), so a refusal never reaches it. A failed write to stdout may leave part of
/// the output there, with exit 1: a caller that ignores the exit status, as `GH_TOKEN=$(...) gh`
/// does, then passes a cut token on, which GitHub refuses.
fn report(outcome: Result<String, String>, stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    let refusal = match outcome {
        Ok(output) => {
            let written = stdout.write_all(output.as_bytes()).and_then(|()| stdout.flush());
            let Err(error) = written else { return 0 };
            format!("cannot write the output: {error}")
        }
        Err(refusal) => refusal,
    };
    assert!(!refusal.is_empty(), "a refusal says why");
    match writeln!(stderr, "agent-token: {refusal}") {
        Ok(()) => 1,
        // Nothing more can be reported when stderr fails too; the exit code says so.
        Err(_) => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::report;

    // Goal: the binary's contract with `GH_TOKEN=$(...)` and git: a success writes its output to
    // stdout alone and exits 0; a refusal writes nothing to stdout, one line to stderr after
    // `agent-token: `, and exits 1.
    #[test]
    fn stdout_holds_only_the_output() {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        assert_eq!(report(Ok("ghs_fake\n".to_owned()), &mut stdout, &mut stderr), 0);
        assert_eq!(stdout, b"ghs_fake\n");
        assert!(stderr.is_empty(), "a success writes nothing to stderr");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let refused =
            report(Err("the agents' app never acts in CI".to_owned()), &mut out, &mut err);
        assert_eq!(refused, 1, "a refusal exits 1");
        assert!(out.is_empty(), "a refusal writes nothing to stdout");
        assert_eq!(err, b"agent-token: the agents' app never acts in CI\n");
    }

    // Goal: when stdout cannot be written, the run fails on stderr instead of exiting 0 with a
    // partial token, and exits 2 when stderr cannot be written either.
    #[test]
    fn a_failed_write_is_a_refusal() {
        let mut full: &mut [u8] = &mut [0_u8; 3];
        let mut stderr = Vec::new();
        assert_eq!(report(Ok("ghs_fake\n".to_owned()), &mut full, &mut stderr), 1);
        let message = String::from_utf8(stderr).unwrap();
        assert!(message.starts_with("agent-token: cannot write the output"), "{message}");
        let (mut out, mut err): (&mut [u8], &mut [u8]) = (&mut [0_u8; 3], &mut []);
        let both_fail = report(Ok("ghs_fake\n".to_owned()), &mut out, &mut err);
        assert_eq!(both_fail, 2, "stdout and stderr both fail");
    }
}
