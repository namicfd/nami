//! The command line of the ratchet (ADR-0022).
//!
//! ```text
//! cargo xtask ratchet [observe | judge] --base <dir> --head <dir> [options]
//!
//!   observe:  --out <file>                      write what the head's tools print
//!   judge:    --observations <file>             judge what they printed
//!             [--carried <dir>]                 mutation evidence of an earlier observation
//!   neither:  observe and judge in one process
//!
//!   (--pr <number> --pr-head <sha> [--reviewer <app login>]
//!    | --no-review)                                           judge and neither
//!   [--commits <base>..<head>]                                judge and neither
//!   [--pr-head <sha>] [--commit <sha>]                        observe
//!   [--prior <file>]                                          observe
//!   [--no-mutants] [--work <dir>]                             all
//!   [--head-xtask <file>] [--seed <number>]                   observe and neither
//!
//! cargo xtask ratchet rule-paths [--base <ref>] [--head <ref>]
//! ```
//!
//! `rule-paths` prints the rule paths, as this build names them, that differ between the merge
//! base of the two refs and the head ref, one a line; by default the refs are `origin/main`
//! and `HEAD`. `mutants.yml` leaves their mutants out (ADR-20261203-2351); since CI runs the
//! ratchet with `--no-mutants`, only the nightly `mutants (full)` run tests those of `xtask`
//! (ADR-20261204-2002). It runs the base's xtask, as the ratchet does, so that both agree on
//! what a rule path is.
//!
//! `--base` must be the checkout whose ratchet runs, because the base's tidy judges in-process.
//! `--pr-head` is the pull request's head commit that was judged: reviews count only on it,
//! and the judge gives no verdict if the pull request has moved on. `--commits` names the
//! commits whose trees are judged, for the summary; its head must be the commit that `observe`
//! recorded with `--commit`, if it did. Without `--seed`, the placements are drawn
//! from a seed of the head's content, so that a re-run draws the same ones. `--carried` names a
//! directory with a pull request's `observations.json` and the trees `base/` and `head/` it
//! observed; a merge group's judge reads its mutation evidence when the rule-path diffs are
//! identical, and gives no verdict otherwise ([`super::carry`]). `--prior` names the pull
//! request's previous `observations.json`, whose mutation and null-mutant runs a workspace
//! with the same outcome key takes instead of running them ([`super::reuse`]); one that cannot
//! be read is left out, with a warning, and every mutant runs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;
use std::{env, fs, path};

use super::observations::Observations;
use super::review::GhReviews;
use super::{ReviewSource, Tools, Verdict};
use crate::dylint;
use crate::dylint::FNV_OFFSET;

/// The exit code for "no verdict".
const EXIT_NO_VERDICT: u8 = 2;

/// The usage line, appended to every error about the command line.
const USAGE: &str = "usage: cargo xtask ratchet [observe --out <file> | judge --observations \
                     <file>] --base <dir> --head <dir> [(--pr <number> --pr-head <sha> \
                     [--reviewer <login>]) | --no-review] [--commits <base>..<head>] \
                     [--commit <sha>] [--carried <dir>] [--prior <file>] \
                     [--no-mutants] [--head-xtask <file>] [--seed <number>] [--work <dir>] \
                     | rule-paths [--base <ref>] [--head <ref>]";

/// True for a full commit hash.
fn is_commit(text: &str) -> bool {
    text.len() == 40 && text.chars().all(|character| character.is_ascii_hexdigit())
}

/// Which halves of the ratchet a run does, as the subcommand chooses: observe, judge or both.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mode {
    /// No subcommand: observe and judge in one run.
    Both,
    /// `observe`: run the head's tools and write the observations to this file.
    Observe(PathBuf),
    /// `judge`: judge the observations read from this file.
    Judge(PathBuf),
}

/// The parsed command line.
#[derive(Debug)]
struct Arguments {
    /// What to do, from the subcommand.
    mode: Mode,
    /// `--base`: the base tree, which must be this checkout.
    base: PathBuf,
    /// `--head`: the directory of the tree being judged, whose tools the observer runs.
    head: PathBuf,
    /// `--pr`: the pull request whose reviews are read; `None` with `--no-review`.
    pull: Option<u32>,
    /// `--pr-head`: the pull request's head commit that is judged.
    pull_head: Option<String>,
    /// `--reviewer`: the reviewer app's login, or `None` when the option is absent or empty, as
    /// it is when the repository variable is unset.
    reviewer: Option<String>,
    /// `--commits`: the commits judged, as `<base>..<head>`, for the summary.
    commits: Option<String>,
    /// `--commit`: the commit whose tree `observe` copies.
    commit: Option<String>,
    /// False with `--no-mutants`, which skips mutation testing.
    mutants: bool,
    /// `--head-xtask`: the head's xtask binary; `None` builds it from the head.
    head_xtask: Option<PathBuf>,
    /// `--seed`: the seed of the placements; `None` derives it.
    seed: Option<u64>,
    /// `--work`: the directory for scratch trees and build output.
    work: Option<PathBuf>,
    /// A directory with a pull request's observation and the trees it observed, whose mutation
    /// evidence a merge group's judge reads ([`super::carry`]).
    carried: Option<PathBuf>,
    /// `--prior`: the pull request's previous observations, whose mutation runs `observe`
    /// may reuse ([`super::reuse`]).
    prior: Option<PathBuf>,
}

/// The value `text` of the option `option`, parsed as a number.
fn number<T: FromStr>(option: &str, text: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("`{option}` takes a number, not `{text}`; {USAGE}"))
}

/// Parses the command line after `ratchet`, and checks the options against each other.
fn parse(command_line: &[&str]) -> Result<Arguments, String> {
    let (subcommand, options) = match command_line.first() {
        Some(&"observe") => ("observe", command_line.get(1..).unwrap_or_default()),
        Some(&"judge") => ("judge", command_line.get(1..).unwrap_or_default()),
        _ => ("", command_line),
    };
    let mut rest = options.iter();
    let (mut base, mut head, mut pull, mut reviewer, mut no_review, mut prior) =
        (None, None, None, None, NoReview::Absent, None);
    let (mut pull_head, mut commits, mut commit, mut carried) = (None, None, None, None);
    let (mut mutants, mut head_xtask, mut seed, mut work, mut file) =
        (true, None, None, None, None);
    for _ in 0..options.len() {
        let Some(option) = rest.next() else {
            break;
        };
        let mut value = || rest.next().copied().ok_or(format!("`{option}` needs a value; {USAGE}"));
        match *option {
            "--base" => base = Some(PathBuf::from(value()?)),
            "--head" => head = Some(PathBuf::from(value()?)),
            "--pr" => pull = Some(number::<u32>("--pr", value()?)?).filter(|number| *number > 0),
            "--pr-head" => pull_head = Some(value()?.to_owned()),
            "--commits" => commits = Some(value()?.to_owned()),
            "--commit" => commit = Some(value()?.to_owned()),
            "--reviewer" => reviewer = Some(value()?.to_owned()).filter(|login| !login.is_empty()),
            "--no-review" => no_review = NoReview::Given,
            "--no-mutants" => mutants = false,
            "--head-xtask" => head_xtask = Some(PathBuf::from(value()?)),
            "--seed" => seed = Some(number::<u64>("--seed", value()?)?),
            "--work" => work = Some(PathBuf::from(value()?)),
            "--out" if subcommand == "observe" => file = Some(PathBuf::from(value()?)),
            "--observations" if subcommand == "judge" => file = Some(PathBuf::from(value()?)),
            "--carried" if subcommand == "judge" => carried = Some(PathBuf::from(value()?)),
            "--prior" if subcommand == "observe" => prior = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown option `{other}`; {USAGE}")),
        }
    }
    let mode = mode_of(subcommand, file, pull, no_review)?;
    check_commits(pull, pull_head.as_deref(), commits.as_deref())?;
    if !commit.as_deref().is_none_or(is_commit) {
        return Err(format!("`--commit` takes a full commit; {USAGE}"));
    }
    let (Some(base_path), Some(head_path)) = (base, head) else {
        return Err(format!("`--base` and `--head` are required; {USAGE}"));
    };
    Ok(Arguments {
        mode,
        base: base_path,
        head: head_path,
        pull,
        pull_head,
        reviewer,
        commits,
        commit,
        mutants,
        head_xtask,
        seed,
        work,
        carried,
        prior,
    })
}

/// Whether the command line gives `--no-review`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoReview {
    /// It does not.
    Absent,
    /// It does.
    Given,
}

/// The mode, from the subcommand and its file, checked against the review options `--pr`
/// (`pull`) and `--no-review`.
fn mode_of(
    subcommand: &str,
    file: Option<PathBuf>,
    pull: Option<u32>,
    no_review: NoReview,
) -> Result<Mode, String> {
    let (has_pull, skips_review) = (pull.is_some(), no_review == NoReview::Given);
    let mode = match (subcommand, file) {
        ("observe", Some(out)) => Mode::Observe(out),
        ("judge", Some(observations)) => Mode::Judge(observations),
        ("", None) => Mode::Both,
        _ => return Err(format!("`observe` needs `--out` and `judge` `--observations`; {USAGE}")),
    };
    if matches!(mode, Mode::Observe(_)) && (has_pull || skips_review) {
        return Err(format!("`observe` reads no reviews; {USAGE}"));
    }
    if !matches!(mode, Mode::Observe(_)) && has_pull == skips_review {
        return Err(format!("pass exactly one of `--pr <number>` and `--no-review`; {USAGE}"));
    }
    Ok(mode)
}

/// Checks the commits given: `--pr-head` with `--pr` (`pull`), a full commit, and `--commits`
/// two full commits.
fn check_commits(
    pull: Option<u32>,
    pull_head: Option<&str>,
    commits: Option<&str>,
) -> Result<(), String> {
    if (pull.is_some() && pull_head.is_none()) || !pull_head.is_none_or(is_commit) {
        return Err(format!("`--pr` needs `--pr-head` with the full head commit; {USAGE}"));
    }
    let is_range = |range: &str| {
        range.split_once("..").is_some_and(|(from, to)| is_commit(from) && is_commit(to))
    };
    if !commits.is_none_or(is_range) {
        return Err(format!("`--commits` takes `<base>..<head>`, two full commits; {USAGE}"));
    }
    Ok(())
}

/// The work directory: `--work`, or one in the system's temporary directory named after the
/// head. Never inside the head, whose cargo configuration and toolchain file would then apply
/// to the base's runs.
fn work_directory(work: Option<&Path>, head: &Path) -> Result<PathBuf, String> {
    let chosen = if let Some(given) = work {
        path::absolute(given).map_err(|error| format!("`--work`: {error}"))?
    } else {
        let bytes = head.as_os_str().as_encoded_bytes();
        let name = dylint::fnv1a(FNV_OFFSET, bytes);
        env::temp_dir().join(format!("nami-ratchet-{name:016x}"))
    };
    if chosen.starts_with(head) {
        return Err(format!(
            "the work directory {} is inside the head; pass a `--work` outside it",
            chosen.display()
        ));
    }
    Ok(chosen)
}

/// The prior observations in `file`, or `None`, with a warning, if they cannot be read: reuse
/// only saves time, so without them every mutant runs.
fn prior_observations(file: &Path) -> Option<Observations> {
    assert!(!file.as_os_str().is_empty(), "`--prior` names a file");
    match Observations::read(file) {
        Ok(prior) => Some(prior),
        Err(error) => {
            eprintln!("ratchet observe: the prior observations are not used: {error}");
            None
        }
    }
}

/// Resolves a directory argument to an absolute, canonical path.
fn directory(path: &Path, what: &str) -> Result<PathBuf, String> {
    let canonical =
        fs::canonicalize(path).map_err(|error| format!("{what} `{}`: {error}", path.display()))?;
    if !canonical.is_dir() {
        return Err(format!("{what} `{}` is not a directory", path.display()));
    }
    Ok(canonical)
}

/// `cargo xtask ratchet rule-paths`: prints the changed rule paths, one a line.
fn run_rule_paths(options: &[&str]) -> ExitCode {
    match super::scope::changed_rule_paths(&crate::workspace_root(), options) {
        Ok(paths) => {
            for path in &paths {
                println!("{path}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error[ratchet rule-paths]: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `cargo xtask ratchet`: see the module documentation of [`super`] for the protocol.
pub fn run(options: &[&str]) -> ExitCode {
    if let Some((&"rule-paths", rest)) = options.split_first() {
        return run_rule_paths(rest);
    }
    match run_checked(options) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(verdict)) => {
            for finding in &verdict.findings {
                eprintln!("{finding}");
            }
            print!("{}", verdict.summary());
            if !verdict.findings.is_empty() {
                ExitCode::FAILURE
            } else if verdict.unproven.is_empty() && verdict.failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(EXIT_NO_VERDICT)
            }
        }
        Err(problem) => {
            eprintln!("ratchet: no verdict: {problem}");
            println!("ratchet: no verdict: {problem}");
            ExitCode::from(EXIT_NO_VERDICT)
        }
    }
}

/// Runs the mode; `None` for `observe`, which judges nothing.
fn run_checked(options: &[&str]) -> Result<Option<Verdict>, String> {
    let arguments = parse(options)?;
    let base = directory(&arguments.base, "the base")?;
    let head = directory(&arguments.head, "the head")?;
    let own = directory(&crate::workspace_root(), "this checkout")?;
    if base != own {
        return Err(format!(
            "`--base` must be the checkout whose ratchet runs, {}, because the base's tidy \
             judges in-process; run `cargo xtask ratchet` inside the base",
            own.display()
        ));
    }
    if base == head {
        return Err("`--base` and `--head` are the same tree".to_owned());
    }
    let work = work_directory(arguments.work.as_deref(), &head)?;
    let github = GhReviews::new(&head);
    // Carried evidence that cannot be read fails its step only, and the observations are
    // judged all the same.
    let carried = arguments.carried.as_deref().map(super::carry::Carried::read);
    let tools = Tools {
        head_xtask: arguments.head_xtask.clone(),
        cargo: OsString::from("cargo"),
        work: path::absolute(&work).map_err(|error| format!("`--work`: {error}"))?,
        mutants: arguments.mutants,
        review: arguments.pull.zip(arguments.pull_head.clone()).map(|(pull, pull_head)| {
            ReviewSource {
                reviews: &github,
                pull,
                head: pull_head,
                reviewer: arguments.reviewer.clone(),
            }
        }),
        seed: arguments.seed,
        commits: arguments.commits.clone(),
        pr_head: arguments.pull_head.clone(),
        commit: arguments.commit.clone(),
        carried,
        prior: arguments.prior.as_deref().and_then(prior_observations),
        faults: super::Faults::default(),
    };
    match &arguments.mode {
        Mode::Observe(out) => {
            // Written whatever failed: each failure is recorded in it, and the judge's step for
            // that phase fails on it, while the rest is judged.
            let observed = super::observe(&base, &head, &tools);
            fs::write(out, observed.to_json())
                .map_err(|error| format!("cannot write {}: {error}", out.display()))?;
            for (step, reason) in &observed.failures {
                eprintln!("ratchet observe: {} failed: {reason}", step.name());
            }
            Ok(None)
        }
        Mode::Judge(file) => {
            let read = Observations::read(file);
            let observed = read.as_ref().map_err(String::as_str);
            let judged = super::judge_with(&base, &head, observed, &tools);
            super::settled(&base, &tools, judged).map(Some)
        }
        Mode::Both => {
            super::settled(&base, &tools, super::check_all(&base, &head, &tools)).map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::path::{Path, PathBuf};

    use super::{Mode, parse};
    use crate::ratchet::observations::Observations;
    use crate::tidy::scratch::Scratch;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    // Goal: the options parse into the arguments for each mode.
    #[test]
    fn options_are_parsed() {
        let range = format!("{SHA}..{SHA}");
        let both = parse(&[
            "--base",
            "b",
            "--head",
            "h",
            "--pr",
            "12",
            "--pr-head",
            SHA,
            "--commits",
            &range,
            "--reviewer",
            "r[bot]",
            "--no-mutants",
            "--seed",
            "5",
        ])
        .unwrap();
        assert_eq!(
            (both.pull, both.reviewer.as_deref(), both.mutants, both.seed),
            (Some(12), Some("r[bot]"), false, Some(5))
        );
        assert_eq!(both.mode, Mode::Both);
        assert_eq!((both.pull_head.as_deref(), both.commits), (Some(SHA), Some(range.clone())));
        let observe = parse(&["observe", "--base", "b", "--head", "h", "--out", "o.json"]).unwrap();
        assert_eq!(observe.mode, Mode::Observe("o.json".into()));
        let judge = parse(&[
            "judge",
            "--base",
            "b",
            "--head",
            "h",
            "--observations",
            "o.json",
            "--pr",
            "3",
            "--pr-head",
            SHA,
        ])
        .unwrap();
        assert_eq!((judge.mode, judge.reviewer), (Mode::Judge("o.json".into()), None));
        let empty_reviewer =
            parse(&["--base", "b", "--head", "h", "--pr", "3", "--pr-head", SHA, "--reviewer", ""])
                .unwrap();
        assert_eq!(empty_reviewer.reviewer, None, "an unset repository variable is no reviewer");
    }

    // Goal: `observe` takes the commits it records.
    #[test]
    fn observe_records_its_commits() {
        let recorded = parse(&[
            "observe",
            "--base",
            "b",
            "--head",
            "h",
            "--out",
            "o",
            "--pr-head",
            SHA,
            "--commit",
            SHA,
        ])
        .unwrap();
        assert_eq!(
            (recorded.pull_head.as_deref(), recorded.commit.as_deref()),
            (Some(SHA), Some(SHA))
        );
    }

    // Goal: only `observe` takes `--prior`; prior observations that cannot be read are left
    // out, and readable ones are used.
    #[test]
    fn observe_takes_the_prior_observations() {
        let observing = ["observe", "--base", "b", "--head", "h", "--out", "o", "--prior", "p"];
        assert_eq!(parse(&observing).unwrap().prior, Some(PathBuf::from("p")));
        let judging = ["judge", "--base", "b", "--head", "h", "--observations", "o", "--prior"];
        assert!(parse(&[&judging[..], &["p", "--no-review"]].concat()).is_err(), "judge");
        let scratch = Scratch::new("ratchet-cli-prior");
        scratch.write("prior.json", &Observations::default().to_json());
        scratch.write("broken.json", "{");
        let read = super::prior_observations(&scratch.root().join("prior.json"));
        assert_eq!(read, Some(Observations::default()));
        assert_eq!(super::prior_observations(&scratch.root().join("broken.json")), None);
        assert_eq!(super::prior_observations(&scratch.root().join("missing.json")), None);
    }

    // Goal: the work directory is never inside the head, by default or by choice.
    #[test]
    fn the_work_directory_is_outside_the_head() {
        let head = Path::new("/tmp/nami-head");
        let default = super::work_directory(None, head).unwrap();
        assert!(!default.starts_with(head) && default.starts_with(env::temp_dir()));
        assert!(super::work_directory(Some(&head.join("target")), head).is_err());
        assert_eq!(super::work_directory(Some(Path::new("/w")), head), Ok("/w".into()));
    }

    // Goal: a missing value, an unknown option, a bad number, a mode without its file, neither
    // or both of `--pr` and `--no-review` where reviews are judged, `--pr` without a full
    // `--pr-head`, and a `--commits` that is not two full commits, are errors.
    #[test]
    fn bad_options_are_errors() {
        let errors = [
            vec!["--base", "b", "--head", "h"],
            vec!["--base", "b", "--head", "h", "--pr", "1", "--no-review"],
            vec!["--base", "b", "--head", "h", "--pr", "x"],
            vec!["--base", "b", "--no-review"],
            vec!["--base", "b", "--head", "h", "--no-review", "--fast"],
            vec!["--base"],
            vec!["observe", "--base", "b", "--head", "h"],
            vec!["observe", "--base", "b", "--head", "h", "--out", "o", "--pr", "1"],
            vec!["judge", "--base", "b", "--head", "h", "--out", "o", "--no-review"],
            vec!["--base", "b", "--head", "h", "--no-review", "--seed", "-1"],
            vec!["--base", "b", "--head", "h", "--pr", "1"],
            vec!["--base", "b", "--head", "h", "--pr", "1", "--pr-head", "abc"],
            vec!["--base", "b", "--head", "h", "--no-review", "--commit", "abc"],
            vec!["--base", "b", "--head", "h", "--no-review", "--commits", SHA],
        ];
        for options in errors {
            assert!(parse(&options).is_err(), "{options:?}");
        }
    }
}
