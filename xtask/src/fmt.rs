//! `cargo xtask fmt [--check]`: formats the tree with the rustfmt of the pinned nightly.
//!
//! The options that fix import layout, item order and comment width are all unstable, so the
//! tree is formatted with a nightly rustfmt (ADR-0033, point 6). It is the nightly that the dylint
//! library already pins in `lints/rust-toolchain.toml`, read from there so that the pin is never
//! written twice. `just fmt`, `just fmt-check`, CI (through `just check`) and the edit hook all
//! format with it, and `cargo xtask doctor` reports it if it is missing.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use crate::doctor;
use crate::hook::TOOLCHAIN_VARIABLES;

/// The file that pins the nightly, relative to the workspace root.
pub const NIGHTLY_FILE: &str = "lints/rust-toolchain.toml";

/// The edition that rustfmt formats a single file in. `cargo fmt` reads it from the manifests.
pub const EDITION: &str = "2024";

/// The directory of the dylint library's UI cases, relative to the workspace root. They are no
/// cargo target, so `cargo fmt` does not see them.
const UI_CASES: &str = "lints/ui";

/// Whether a run rewrites the files or only reports the ones that are not formatted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Rewrite every file that is not formatted.
    Write,
    /// Change nothing; fail if a file is not formatted.
    Check,
}

/// One formatter run: the program, its arguments, and the directory it runs in, relative to the
/// workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// `cargo` or `rustfmt`.
    pub program: &'static str,
    /// The arguments, the first of which picks the pinned nightly.
    pub arguments: Vec<String>,
    /// The directory to run in, relative to the workspace root; empty for the root itself.
    pub directory: &'static str,
}

/// Runs `cargo xtask fmt` with `arguments`: none to format, `--check` to check.
pub fn run(arguments: &[&str]) -> ExitCode {
    let mode = match arguments {
        [] => Mode::Write,
        ["--check"] => Mode::Check,
        _ => {
            eprintln!("usage: cargo xtask fmt [--check]");
            return ExitCode::FAILURE;
        }
    };
    let root = crate::workspace_root();
    let planned = pinned_nightly(&root).and_then(|nightly| {
        let ui_cases = ui_cases(&root)?;
        Ok(runs(&nightly, mode, &ui_cases))
    });
    let runs = match planned {
        Ok(runs) => runs,
        Err(error) => {
            eprintln!("error[fmt]: {error}");
            return ExitCode::FAILURE;
        }
    };
    // Only the `+<nightly>` argument picks the toolchain, not an override that the rustup proxy
    // of `cargo xtask` passed down.
    let [toolchain, toolchain_source] = TOOLCHAIN_VARIABLES;
    let mut failed = false;
    for run in &runs {
        let mut program = Command::new(run.program);
        let command = program
            .args(&run.arguments)
            .current_dir(root.join(run.directory))
            .env_remove(toolchain)
            .env_remove(toolchain_source);
        match command.status() {
            Ok(status) if status.success() => {}
            Ok(_) => failed = true,
            Err(error) => {
                eprintln!(
                    "error[fmt]: cannot run {}: {error}; run `cargo xtask doctor`",
                    run.program
                );
                failed = true;
            }
        }
    }
    if failed {
        eprintln!(
            "fmt: a formatter run failed. Run `just fmt` for files that are not formatted; shorten \
             or split a line that rustfmt cannot fit; run `cargo xtask doctor` if the pinned \
             nightly or its rustfmt is missing"
        );
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// The nightly that the checkout at `root` pins in [`NIGHTLY_FILE`], such as
/// `nightly-2026-08-20`.
///
/// # Errors
///
/// Returns what is wrong if the file cannot be read or names no nightly.
pub fn pinned_nightly(root: &Path) -> Result<String, String> {
    let file = root.join(NIGHTLY_FILE);
    let text = fs::read_to_string(&file)
        .map_err(|error| format!("cannot read {NIGHTLY_FILE}: {error}"))?;
    let channel = doctor::toolchain_channel(&text)
        .ok_or_else(|| format!("{NIGHTLY_FILE} names no toolchain"))?;
    if !channel.starts_with("nightly-") {
        return Err(format!("{NIGHTLY_FILE} pins {channel}, which is no dated nightly"));
    }
    Ok(channel)
}

/// The argument that makes a rustup proxy run `nightly`.
#[must_use]
pub fn toolchain_argument(nightly: &str) -> String {
    assert!(!nightly.is_empty(), "the nightly has a name");
    format!("+{nightly}")
}

/// The formatter runs for the whole tree with `nightly`, in `mode`: the root workspace, the
/// dylint library's workspace, and the library's UI cases, given relative to its directory.
#[must_use]
pub fn runs(nightly: &str, mode: Mode, ui_cases: &[String]) -> Vec<Run> {
    assert!(!ui_cases.is_empty(), "the dylint library has UI cases to format");
    let toolchain = toolchain_argument(nightly);
    let check: &[&str] = match mode {
        Mode::Write => &[],
        Mode::Check => &["--check"],
    };
    let arguments = |fixed: &[&str], files: &[String]| -> Vec<String> {
        let mut arguments = vec![toolchain.clone()];
        arguments.extend(fixed.iter().chain(check).map(|argument| (*argument).to_owned()));
        arguments.extend(files.iter().cloned());
        arguments
    };
    let runs = vec![
        Run { program: "cargo", arguments: arguments(&["fmt", "--all"], &[]), directory: "" },
        Run { program: "cargo", arguments: arguments(&["fmt"], &[]), directory: "lints" },
        Run {
            program: "rustfmt",
            arguments: arguments(&["--edition", EDITION], ui_cases),
            directory: "lints",
        },
    ];
    let checks = usize::from(mode == Mode::Check);
    let checks_as_asked = |run: &Run| {
        run.arguments.iter().filter(|argument| *argument == "--check").count() == checks
    };
    assert!(runs.iter().all(checks_as_asked), "every run checks once in check mode, else never");
    runs
}

/// The UI cases of the dylint library, as paths relative to its directory, sorted.
fn ui_cases(root: &Path) -> Result<Vec<String>, String> {
    let directory = root.join(UI_CASES);
    // One error path for the directory and its entries alike: a test cannot make reading an
    // entry fail, so the test of a missing directory covers the entries' errors too.
    let paths = fs::read_dir(&directory)
        .and_then(|entries| {
            entries.map(|entry| entry.map(|found| found.path())).collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| format!("cannot read {UI_CASES}: {error}"))?;
    let mut cases = Vec::new();
    for path in paths {
        if path.extension().is_some_and(|extension| extension == "rs")
            && let Some(name) = path.file_name().and_then(|name| name.to_str())
        {
            cases.push(format!("ui/{name}"));
        }
    }
    cases.sort();
    if cases.is_empty() {
        return Err(format!("{UI_CASES} holds no `.rs` case"));
    }
    Ok(cases)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Mode, Run, pinned_nightly, runs};
    use crate::tidy::scratch::Scratch;

    // Goal: the pin is read from the real `lints/rust-toolchain.toml`, and a file that names no
    // dated nightly is an error that names the file, never a fallback to another rustfmt.
    #[test]
    fn the_pinned_nightly_is_read_from_the_lints_toolchain() {
        let real = pinned_nightly(&crate::workspace_root()).expect("the real pin is readable");
        assert!(real.starts_with("nightly-2"), "a dated nightly: {real}");
        let scratch = Scratch::new("fmt-pin");
        let missing = pinned_nightly(scratch.root()).expect_err("no file is an error");
        assert!(missing.starts_with("cannot read lints/rust-toolchain.toml"), "{missing}");
        scratch.write("lints/rust-toolchain.toml", "[toolchain]\nchannel = \"1.100.0\"\n");
        let stable = pinned_nightly(scratch.root()).expect_err("a stable pin is an error");
        assert!(stable.contains("no dated nightly"), "{stable}");
        scratch.write("lints/rust-toolchain.toml", "[toolchain]\n");
        let none = pinned_nightly(scratch.root()).expect_err("no channel is an error");
        assert!(none.contains("names no toolchain"), "{none}");
    }

    // Goal: every run picks the nightly with its first argument, covers the root workspace, the
    // lints workspace and the UI cases, and checks only in check mode.
    #[test]
    fn every_run_formats_with_the_nightly() {
        let cases = vec!["ui/a.rs".to_owned(), "ui/b.rs".to_owned()];
        let strings = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
        let written = runs("nightly-2026-08-20", Mode::Write, &cases);
        assert_eq!(
            written,
            vec![
                Run {
                    program: "cargo",
                    arguments: strings(&["+nightly-2026-08-20", "fmt", "--all"]),
                    directory: ""
                },
                Run {
                    program: "cargo",
                    arguments: strings(&["+nightly-2026-08-20", "fmt"]),
                    directory: "lints"
                },
                Run {
                    program: "rustfmt",
                    arguments: strings(&[
                        "+nightly-2026-08-20",
                        "--edition",
                        "2024",
                        "ui/a.rs",
                        "ui/b.rs"
                    ]),
                    directory: "lints"
                },
            ]
        );
        let checked = runs("nightly-2026-08-20", Mode::Check, &cases);
        for run in &checked {
            let checks = run.arguments.iter().filter(|argument| *argument == "--check").count();
            assert_eq!(checks, 1, "{run:?} checks once");
        }
        assert_eq!(
            checked[0].arguments,
            strings(&["+nightly-2026-08-20", "fmt", "--all", "--check"])
        );
    }

    // Goal: the UI cases are found in the real library, relative to its directory and sorted,
    // and a UI directory without a `.rs` case, or none at all, is an error, never an empty list.
    #[test]
    fn ui_cases_are_listed() {
        let cases = super::ui_cases(&crate::workspace_root()).expect("the UI cases are readable");
        let is_case = |case: &String| {
            let path = Path::new(case);
            path.starts_with("ui") && path.extension().is_some_and(|extension| extension == "rs")
        };
        assert!(cases.iter().all(is_case), "{cases:?}");
        assert!(cases.is_sorted(), "{cases:?}");
        assert!(cases.iter().any(|case| case == "ui/main.rs"), "{cases:?}");

        let scratch = Scratch::new("fmt-ui-cases");
        let missing = super::ui_cases(scratch.root()).expect_err("no UI directory is an error");
        assert!(missing.starts_with("cannot read lints/ui: "), "{missing}");
        scratch.write("lints/ui/a.stderr", "");
        assert_eq!(super::ui_cases(scratch.root()), Err("lints/ui holds no `.rs` case".to_owned()));
    }
}
