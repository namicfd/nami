//! `cargo xtask mutants`: the outcome store of the nightly mutation run
//! (ADR-20261204-1305).
//!
//! ```text
//! cargo xtask mutants plan --listing <file> --store <file> --settings <text>
//!     --night <n> --nights <n> --per-shard <n> --shards-max <n> --out <dir>
//! cargo xtask mutants record --plan <dir> --commit <sha> --night <n> --nights <n>
//!     --store <file> --summary <file> [--outcomes <file>]...
//! ```
//!
//! `plan` reads the listing that `cargo mutants --list --json` printed for the checkout around
//! the current directory, keys each mutant ([`key`]), and chooses tonight's mutants against the
//! store ([`plan`]). A missing store is an empty one, and so is one it cannot read, which the
//! summary says. In `--out` it writes `plan.tsv` (each listed mutant's key, its shard or `-`,
//! and its name), `store.tsv` (the store it planned against), `shards` (how many),
//! `shard-<k>.args` (the cargo-mutants arguments of shard `k`, from 0), `shard-<k>.count` (how
//! many mutants those arguments test, [`plan::tested`]) and `summary.md`.
//! `--settings` names what else decides an outcome: the arguments cargo-mutants runs with.
//! Its version is pinned by the setup action, one of the key's environment inputs.
//!
//! `record` reads the plan's directory and each shard's `outcomes.json`, writes the new store
//! to `--store` and the report to `--summary`, and fails if the night does not pass
//! ([`record`]). In both, `--night` is tonight, in days since 1970-01-01 UTC.
//!
//! Who may write the store, and so which outcomes count, is the workflow's part: only the
//! nightly run on `main` saves it, into `main`'s Actions cache
//! (`.github/workflows/post-merge.yml`).

pub mod key;
pub mod plan;
pub mod record;
pub mod store;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use plan::Limits;
use store::Store;

use crate::json;

/// The usage line that argument errors end with.
const USAGE: &str = "usage: cargo xtask mutants plan --listing <file> --store <file> \
                     --settings <text> --night <n> --nights <n> --per-shard <n> --shards-max <n> \
                     --out <dir> \
                     | record --plan <dir> --commit <sha> --night <n> --nights <n> --store <file> \
                     --summary <file> [--outcomes <file>]...";

/// The options `--name value` of `arguments`, by name; only `repeatable` may come twice.
fn options<'a>(
    arguments: &[&'a str],
    allowed: &[&str],
    repeatable: &str,
) -> Result<BTreeMap<&'a str, Vec<&'a str>>, String> {
    let mut found: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let (pairs, rest) = arguments.as_chunks::<2>();
    for [name, value] in pairs {
        if !allowed.contains(name) {
            return Err(format!("unknown option `{name}`"));
        }
        let values = found.entry(name).or_default();
        values.push(value);
        if values.len() > 1 && *name != repeatable {
            return Err(format!("`{name}` given twice"));
        }
    }
    if let [extra] = rest {
        return Err(format!("`{extra}` has no value"));
    }
    assert!(found.values().all(|values| !values.is_empty()), "each option has a value");
    Ok(found)
}

/// The one value of the option `name`.
fn one<'a>(found: &BTreeMap<&str, Vec<&'a str>>, name: &str) -> Result<&'a str, String> {
    match found.get(name).map(Vec::as_slice) {
        Some([value]) => Ok(value),
        _ => Err(format!("`{name}` is missing")),
    }
}

/// The value of the option `name` as a positive number.
fn positive(found: &BTreeMap<&str, Vec<&str>>, name: &str) -> Result<u32, String> {
    let text = one(found, name)?;
    match text.parse::<u32>() {
        Ok(value) if value >= 1 => Ok(value),
        _ => Err(format!("`{name}` is `{text}`, not a positive number")),
    }
}

/// The value of `--night`: tonight, in days since 1970-01-01 UTC.
fn night(found: &BTreeMap<&str, Vec<&str>>) -> Result<u32, String> {
    let digits = one(found, "--night")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("`--night` is `{digits}`, not a number of days"));
    }
    let parsed = digits.parse::<u32>().map_err(|error| format!("`--night` {digits}: {error}"))?;
    if parsed.to_string() != digits {
        return Err(format!("`--night` is `{digits}`; write it without leading zeros"));
    }
    assert!(digits.len() <= 10, "a u32 has at most ten digits");
    Ok(parsed)
}

/// Reads the file `path`.
fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// Writes `text` to the file `path`.
fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// The store at `path`, and what the summary says about it.
fn old_store(path: &Path) -> (Store, String) {
    if !path.exists() {
        return (Store::new(), "There is no store yet: every mutant is new.".to_owned());
    }
    match read(path).and_then(|text| store::parse(&text)) {
        Ok(found) => {
            let note = format!("The store holds {} outcomes.", found.len());
            (found, note)
        }
        Err(error) => {
            let note = format!("The store cannot be read, so every mutant is new: {error}.");
            (Store::new(), note)
        }
    }
}

/// `cargo xtask mutants plan`.
fn plan_command(arguments: &[&str]) -> Result<(), String> {
    let allowed = [
        "--listing",
        "--store",
        "--settings",
        "--night",
        "--nights",
        "--per-shard",
        "--shards-max",
        "--out",
    ];
    let found = options(arguments, &allowed, "")?;
    let limits = Limits {
        nights: positive(&found, "--nights")?,
        per_shard: positive(&found, "--per-shard")?,
        shards_max: positive(&found, "--shards-max")?,
        tonight: night(&found)?,
    };
    let root = crate::workspace_root();
    let listing = json::parse(&read(Path::new(one(&found, "--listing")?))?)
        .map_err(|error| format!("the listing is not JSON: {error:?}"))?;
    let environment = key::environment(&root, one(&found, "--settings")?)?;
    let mutants = key::mutants(&root, &listing, environment)?;
    let (stored, note) = old_store(Path::new(one(&found, "--store")?));
    let chosen = plan::select(&mutants, &stored, limits);
    let out = Path::new(one(&found, "--out")?);
    fs::create_dir_all(out).map_err(|error| format!("cannot create {}: {error}", out.display()))?;
    let mut shard_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (shard_index, shard) in chosen.shards.iter().enumerate() {
        let arguments_file = out.join(format!("shard-{shard_index}.args"));
        write(&arguments_file, &plan::arguments(&mutants, shard)?)?;
        let count = plan::tested(&mutants, shard);
        write(&out.join(format!("shard-{shard_index}.count")), &format!("{count}\n"))?;
        shard_of.extend(shard.iter().map(|&listing_index| (listing_index, shard_index)));
    }
    let mut lines = String::new();
    for (listing_index, mutant) in mutants.iter().enumerate() {
        let shard =
            shard_of.get(&listing_index).map_or_else(|| "-".to_owned(), ToString::to_string);
        writeln!(lines, "{}\t{shard}\t{}", mutant.key, mutant.name).expect("a String takes it");
    }
    write(&out.join("plan.tsv"), &lines)?;
    write(&out.join("store.tsv"), &store::render(&stored))?;
    write(&out.join("shards"), &format!("{}\n", chosen.shards.len()))?;
    let summary = plan_summary(&chosen, mutants.len(), &note);
    write(&out.join("summary.md"), &summary)?;
    println!("{summary}");
    assert_eq!(shard_of.len(), chosen.new_tested + chosen.revalidated, "each chosen mutant once");
    Ok(())
}

/// The plan's summary in Markdown.
fn plan_summary(chosen: &plan::Plan, listed: usize, note: &str) -> String {
    let selected = chosen.new_tested + chosen.revalidated;
    let summary = format!(
        "### mutants (full): tonight's plan\n\n{note} {listed} mutants listed, {} of them new. \
         Tonight tests {selected} in {} shard(s): {} new, and {} again, the oldest stored \
         outcomes. {} new mutants wait for a later night.\n",
        chosen.new,
        chosen.shards.len(),
        chosen.new_tested,
        chosen.revalidated,
        chosen.new - chosen.new_tested,
    );
    assert!(chosen.new_tested <= chosen.new, "no more new mutants tested than there are");
    summary
}

/// `cargo xtask mutants record`; `Ok(false)` when the night does not pass.
fn record_command(arguments: &[&str]) -> Result<bool, String> {
    let allowed =
        ["--plan", "--commit", "--night", "--nights", "--store", "--summary", "--outcomes"];
    let found = options(arguments, &allowed, "--outcomes")?;
    let directory = Path::new(one(&found, "--plan")?);
    let planned = record::parse_plan(&read(&directory.join("plan.tsv"))?)?;
    let old = store::parse(&read(&directory.join("store.tsv"))?)?;
    let mut lists = Vec::new();
    for file in found.get("--outcomes").map_or(&[][..], Vec::as_slice) {
        let path = Path::new(file);
        lists.push(store::outcomes(&read(path)?).map_err(|error| format!("{file}: {error}"))?);
    }
    let commit = one(&found, "--commit")?;
    let tonight =
        record::Tonight { commit, night: night(&found)?, nights: positive(&found, "--nights")? };
    let result = record::record(&planned, &old, &lists, tonight);
    write(Path::new(one(&found, "--store")?), &store::render(&result.store))?;
    write(Path::new(one(&found, "--summary")?), &result.report)?;
    println!("{}", result.report);
    assert!(result.report.contains(commit), "the report names the commit");
    Ok(result.passes)
}

/// Runs `cargo xtask mutants <arguments>`.
pub fn run(arguments: &[&str]) -> ExitCode {
    let result = match arguments {
        ["plan", rest @ ..] => plan_command(rest).map(|()| true),
        ["record", rest @ ..] => record_command(rest),
        _ => Err("no such command".to_owned()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("cargo xtask mutants: {error}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::ExitCode;

    use super::{night, old_store, one, options, plan_summary, positive, record_command, run};
    use crate::mutants::key::Key;
    use crate::mutants::plan::Plan;
    use crate::mutants::store::{self, HEADER};
    use crate::tidy::scratch::Scratch;

    /// A commit name.
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    // Goal: `run` plans a listing of this workspace into shard arguments, records a caught
    // outcome of it as a passing night and a missed one as a failing night, and refuses an
    // unknown command.
    #[test]
    fn run_plans_records_and_refuses_unknown_commands() {
        let scratch = Scratch::new("mutants-run");
        let name = "xtask/src/lib.rs:1:1: replace x with y";
        let point = r#"{"line": 1, "column": 1}"#;
        let span = format!(r#"{{"start": {point}, "end": {point}}}"#);
        scratch.write(
            "listing.json",
            &format!(
                r#"[{{"name": "{name}", "package": "xtask", "file": "xtask/src/lib.rs",
                "genre": "FnValue", "replacement": "y", "span": {span},
                "function": {{"function_name": "f", "return_type": "", "span": {span}}}}}]"#
            ),
        );
        let path = |file: &str| scratch.root().join(file).display().to_string();
        let (listing, none, out) = (path("listing.json"), path("none.tsv"), path("plan"));
        let common = ["--night", "10", "--nights", "7"];
        let sizes = ["--settings", "s", "--per-shard", "5", "--shards-max", "1"];
        let places = ["--listing", &listing, "--store", &none, "--out", &out];
        let plan: Vec<&str> = [&["plan"][..], &common, &sizes, &places].concat();
        assert_eq!(run(&plan), ExitCode::SUCCESS, "the plan is written");
        let arguments = fs::read_to_string(scratch.root().join("plan/shard-0.args"));
        assert!(arguments.expect("shard 0").contains("--re=^xtask/src/lib"), "one shard");
        let count = fs::read_to_string(scratch.root().join("plan/shard-0.count"));
        assert_eq!(count.expect("shard 0's count"), "1\n", "it tests its one mutant");
        for (summary, expected) in
            [("CaughtMutant", ExitCode::SUCCESS), ("MissedMutant", ExitCode::FAILURE)]
        {
            let outcome = format!(
                r#"{{"scenario": {{"Mutant": {{"name": "{name}"}}}}, "summary": "{summary}"}}"#
            );
            scratch.write("outcomes.json", &format!(r#"{{"outcomes": [{outcome}]}}"#));
            let (stored, report, outcomes) =
                (path("store.tsv"), path("record.md"), path("outcomes.json"));
            let files =
                ["--plan", &out, "--store", &stored, "--summary", &report, "--outcomes", &outcomes];
            let record: Vec<&str> = [&["record", "--commit", COMMIT][..], &common, &files].concat();
            assert_eq!(run(&record), expected, "a {summary} night");
        }
        assert_eq!(run(&["bogus"]), ExitCode::FAILURE, "an unknown command");
    }

    // Goal: a missing or unreadable store is empty and the note says which; a valid one is read.
    #[test]
    fn the_old_store_is_read_or_started_afresh() {
        let scratch = Scratch::new("mutants-old-store");
        let (missing, note) = old_store(&scratch.root().join("none.tsv"));
        assert!(missing.is_empty() && note.contains("no store yet"), "{note}");
        scratch.write("bad.tsv", "not a store\n");
        let (bad, bad_note) = old_store(&scratch.root().join("bad.tsv"));
        assert!(bad.is_empty() && bad_note.contains("cannot be read"), "{bad_note}");
        let one = Key::numbered(1);
        scratch.write("good.tsv", &format!("{HEADER}\n{one}\tcaught\t3\t{COMMIT}\tm\n"));
        let (good, good_note) = old_store(&scratch.root().join("good.tsv"));
        assert_eq!((good.len(), good_note.as_str()), (1, "The store holds 1 outcomes."));
    }

    // Goal: the plan's summary states its counts, the waiting new mutants among them.
    #[test]
    fn the_plan_summary_counts_what_waits() {
        let chosen =
            Plan { shards: vec![vec![0, 1], vec![2]], new: 5, new_tested: 2, revalidated: 1 };
        let summary = plan_summary(&chosen, 9, "Note.");
        let expected = "Note. 9 mutants listed, 5 of them new. Tonight tests 3 in 2 shard(s): 2 \
                        new, and 1 again, the oldest stored outcomes. 3 new mutants wait for a \
                        later night.\n";
        assert!(summary.ends_with(expected), "{summary}");
    }

    // Goal: `record` reads the plan's directory and the outcomes, writes the store and the
    // report, and says whether the night passes.
    #[test]
    fn record_writes_the_store_and_the_report() {
        let scratch = Scratch::new("mutants-record");
        let (one, two) = (Key::numbered(1), Key::numbered(2));
        scratch.write("plan/plan.tsv", &format!("{one}\t0\tm1\n{two}\t-\tm2\n"));
        scratch.write("plan/store.tsv", &format!("{HEADER}\n{two}\tcaught\t9\t{COMMIT}\tm2\n"));
        let outcome = r#"{"scenario": {"Mutant": {"name": "m1"}}, "summary": "CaughtMutant"}"#;
        scratch.write("outcomes.json", &format!(r#"{{"outcomes": [{outcome}]}}"#));
        let root = scratch.root().display().to_string();
        let (plan, outcomes) = (format!("{root}/plan"), format!("{root}/outcomes.json"));
        let (stored, summary) = (format!("{root}/store.tsv"), format!("{root}/record.md"));
        let arguments = [
            "--plan",
            &plan,
            "--commit",
            COMMIT,
            "--night",
            "10",
            "--nights",
            "7",
            "--store",
            &stored,
            "--summary",
            &summary,
            "--outcomes",
            &outcomes,
        ];
        assert_eq!(record_command(&arguments), Ok(true));
        let written = store::parse(&fs::read_to_string(&stored).expect("written"));
        assert_eq!(written.map(|found| found.len()), Ok(2), "both mutants are stored");
        let report = fs::read_to_string(&summary).expect("written");
        assert!(report.contains("Result: every mutant is caught or unviable."), "{report}");
        let late = arguments.map(|argument| if argument == "10" { "17" } else { argument });
        assert_eq!(record_command(&late), Ok(false), "m2 from night 9 is stale on night 17");
    }

    // Goal: `--night` takes plain digits only, without leading zeros, within a u32.
    #[test]
    fn a_night_is_plain_digits() {
        let cases = [
            ("0", Some(0)),
            ("20791", Some(20_791)),
            ("+5", None),
            ("", None),
            ("00000000001", None),
            ("4294967296", None),
        ];
        for (text, expected) in cases {
            let found = options(&["--night", text], &["--night"], "").expect("valid options");
            assert_eq!(night(&found).ok(), expected, "`{text}`");
        }
    }

    // Goal: options pair up, only the repeatable one comes twice, and values are checked.
    #[test]
    fn options_are_read_in_pairs() {
        let found = options(&["--a", "1", "--b", "x", "--b", "y"], &["--a", "--b"], "--b")
            .expect("valid options");
        assert_eq!(one(&found, "--a"), Ok("1"));
        assert_eq!(positive(&found, "--a"), Ok(1));
        assert_eq!(found.get("--b").map(Vec::len), Some(2));
        assert!(one(&found, "--b").is_err(), "a repeated option has no one value");
        assert!(one(&found, "--c").is_err(), "a missing option");
        for wrong in [&["--a"][..], &["--c", "1"], &["--a", "1", "--a", "2"]] {
            assert!(options(wrong, &["--a"], "--b").is_err(), "refused: {wrong:?}");
        }
        let zero = options(&["--a", "0"], &["--a"], "").expect("valid options");
        assert!(positive(&zero, "--a").is_err(), "zero is not positive");
    }
}
