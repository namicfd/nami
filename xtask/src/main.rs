//! `cargo xtask`: project tooling for nami.
//!
//! Scripts are Rust, not shell, so they are portable and typed (`TIGER_STYLE.md`, Tooling).

use std::env;
use std::process::ExitCode;

use xtask::{
    adr, deny, determinism, doctor, dylint, fmt, hook, issue, pull_request, queue, ratchet, review,
    runs, task, test_integrity, test_run, tidy, ui_clippy,
};

fn main() -> ExitCode {
    let owned: Vec<String> = env::args().skip(1).collect();
    let arguments: Vec<&str> = owned.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["tidy"] => run_tidy(),
        ["tidy", "--file", file] => tidy::cli::tidy_file(file),
        ["tidy", "--part", part] => tidy::cli::tidy_part(part),
        ["tidy", "--root", root] => tidy::cli::tidy(root, None),
        ["tidy", "--root", root, "--policy", policy] => tidy::cli::tidy(root, Some(policy)),
        ["rules"] => tidy::cli::rules(&xtask::workspace_root()),
        ["rules", "--write"] => tidy::cli::refuse_rules_write(),
        ["adr", rest @ ..] => adr::run(rest),
        ["ratchet", "snapshot", options @ ..] => ratchet::snapshot::run(options),
        ["ratchet", options @ ..] => ratchet::cli::run(options),
        ["deny"] => deny::run(&xtask::workspace_root(), &deny::cargo_program()),
        ["determinism", options @ ..] => determinism::run(options),
        ["doctor"] => doctor::run(),
        ["fmt", options @ ..] => fmt::run(options),
        ["dylint"] => dylint::run(&xtask::workspace_root()),
        ["protected", options @ ..] => pull_request::run_protected(options),
        ["pr-body", options @ ..] => pull_request::run_body(options),
        ["hook", event] => hook::run(event),
        ["task", rest @ ..] => task::run(rest),
        ["issue", rest @ ..] => issue::run(rest),
        ["queue", rest @ ..] => queue::run(rest),
        ["review", rest @ ..] => review::run(rest),
        ["runs", rest @ ..] => runs::run(rest),
        ["test-integrity", options @ ..] => test_integrity::run(options),
        ["test", options @ ..] => test_run::run(options),
        ["ui-clippy", options @ ..] => ui_clippy::run(options),
        ["way-out"] => way_out(),
        _ => {
            eprintln!(
                "usage: cargo xtask tidy [--file <path> | --part <sources|documents|references>"
            );
            eprintln!("       | --root <dir> [--policy <dir>]]");
            eprintln!("       | rules | adr <new <--policy|--technical> <slug> | index>");
            eprintln!("       | ratchet <options> | fmt [--check]");
            eprintln!("       | deny | doctor | dylint");
            eprintln!(
                "       | determinism [--write | --profile <profile> | --target-cpu <cpu> | --miri"
            );
            eprintln!("         | --results-version <base>]");
            eprintln!("       | protected [--base <ref>]");
            eprintln!("       | pr-body [--base <ref>]");
            eprintln!("       | hook <post-edit|stop|session-start|pre-bash> | task <command>");
            eprintln!("       | issue <command> | queue <command> | review <command>");
            eprintln!("       | runs latest --head <sha> [--pr <n>] | runs latest --pr <n>");
            eprintln!("       | test-integrity --base <ref> [--root <dir>] [--pr <number>] | test");
            eprintln!("       | ui-clippy <clippy-driver | --rustup> <Cargo.toml> <clippy.toml>");
            eprintln!("         <case.rs>...");
            eprintln!("       | way-out");
            ExitCode::FAILURE
        }
    }
}

/// Runs `cargo xtask tidy` on this workspace and prints every violation.
fn run_tidy() -> ExitCode {
    let root = xtask::workspace_root();
    match tidy::check(&root) {
        Ok(violations) if violations.is_empty() => ExitCode::SUCCESS,
        Ok(violations) => {
            for violation in &violations {
                eprintln!("{violation}");
            }
            eprintln!("{}", tidy::cli::failure_summary(violations.len()));
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("tidy: cannot read the workspace: {error}");
            eprintln!("{}", xtask::WAY_OUT);
            ExitCode::FAILURE
        }
    }
}

/// Prints the sentence that ends every gate failure (ADR-0033, point 8), for a `justfile`
/// recipe whose failing command does not print it itself. It fails, so that the recipe still
/// does.
fn way_out() -> ExitCode {
    eprintln!("{}", xtask::WAY_OUT);
    ExitCode::FAILURE
}
