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
    let output = match outcome {
        Ok(output) => output,
        Err(refusal) => {
            eprintln!("agent-token: {refusal}");
            return ExitCode::FAILURE;
        }
    };
    let mut stdout = io::stdout().lock();
    match stdout.write_all(output.as_bytes()).and_then(|()| stdout.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("agent-token: cannot write the output: {error}");
            ExitCode::FAILURE
        }
    }
}
