//! `cargo xtask ui-clippy <clippy-driver | --rustup> <Cargo.toml> <clippy.toml> <case.rs>...`:
//! clippy's naming lints on the dylint library's UI cases, `lints/ui/*.rs`.
//!
//! The cases are no target of the `nami_lints` crate: `dylint_testing` compiles them with the
//! dylint driver, without clippy, so `cargo clippy` in `lints/` never reads them. This command
//! compiles each case with the given clippy-driver, with the flags of its `// compile-flags:`
//! line, as the UI test does, and fails when a lint of the `[lints.clippy]` table of the given
//! manifest, configured by the given `clippy.toml`, reports in it. Only that table's lints run:
//! the cases break clippy's other lints on purpose (`f64::max`, an empty `if`,
//! `std::mem::forget`), as they are the input that the dylint lints must report.
//!
//! Every case must compile, except those in [`NOT_COMPILING`], which must fail to: a case that
//! does not compile hides its names from clippy. The command fails as well on a driver,
//! manifest, `clippy.toml` or case that is not a file, and on no case at all. `just clippy`
//! runs it with [`RUSTUP`] in the driver's place, which picks rustup's clippy-driver of the
//! nightly that `lints/rust-toolchain.toml` pins, and the genrule `//lints:ui_clippy` with the
//! toolchain's, under `--config=dylint`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, process};

use crate::fmt;
use crate::hook::TOOLCHAIN_VARIABLES;

/// The driver argument that picks rustup's clippy-driver of the pinned nightly.
pub const RUSTUP: &str = "--rustup";

/// The cases that do not compile on purpose, by file name: the compiler's error is what their
/// UI test expects.
pub const NOT_COMPILING: [&str; 1] = ["test_gate_malformed_cfg.rs"];

/// The edition that the UI test compiles the cases in (`ui_cases` in `lints/src/lib.rs`).
const EDITION: &str = "--edition=2024";

/// The line that gives a case's extra compiler flags, as compiletest reads it.
const FLAGS_LINE: &str = "// compile-flags: ";

/// What the driver did with one case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Whether a lint of the table reported in the case.
    pub reported: bool,
    /// Whether the driver exited successfully.
    pub compiled: bool,
}

/// How every case is compiled: the driver, its toolchain, its configuration, the lints it
/// denies and the directory it writes to.
struct Driver {
    /// The clippy-driver.
    program: PathBuf,
    /// The toolchain's directory, above the driver's `bin/`.
    sysroot: PathBuf,
    /// The directory of `clippy.toml`, for `CLIPPY_CONF_DIR`.
    conf_dir: PathBuf,
    /// The lints of the table, every one denied.
    lints: Vec<String>,
    /// The directory the metadata goes to, removed after the run.
    out: PathBuf,
}

/// Runs the command with `options`: the driver, the manifest, the `clippy.toml`, then the cases.
pub fn run(options: &[&str]) -> ExitCode {
    let [driver, manifest, config, cases @ ..] = options else {
        return usage();
    };
    if cases.is_empty() {
        return usage();
    }
    let program = if *driver == RUSTUP {
        match rustup_driver() {
            Ok(program) => program,
            Err(error) => {
                eprintln!("error[ui-clippy]: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        PathBuf::from(driver)
    };
    let temporary = env::temp_dir();
    let inputs = Inputs {
        driver: &program,
        manifest: Path::new(manifest),
        config: Path::new(config),
        temporary: &temporary,
    };
    match check(&inputs, cases) {
        Ok(failures) if failures.is_empty() => ExitCode::SUCCESS,
        Ok(failures) => {
            for failure in &failures {
                eprintln!("error[ui-clippy]: {failure}");
            }
            eprintln!("{}", crate::WAY_OUT);
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("error[ui-clippy]: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Prints the usage and fails.
fn usage() -> ExitCode {
    eprintln!(
        "usage: cargo xtask ui-clippy <clippy-driver | {RUSTUP}> <Cargo.toml> <clippy.toml> \
         <case.rs>..."
    );
    ExitCode::FAILURE
}

/// The clippy-driver of the nightly that `lints/rust-toolchain.toml` pins, as rustup has it.
///
/// # Errors
///
/// Returns what is wrong when the pin cannot be read, or rustup cannot name the driver.
fn rustup_driver() -> Result<PathBuf, String> {
    let nightly = fmt::pinned_nightly(&crate::workspace_root())?;
    let [toolchain, toolchain_source] = TOOLCHAIN_VARIABLES;
    let output = Command::new("rustup")
        .args(["which", "--toolchain", &nightly, "clippy-driver"])
        .env_remove(toolchain)
        .env_remove(toolchain_source)
        .output()
        .map_err(|error| format!("cannot run rustup: {error}; run `cargo xtask doctor`"))?;
    if !output.status.success() {
        return Err(format!(
            "rustup has no clippy-driver for {nightly}: {}; run `cargo xtask doctor`",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    assert!(path.is_absolute(), "rustup names the driver by its full path: {}", path.display());
    Ok(path)
}

/// What [`check`] reads and where it writes.
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    /// The clippy-driver, in a toolchain's `bin/`.
    pub driver: &'a Path,
    /// The manifest whose `[lints.clippy]` table names the lints.
    pub manifest: &'a Path,
    /// The `clippy.toml` that configures them.
    pub config: &'a Path,
    /// The directory below which the compiled metadata goes, in a directory of its own that the
    /// check removes when it ends: the system's temporary directory, or a test's scratch tree.
    pub temporary: &'a Path,
}

/// Checks every case, and returns one message per failing case.
///
/// # Errors
///
/// Returns what is wrong when the check cannot run: a file that is not there, a table it cannot
/// read, or a driver it cannot start.
pub fn check(inputs: &Inputs<'_>, cases: &[&str]) -> Result<Vec<String>, String> {
    assert!(!cases.is_empty(), "the command is given cases to check");
    let Inputs { driver, manifest, config, temporary } = *inputs;
    for (what, path) in [("clippy-driver", driver), ("manifest", manifest), ("clippy.toml", config)]
    {
        if !path.is_file() {
            return Err(format!("the {what} `{}` is not a file", path.display()));
        }
    }
    let text = fs::read_to_string(manifest)
        .map_err(|error| format!("cannot read {}: {error}", manifest.display()))?;
    let lints = table_lints(&text).map_err(|error| format!("{}: {error}", manifest.display()))?;
    let sysroot = driver.parent().and_then(Path::parent).map(PathBuf::from).ok_or_else(|| {
        format!("the clippy-driver `{}` is not in a toolchain's bin/", driver.display())
    })?;
    let out = temporary.join(format!("nami-ui-clippy-{}", process::id()));
    fs::create_dir_all(&out)
        .map_err(|error| format!("cannot create {}: {error}", out.display()))?;
    let run =
        Driver { program: driver.to_path_buf(), sysroot, conf_dir: config_dir(config), lints, out };
    let checked = cases.iter().try_fold(Vec::new(), |mut failures, case| {
        let (outcome, report) = compile(&run, Path::new(case))?;
        if let Some(failure) = judge(case, outcome) {
            eprint!("{report}");
            failures.push(failure);
        }
        Ok::<_, String>(failures)
    });
    if let Err(error) = fs::remove_dir_all(&run.out) {
        eprintln!("ui-clippy: cannot remove {}: {error}", run.out.display());
    }
    let failures = checked?;
    assert!(failures.len() <= cases.len(), "at most one failure per case");
    Ok(failures)
}

/// The lints of the `[lints.clippy]` table of the manifest `text`, in order.
///
/// # Errors
///
/// Returns what is wrong when the table is missing or empty, or holds a line in any form but
/// `name = "level"`, such as an inline table, which would otherwise be read as no lint.
pub fn table_lints(text: &str) -> Result<Vec<String>, String> {
    let mut lines = text.lines().skip_while(|line| line.trim() != "[lints.clippy]");
    if lines.next().is_none() {
        return Err("has no [lints.clippy] table to run on the UI cases".to_owned());
    }
    let mut lints = Vec::new();
    for raw in lines.take_while(|raw| !raw.starts_with('[')) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = line
            .split_once(" = ")
            .filter(|(name, level)| plain_name(name) && quoted_level(level))
            .map(|(name, _)| name.to_owned())
            .ok_or_else(|| {
                format!("`{line}` in [lints.clippy] is not `name = \"level\"`, the form read here")
            })?;
        lints.push(name);
    }
    if lints.is_empty() {
        return Err("has an empty [lints.clippy] table".to_owned());
    }
    assert!(lints.iter().all(|name| plain_name(name)), "every lint is a plain name");
    Ok(lints)
}

/// Whether `name` is a lint's name: lowercase letters and underscores.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|letter| letter.is_ascii_lowercase() || letter == '_')
}

/// Whether `level` is a quoted lint level, such as `"warn"`.
fn quoted_level(level: &str) -> bool {
    level.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).is_some_and(|inner| {
        !inner.is_empty()
            && inner.chars().all(|letter| letter.is_ascii_lowercase() || letter == '-')
    })
}

/// The extra compiler flags that the `// compile-flags:` line of the case `text` gives.
#[must_use]
pub fn compile_flags(text: &str) -> Vec<String> {
    let flags: Vec<String> = text
        .lines()
        .find_map(|line| line.strip_prefix(FLAGS_LINE))
        .map_or_default(|rest| rest.split_whitespace().map(str::to_owned).collect());
    assert!(flags.iter().all(|flag| !flag.is_empty()), "no flag is empty");
    flags
}

/// The arguments that compile `case` with `flags`, only the `lints` denied, into `out`.
#[must_use]
pub fn arguments(sysroot: &Path, flags: &[String], lints: &[String], out: &Path) -> Vec<String> {
    assert!(!lints.is_empty(), "at least one lint runs");
    let mut arguments = vec!["--sysroot".to_owned(), sysroot.display().to_string()];
    arguments.push(EDITION.to_owned());
    arguments.extend(flags.iter().cloned());
    arguments.extend(["-A", "warnings", "-A", "clippy::all"].map(str::to_owned));
    for lint in lints {
        arguments.extend(["-D".to_owned(), format!("clippy::{lint}")]);
    }
    arguments.extend(["--emit=metadata".to_owned(), "--out-dir".to_owned()]);
    arguments.push(out.display().to_string());
    assert!(arguments.len() >= 10, "the fixed arguments and one denied lint");
    arguments
}

/// Compiles `case` with the driver, and says whether a lint it denies reported and whether it
/// compiled, with its report ([`reports`]).
fn compile(driver: &Driver, case: &Path) -> Result<(Outcome, String), String> {
    let text = fs::read_to_string(case)
        .map_err(|error| format!("the UI case `{}` is not a file: {error}", case.display()))?;
    let [toolchain, toolchain_source] = TOOLCHAIN_VARIABLES;
    let output = Command::new(&driver.program)
        .args(arguments(&driver.sysroot, &compile_flags(&text), &driver.lints, &driver.out))
        .arg(case)
        .env("CLIPPY_CONF_DIR", &driver.conf_dir)
        .env_remove(toolchain)
        .env_remove(toolchain_source)
        .output()
        .map_err(|error| format!("cannot run {}: {error}", driver.program.display()))?;
    let report = String::from_utf8_lossy(&output.stderr);
    let outcome =
        Outcome { reported: reports(&report, &driver.lints), compiled: output.status.success() };
    assert!(!(outcome.reported && outcome.compiled), "a denied lint fails the compilation");
    Ok((outcome, report.into_owned()))
}

/// Whether clippy's `report` holds a finding of one of `lints`.
///
/// Every finding carries a help line that ends in the link to its lint's documentation,
/// `index.html#<name>`, which tells it from a compiler error and from another lint's finding.
#[must_use]
pub fn reports(report: &str, lints: &[String]) -> bool {
    assert!(!lints.is_empty(), "at least one lint to look for");
    let links: Vec<String> =
        lints.iter().map(|lint| format!("rust-clippy/master/index.html#{lint}")).collect();
    let found = report.lines().any(|line| links.iter().any(|link| line.ends_with(link.as_str())));
    assert!(!found || !report.is_empty(), "a finding is in the report");
    found
}

/// The directory that holds `config`, for `CLIPPY_CONF_DIR`: `.` for a bare file name, whose
/// parent is the empty path, which clippy cannot read as a directory.
#[must_use]
pub fn config_dir(config: &Path) -> PathBuf {
    assert!(config.file_name().is_some(), "{} names a file", config.display());
    let directory = config
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    assert!(!directory.as_os_str().is_empty(), "the directory is never the empty path");
    directory
}

/// The failure of `case` with `outcome`, if it fails: a lint reported, it does not compile
/// though [`NOT_COMPILING`] does not list it, or it compiles though the list does.
#[must_use]
pub fn judge(case: &str, outcome: Outcome) -> Option<String> {
    assert!(!case.is_empty(), "a case has a path");
    let name = Path::new(case).file_name().and_then(|name| name.to_str()).unwrap_or(case);
    let listed = NOT_COMPILING.contains(&name);
    if outcome.reported {
        Some(format!(
            "clippy reports names in {case}; rename them, and re-bless the case's .stderr where \
             the rename changes it (TIGER_STYLE.md, Naming)"
        ))
    } else if !outcome.compiled && !listed {
        Some(format!(
            "{case} does not compile, so clippy cannot read it; fix it, or, if it fails on \
             purpose, add it to NOT_COMPILING in xtask/src/ui_clippy.rs"
        ))
    } else if outcome.compiled && listed {
        Some(format!("{case} compiles, but NOT_COMPILING in xtask/src/ui_clippy.rs lists it"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;
    use std::process::ExitCode;

    use super::{
        Inputs, NOT_COMPILING, Outcome, arguments, check, compile_flags, config_dir, judge,
        reports, run, table_lints,
    };
    use crate::tidy::scratch::Scratch;

    const TABLE: &str = "[package]\nname = \"x\"\n\n[lints.clippy]\n# Names.\n\
                         min_ident_chars = \"warn\"\nrenamed_function_params = \"warn\"\n\n\
                         [workspace]\n";

    // Goal: the lints are read from the `[lints.clippy]` table alone, comments and blank lines
    // skipped, up to the next table.
    #[test]
    fn the_table_s_lints_are_read() {
        let lints = table_lints(TABLE).expect("a plain table");
        assert_eq!(lints, ["min_ident_chars", "renamed_function_params"], "both, in order");
    }

    // Goal: a line in another form, such as an inline table, fails rather than being read as no
    // lint.
    #[test]
    fn an_inline_table_line_fails() {
        let text = TABLE.replace(
            "min_ident_chars = \"warn\"",
            "min_ident_chars = { level = \"warn\", priority = 1 }",
        );
        let error = table_lints(&text).expect_err("an inline table is not read");
        assert!(error.contains("min_ident_chars = {"), "the message names the line: {error}");
    }

    // Goal: a manifest without the table, or with an empty one, fails: no lint would run.
    #[test]
    fn a_missing_or_empty_table_fails() {
        let missing = table_lints("[package]\nname = \"x\"\n").expect_err("no table");
        assert!(missing.contains("no [lints.clippy] table"), "says so: {missing}");
        let empty = table_lints("[lints.clippy]\n# Nothing.\n[workspace]\n").expect_err("empty");
        assert!(empty.contains("empty"), "says so: {empty}");
    }

    // Goal: a case's `// compile-flags:` line gives its flags; a case without one has none.
    #[test]
    fn compile_flags_are_read_from_the_case() {
        assert_eq!(compile_flags("// compile-flags: --test\nfn main() {}\n"), ["--test"], "one");
        assert!(compile_flags("fn main() {}\n").is_empty(), "none without the line");
    }

    // Goal: a bare `clippy.toml`, as `just clippy` passes it, is read from `.`, not from the
    // empty path, which clippy rejects.
    #[test]
    fn the_config_dir_is_never_empty() {
        assert_eq!(config_dir("clippy.toml".as_ref()), Path::new("."), "a bare file name");
        assert_eq!(config_dir("a/b/clippy.toml".as_ref()), Path::new("a/b"), "its directory");
    }

    // Goal: only the table's lints are denied, every other lint allowed, on the given sysroot.
    #[test]
    fn the_arguments_deny_only_the_table_s_lints() {
        let lints = ["min_ident_chars".to_owned()];
        let flags = ["--test".to_owned()];
        let all = arguments("sys".as_ref(), &flags, &lints, "out".as_ref());
        let joined = all.join(" ");
        assert!(joined.starts_with("--sysroot sys --edition=2024 --test"), "{joined}");
        assert!(
            joined.contains("-A warnings -A clippy::all -D clippy::min_ident_chars"),
            "{joined}"
        );
        assert!(joined.ends_with("--emit=metadata --out-dir out"), "{joined}");
    }

    // Goal: a case fails when a lint reports, when it does not compile unlisted, and when a
    // listed case compiles; it passes otherwise.
    #[test]
    fn a_case_is_judged_by_its_outcome() {
        let clean = Outcome { reported: false, compiled: true };
        let broken = Outcome { reported: false, compiled: false };
        let named = Outcome { reported: true, compiled: false };
        let listed = format!("ui/{}", NOT_COMPILING[0]);
        assert_eq!(judge("ui/main.rs", clean), None, "a clean case passes");
        assert_eq!(judge(&listed, broken), None, "a listed case that does not compile passes");
        let report = judge("ui/main.rs", named).expect("a report fails");
        assert!(report.contains("rename them"), "{report}");
        let unlisted = judge("ui/main.rs", broken).expect("an unlisted broken case fails");
        assert!(unlisted.contains("add it to NOT_COMPILING"), "{unlisted}");
        let stale = judge(&listed, clean).expect("a stale entry fails");
        assert!(stale.contains("compiles, but NOT_COMPILING"), "{stale}");
        let listed_report = judge(&listed, named).expect("a report fails a listed case too");
        assert!(listed_report.contains("rename them"), "{listed_report}");
    }

    // Goal: the command fails without cases, and with a driver, manifest, clippy.toml or case
    // that is not a file, before it runs anything.
    #[test]
    fn missing_inputs_fail() {
        let scratch = Scratch::new("ui-clippy-inputs");
        scratch.write("Cargo.toml", TABLE);
        scratch.write("clippy.toml", "");
        scratch.write("bin/clippy-driver", "");
        scratch.write("ui/main.rs", "fn main() {}\n");
        let path = |relative: &str| scratch.root().join(relative).display().to_string();
        let (driver, manifest, config) =
            (path("bin/clippy-driver"), path("Cargo.toml"), path("clippy.toml"));
        let missing = path("bin/none");
        assert_eq!(run(&[&driver, &manifest, &config]), ExitCode::FAILURE, "no cases");
        let cases = [path("ui/main.rs")];
        let case = [cases[0].as_str()];
        for (what, paths) in [
            ("driver", [missing.as_str(), &manifest, &config]),
            ("manifest", [driver.as_str(), &missing, &config]),
            ("clippy.toml", [driver.as_str(), &manifest, &missing]),
        ] {
            let [one, two, three] = paths;
            let inputs = Inputs {
                driver: one.as_ref(),
                manifest: two.as_ref(),
                config: three.as_ref(),
                temporary: scratch.root(),
            };
            let error = check(&inputs, &case).expect_err("a missing input fails");
            assert!(error.contains("is not a file"), "the missing {what}: {error}");
        }
        let absent = [missing.as_str()];
        let inputs = Inputs {
            driver: driver.as_ref(),
            manifest: manifest.as_ref(),
            config: config.as_ref(),
            temporary: scratch.root(),
        };
        let error =
            check(&inputs, &absent).expect_err("a missing case fails before the driver runs");
        assert!(error.contains("the UI case"), "the missing case: {error}");
    }

    /// A finding as clippy prints it: its help line ends in the link to the lint.
    const FINDING: &str = concat!(
        "   = help: for further information visit ",
        "https://rust-lang.github.io/rust-clippy/master/index.html#min_ident_chars",
    );

    // Goal: a report holds a finding when a help line links a lint of the table, not when it
    // links another lint or holds only a compiler error.
    #[test]
    fn a_finding_is_told_from_other_output() {
        let lints = ["min_ident_chars".to_owned(), "renamed_function_params".to_owned()];
        let finding = format!(
            "error: this identifier is 1 character too short\n  --> ui/main.rs:75:32\n\
             {FINDING}\n   = note: requested on the command line with \
             `-D clippy::min-ident-chars`\n\nerror: aborting due to 1 previous error\n"
        );
        assert!(reports(&finding, &lints), "a finding of the table's lint");
        let other = FINDING.replace("#min_ident_chars", "#disallowed_methods");
        assert!(!reports(&other, &lints), "another lint's finding");
        let error = "error[E0308]: mismatched types\n --> ui/broken.rs:2:23\n";
        assert!(!reports(error, &lints), "a compiler error");
        let longer = FINDING.replace("#min_ident_chars", "#min_ident_chars_extra");
        assert!(!reports(&longer, &lints), "a lint whose name only starts with the table's");
    }

    /// Writes an executable `bin/<name>` into `scratch` that runs the shell `body`, and returns
    /// its path.
    fn fake_driver(scratch: &Scratch, name: &str, body: &str) -> String {
        let relative = format!("bin/{name}");
        scratch.write(&relative, &format!("#!/bin/sh\n{body}"));
        let path = scratch.root().join(&relative);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod the driver");
        path.display().to_string()
    }

    // Goal: `check` runs the driver on every case and decides from its exit status and its
    // report: a finding of a table lint fails the case, another error fails an unlisted case, a
    // listed case passes while it does not compile, and a clean case passes. The driver gets
    // `CLIPPY_CONF_DIR`, and the metadata directory is gone when the check ends.
    #[test]
    fn check_runs_the_driver_and_reads_its_report() {
        let scratch = Scratch::new("ui-clippy-driver");
        scratch.write("Cargo.toml", TABLE);
        scratch.write("conf/clippy.toml", "");
        scratch.write("temporary/.keep", "");
        let listed = NOT_COMPILING[0];
        for case in ["clean.rs", "named.rs", "broken.rs", listed] {
            scratch.write(&format!("ui/{case}"), "fn main() {}\n");
        }
        let seen = scratch.root().join("conf-seen");
        let driver = fake_driver(
            &scratch,
            "clippy-driver",
            &format!(
                "for last; do :; done\nprintf '%s' \"$CLIPPY_CONF_DIR\" > '{}'\n\
                 case \"$last\" in\n  *named.rs) printf '%s\\n' '{FINDING}' >&2; exit 1 ;;\n  \
                 *broken.rs|*{listed}) echo 'error[E0308]: mismatched types' >&2; exit 1 ;;\n  \
                 *) exit 0 ;;\nesac\n",
                seen.display()
            ),
        );
        let path = |relative: &str| scratch.root().join(relative);
        let (manifest, config, temporary) =
            (path("Cargo.toml"), path("conf/clippy.toml"), path("temporary"));
        let inputs = Inputs {
            driver: driver.as_ref(),
            manifest: &manifest,
            config: &config,
            temporary: &temporary,
        };
        let cases: Vec<String> = ["clean.rs", "named.rs", "broken.rs", listed]
            .iter()
            .map(|case| path(&format!("ui/{case}")).display().to_string())
            .collect();
        let names: Vec<&str> = cases.iter().map(String::as_str).collect();
        let failures = check(&inputs, &names).expect("the check runs");
        assert_eq!(failures.len(), 2, "the named and the broken case fail: {failures:?}");
        let [named, broken] = [&failures[0], &failures[1]];
        assert!(named.contains("named.rs"), "the first failure is the named case: {named}");
        assert!(named.contains("rename them"), "a finding asks for a rename: {named}");
        assert!(broken.contains("broken.rs"), "the second failure is the broken case: {broken}");
        assert!(broken.contains("does not compile"), "an error is a case that does not compile");
        let conf_dir = fs::read_to_string(&seen).expect("the driver ran");
        assert_eq!(
            Path::new(&conf_dir),
            path("conf"),
            "CLIPPY_CONF_DIR is clippy.toml's directory"
        );
        let left: Vec<_> = fs::read_dir(&temporary).expect("the temporary directory").collect();
        assert_eq!(left.len(), 1, "only .keep is left: the metadata directory is removed");
    }

    // Goal: a listed case that compiles fails, so the list cannot go stale unnoticed.
    #[test]
    fn a_listed_case_that_compiles_fails() {
        let scratch = Scratch::new("ui-clippy-stale");
        scratch.write("Cargo.toml", TABLE);
        scratch.write("clippy.toml", "");
        let listed = format!("ui/{}", NOT_COMPILING[0]);
        scratch.write(&listed, "fn main() {}\n");
        let driver = fake_driver(&scratch, "clippy-driver", "exit 0\n");
        let path = |relative: &str| scratch.root().join(relative);
        let (manifest, config) = (path("Cargo.toml"), path("clippy.toml"));
        let root = scratch.root();
        let inputs = Inputs {
            driver: driver.as_ref(),
            manifest: &manifest,
            config: &config,
            temporary: root,
        };
        let case = path(&listed).display().to_string();
        let failures = check(&inputs, &[case.as_str()]).expect("the check runs");
        assert_eq!(failures.len(), 1, "the stale entry fails: {failures:?}");
        assert!(failures[0].contains("compiles, but NOT_COMPILING"), "{failures:?}");
    }
}
