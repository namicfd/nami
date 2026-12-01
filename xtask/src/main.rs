//! `cargo xtask`: project tooling for nami.
//!
//! Scripts are Rust, not shell, so they are portable and typed (`TIGER_STYLE.md`, Tooling).

use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["tidy"] => run_tidy(),
        ["tidy", "--file", file] => xtask::tidy::cli::tidy_file(file),
        ["tidy", "--root", root] => xtask::tidy::cli::tidy(root, None),
        ["tidy", "--root", root, "--policy", policy] => xtask::tidy::cli::tidy(root, Some(policy)),
        ["rules"] => xtask::tidy::cli::rules(&xtask::workspace_root()),
        ["rules", "--write"] => {
            eprintln!(
                "rules: the rules document is no longer written to a file, because a committed \
                 copy made every two open rule pull requests invalidate each other in the merge \
                 queue; `cargo xtask rules` prints it (ADR-20261201-1517)"
            );
            ExitCode::FAILURE
        }
        ["adr", rest @ ..] => xtask::adr::run(rest),
        ["ratchet", options @ ..] => xtask::ratchet::cli::run(options),
        ["doctor"] => xtask::doctor::run(),
        ["dylint"] => xtask::dylint::run(&xtask::workspace_root()),
        ["protected", options @ ..] => xtask::pr::run_protected(options),
        ["pr-body", options @ ..] => xtask::pr::run_body(options),
        ["hook", event] => xtask::hook::run(event),
        ["task", rest @ ..] => xtask::task::run(rest),
        ["issue", rest @ ..] => xtask::issue::run(rest),
        ["queue", rest @ ..] => xtask::queue::run(rest),
        ["review", rest @ ..] => xtask::review::run(rest),
        _ => {
            eprintln!("usage: cargo xtask tidy [--file <path> | --root <dir> [--policy <dir>]]");
            eprintln!("       | rules | adr <new <--policy|--technical> <slug> | index>");
            eprintln!("       | ratchet <options>");
            eprintln!(
                "       | doctor | dylint | protected [--base <ref>] | pr-body [--base <ref>]"
            );
            eprintln!(
                "       | hook <post-edit|stop|session-start> | task <command> | issue <command>"
            );
            eprintln!("       | queue <command> | review <command>");
            ExitCode::FAILURE
        }
    }
}

fn run_tidy() -> ExitCode {
    let root = xtask::workspace_root();
    match xtask::tidy::check(&root) {
        Ok(violations) if violations.is_empty() => ExitCode::SUCCESS,
        Ok(violations) => {
            for violation in &violations {
                eprintln!("{violation}");
            }
            eprintln!("tidy: {} violation(s)", violations.len());
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("tidy: cannot read the workspace: {error}");
            ExitCode::FAILURE
        }
    }
}
