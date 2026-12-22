//! The command line of the ratchet (ADR-0022).
//!
//! ```text
//! cargo xtask ratchet [observe | judge] --base <dir> --head <dir> [options]
//!
//!   observe:  --out <file>                      write what the head's tools print
//!   judge:    --observations <file>             judge what they printed
//!   neither:  observe and judge in one process
//!
//!   (--pr <number> --pr-head <sha> [--reviewer <app login>] [--review-pending]
//!    | --no-review)                                           judge and neither
//!   [--commits <base>..<head>]                                judge and neither
//!   [--pr-head <sha>] [--commit <sha>]                        observe
//!   [--work <dir>]                                            all
//!   [--head-xtask <file>] [--seed <number>]                   observe and neither
//! ```
//!
//! `--base` must be the checkout whose ratchet runs, because the base's tidy judges in-process.
//! `--pr-head` is the pull request's head commit that was judged: reviews count only on it,
//! and the judge gives no verdict if the pull request has moved on. `--commits` names the
//! commits whose trees are judged, for the summary; its head must be the commit that `observe`
//! recorded with `--commit`, if it did. `--review-pending` reports what only a review or an
//! approval can settle as pending, and passes ([`super::deferred`]): CI's `pull_request` runs give
//! it, and its merge groups do not. It is not `--no-review`, which reads no reviews and so, on a
//! change to the tooling, ends in no verdict. Without `--seed`, the placements are drawn from a
//! seed of the head's content, so that a re-run draws the same ones.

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
                     [--reviewer <login>] [--review-pending]) | --no-review] \
                     [--commits <base>..<head>] \
                     [--commit <sha>] [--head-xtask <file>] [--seed <number>] \
                     [--work <dir>]";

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
    /// Whether `--review-pending` is given.
    open_reviews: OpenReviews,
    /// `--commits`: the commits judged, as `<base>..<head>`, for the summary.
    commits: Option<String>,
    /// `--commit`: the commit whose tree `observe` copies.
    commit: Option<String>,
    /// `--head-xtask`: the head's xtask binary; `None` builds it from the head.
    head_xtask: Option<PathBuf>,
    /// `--seed`: the seed of the placements; `None` derives it.
    seed: Option<u64>,
    /// `--work`: the directory for scratch trees and build output.
    work: Option<PathBuf>,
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
    let (mut base, mut head, mut pull, mut reviewer, mut no_review) =
        (None, None, None, None, NoReview::Absent);
    let (mut pull_head, mut commits, mut commit) = (None, None, None);
    let (mut head_xtask, mut seed, mut work, mut file) = (None, None, None, None);
    let mut open_reviews = OpenReviews::Enforced;
    // Each pass reads an option, and its value if it takes one: at most one pass per word, which
    // a line of one-word options needs. A larger bound, or passes after the last word, which
    // read nothing, change nothing:
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "a larger bound")]
    let passes = 0..options.len();
    for _ in passes {
        let Some(option) = rest.next() else {
            // #[gamma::skip(loop.break_to_continue, reason = "the passes left read nothing")]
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
            "--review-pending" => open_reviews = OpenReviews::Pending,
            "--head-xtask" => head_xtask = Some(PathBuf::from(value()?)),
            "--seed" => seed = Some(number::<u64>("--seed", value()?)?),
            "--work" => work = Some(PathBuf::from(value()?)),
            "--out" if subcommand == "observe" => file = Some(PathBuf::from(value()?)),
            "--observations" if subcommand == "judge" => file = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown option `{other}`; {USAGE}")),
        }
    }
    let mode = mode_of(subcommand, file, pull, no_review)?;
    if open_reviews == OpenReviews::Pending && pull.is_none() {
        return Err(format!("`--review-pending` needs `--pr`, whose reviews it reads; {USAGE}"));
    }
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
        open_reviews,
        commits,
        commit,
        head_xtask,
        seed,
        work,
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

/// What becomes of what only a review or an approval can settle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenReviews {
    /// It fails, or is no verdict, as in a merge group.
    Enforced,
    /// `--review-pending`: it is a note, and the verdict passes as `review pending`.
    Pending,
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
        range.split_once("..").is_some_and(|(from, target)| is_commit(from) && is_commit(target))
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

/// Resolves a directory argument to an absolute, canonical path.
fn directory(path: &Path, what: &str) -> Result<PathBuf, String> {
    let canonical =
        fs::canonicalize(path).map_err(|error| format!("{what} `{}`: {error}", path.display()))?;
    if !canonical.is_dir() {
        return Err(format!("{what} `{}` is not a directory", path.display()));
    }
    Ok(canonical)
}

/// The exit code of `verdict`: 1 with a finding, 2 while something is not judged or unproven, and
/// otherwise 0, also while a review is pending.
fn exit_status(verdict: &Verdict) -> u8 {
    if !verdict.findings.is_empty() {
        1
    } else if verdict.unproven.is_empty() && verdict.failed.is_empty() {
        0
    } else {
        EXIT_NO_VERDICT
    }
}

/// `cargo xtask ratchet`: see the module documentation of [`super`] for the protocol.
pub fn run(options: &[&str]) -> ExitCode {
    match run_checked(options) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(verdict)) => {
            for finding in &verdict.findings {
                eprintln!("{finding}");
            }
            print!("{}", verdict.summary());
            ExitCode::from(exit_status(&verdict))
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
    let tools = Tools {
        head_xtask: arguments.head_xtask.clone(),
        cargo: OsString::from("cargo"),
        work: path::absolute(&work).map_err(|error| format!("`--work`: {error}"))?,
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
            concluded(&base, &tools, judged, arguments.open_reviews).map(Some)
        }
        Mode::Both => {
            let judged = super::check_all(&base, &head, &tools);
            concluded(&base, &tools, judged, arguments.open_reviews).map(Some)
        }
    }
}

/// `judged`, deferred if `open_reviews` says so, and then settled by a code owner if it can be.
fn concluded(
    base: &Path,
    tools: &Tools<'_>,
    judged: Verdict,
    open_reviews: OpenReviews,
) -> Result<Verdict, String> {
    assert!(judged.pending.is_empty(), "the judge itself defers nothing");
    let verdict = match open_reviews {
        OpenReviews::Enforced => judged,
        OpenReviews::Pending => super::deferred(judged),
    };
    super::settled(base, tools, verdict)
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::path::Path;

    use super::{Mode, OpenReviews, concluded, exit_status, parse};
    use crate::ratchet::{Check, Finding, Reason, Step, Verdict, plain_tools};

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
            "--seed",
            "5",
        ])
        .unwrap();
        assert_eq!(
            (both.pull, both.reviewer.as_deref(), both.seed),
            (Some(12), Some("r[bot]"), Some(5))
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

    // Goal: reviews are enforced unless `--review-pending` is given, which needs the pull request
    // whose reviews it reads: with `--no-review`, or for `observe`, it is an error.
    #[test]
    fn reviews_are_enforced_unless_pending_is_asked_for() {
        let trees = ["--base", "b", "--head", "h"];
        let pull = ["--pr", "3", "--pr-head", SHA];
        let enforced = parse(&[trees, pull].concat()).unwrap();
        assert_eq!(enforced.open_reviews, OpenReviews::Enforced);
        let pending = parse(&[&trees[..], &pull, &["--review-pending"]].concat()).unwrap();
        assert_eq!(pending.open_reviews, OpenReviews::Pending);
        let skipped = parse(&[&trees[..], &["--no-review", "--review-pending"]].concat());
        assert!(skipped.unwrap_err().starts_with("`--review-pending` needs `--pr`"));
        let observed = [&["observe"], &trees[..], &["--out", "o", "--review-pending"]].concat();
        assert!(parse(&observed).unwrap_err().starts_with("`--review-pending` needs `--pr`"));
    }

    // Goal: what only an approval can settle, here a refused form, is no verdict (exit 2) when
    // reviews are enforced, and `review pending` (exit 0) when they are pending; missing evidence
    // is no verdict in both, and a finding fails both (exit 1).
    #[test]
    fn pending_reviews_pass_and_nothing_else_does() {
        let (base, tools) = (Path::new("/b"), plain_tools());
        let exit = |verdict: &Verdict, open_reviews| {
            let ended = concluded(base, &tools, verdict.clone(), open_reviews);
            ended.map_or(super::EXIT_NO_VERDICT, |settled| exit_status(&settled))
        };
        let both = |verdict: &Verdict| {
            (exit(verdict, OpenReviews::Enforced), exit(verdict, OpenReviews::Pending))
        };
        let mut verdict = Verdict::default();
        assert_eq!(both(&verdict), (0, 0));
        verdict.fail_for(Step::Scope, Reason::Refused, "a symbolic link");
        assert_eq!(both(&verdict), (2, 0));
        let shown = concluded(base, &tools, verdict.clone(), OpenReviews::Pending).unwrap();
        assert_eq!(shown.pending, ["scope: a symbolic link"]);
        assert!(shown.line().starts_with("ratchet: review pending, 1 thing(s)"));
        assert!(shown.summary().contains("- **Review pending:** scope: a symbolic link"));
        verdict.fail(Step::LintLibrary, "the library run was killed");
        assert_eq!(both(&verdict), (2, 2), "missing evidence is never pending");
        verdict.findings.push(Finding::new("a.rs:3", Check::TidyCorpus, "what; fix".to_owned()));
        assert_eq!(both(&verdict), (1, 1), "a finding is never pending");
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

    // Goal: the work directory is never inside the head, by default or by choice.
    #[test]
    fn the_work_directory_is_outside_the_head() {
        let head = Path::new("/tmp/nami-head");
        let default = super::work_directory(None, head).unwrap();
        assert!(!default.starts_with(head));
        assert!(default.starts_with(env::temp_dir()));
        assert!(super::work_directory(Some(&head.join("target")), head).is_err());
        assert_eq!(super::work_directory(Some(Path::new("/w")), head), Ok("/w".into()));
    }

    // Goal: a missing value, an unknown option (`--no-mutants` among them), a bad number,
    // a mode without its file, neither or both of `--pr` and `--no-review` where reviews
    // are judged, `--pr` without a full `--pr-head`, and a `--commits` that is not two full
    // commits, are errors.
    #[test]
    fn bad_options_are_errors() {
        let errors = [
            vec!["--base", "b", "--head", "h"],
            vec!["--base", "b", "--head", "h", "--pr", "1", "--no-review"],
            vec!["--base", "b", "--head", "h", "--pr", "x"],
            vec!["--base", "b", "--no-review"],
            vec!["--base", "b", "--head", "h", "--no-review", "--fast"],
            vec!["--base", "b", "--head", "h", "--no-review", "--no-mutants"],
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

    // Goal: the option loop reads every word of a command line made of one-word options, which
    // takes one pass per word: a lone unknown option, or one after `--no-review`, is reported
    // as unknown, and a lone `--no-review` is read, so that what is missing is `--base` and
    // `--head`, not the choice between `--pr` and `--no-review`.
    #[test]
    fn every_one_word_option_is_read() {
        let unknown = parse(&["--fast"]).expect_err("an unknown option");
        assert!(unknown.starts_with("unknown option `--fast`"), "{unknown}");
        let last = parse(&["--no-review", "--fast"]).expect_err("an unknown option");
        assert!(last.starts_with("unknown option `--fast`"), "{last}");
        let lone = parse(&["--no-review"]).expect_err("no base and head");
        assert!(lone.starts_with("`--base` and `--head` are required"), "{lone}");
    }

    // Goal: an option that takes a value, given last without it, is an error that names it,
    // and so is a number that is none; `--pr 0` is no pull request; and `--out` outside
    // `observe`, and `--observations` outside `judge`, are unknown options.
    #[test]
    fn options_without_their_values_are_named() {
        let valued = [
            ["", "--base"],
            ["", "--head"],
            ["", "--pr"],
            ["", "--pr-head"],
            ["", "--commits"],
            ["", "--commit"],
            ["", "--reviewer"],
            ["", "--head-xtask"],
            ["", "--seed"],
            ["", "--work"],
            ["observe", "--out"],
            ["judge", "--observations"],
        ];
        for [subcommand, option] in valued {
            let words: Vec<&str> = [subcommand, "--no-review", option]
                .into_iter()
                .filter(|word| !word.is_empty())
                .collect();
            let error = parse(&words).expect_err(option);
            assert!(error.starts_with(&format!("`{option}` needs a value")), "{error}");
        }
        let pull = parse(&["--pr", "x"]).expect_err("no number");
        assert!(pull.starts_with("`--pr` takes a number, not `x`"), "{pull}");
        let seed = parse(&["--seed", "x"]).expect_err("no number");
        assert!(seed.starts_with("`--seed` takes a number, not `x`"), "{seed}");
        let zero = parse(&["--base", "b", "--head", "h", "--pr", "0", "--no-review"]);
        assert_eq!(zero.map(|arguments| arguments.pull), Ok(None), "`--pr 0` is no pull request");
        let out = parse(&["--no-review", "--out", "o"]).expect_err("`--out` is for `observe`");
        assert!(out.starts_with("unknown option `--out`"), "{out}");
        let observations = parse(&["--no-review", "--observations", "o"]).expect_err("`judge`");
        assert!(observations.starts_with("unknown option `--observations`"), "{observations}");
    }
}
