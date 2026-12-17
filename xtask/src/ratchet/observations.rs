//! What the head's tools printed on the base's cases: plain data, written by the job that runs
//! the head's code and judged by a job that runs none (ADR-0022, §4).
//!
//! Every run keeps the program's exit code and its whole output, and the judge parses them with
//! the base's code. The head's code can lie in what it prints; the threat model covers that.
//! What the judge cannot read is no verdict, never a pass.

use std::collections::BTreeSet;
use std::path::Path;
use std::{fmt, fs};

use super::Step;
use crate::dylint;
use crate::dylint::FNV_OFFSET;
use crate::json::{self, Value};

/// The version of this format. A judge refuses any other.
const FORMAT: &str = "6";

/// One planting that a run's tree held: of the tidy corpus, or of the lint cases' end-to-end
/// check.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Covered {
    /// The base fixture or UI case planted, or the lint probe's subject.
    pub subject: String,
    /// Where it was planted, relative to the tree.
    pub placement: String,
}

/// One run of a head tool on one base case, or on a copy of the head tree that holds several.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The base case: a fixture path, or `lints/ui`; for the tidy corpus's run on a whole copy,
    /// `xtask/fixtures/tidy`.
    pub subject: String,
    /// Where the case was planted in the head tree, if it was; empty for a run on a whole copy.
    pub placement: String,
    /// For a run of the tidy corpus, every planting of the copy of the head tree that it ran in
    /// (ADR-20261204-1253, point 5), and for a `dylint` run, every UI case and probe planted for
    /// it (ADR-20261216-0922), in the order they were planted; empty for other runs.
    pub covers: Vec<Covered>,
    /// What ran: `file`, `tree`, `library` or `dylint`.
    pub mode: String,
    /// The exit code, or `None` if the program was killed by a signal.
    pub exit: Option<i32>,
    /// What it printed on stdout, or why a tidy run could not start.
    pub stdout: String,
    /// What it printed on stderr, plus stdout's non-JSON lines for the lint library's run.
    pub stderr: String,
}

/// Everything one observation of the head recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observations {
    /// True if the observer found no change to the tooling and ran nothing.
    pub skipped: bool,
    /// The seed the placements were drawn from, which the judge draws them again from.
    pub seed: u64,
    /// The fingerprint of the base corpus the observer planted.
    pub corpus: String,
    /// The fingerprint of the head tree the observer copied ([`super::tree::fingerprint`]).
    pub head: String,
    /// The commit whose tree was observed, such as GitHub's test merge; empty if not given.
    pub commit: String,
    /// The pull request's head commit; empty if not given.
    pub pr_head: String,
    /// Every run, in the order they ran.
    pub runs: Vec<Run>,
    /// Every phase of `observe` that failed, as the judge's step that reads it, with why. The
    /// runs gathered before and after it are kept.
    pub failures: Vec<(Step, String)>,
}

impl Observations {
    /// Records that the phase of `observe` for `step` failed, for `reason`.
    pub fn fail<Message: fmt::Display>(&mut self, step: Step, reason: Message) {
        let text = reason.to_string();
        assert!(!text.is_empty(), "a failure says why");
        self.failures.push((step, text));
    }

    /// Why the phase of `observe` for `step` failed, each time it did.
    pub fn failures_of(&self, step: Step) -> impl Iterator<Item = &str> {
        self.failures
            .iter()
            .filter(move |(failed_step, _)| *failed_step == step)
            .map(|(_, why)| why.as_str())
    }

    /// The runs in mode `mode` on the case `subject`, in the order they ran.
    pub fn runs_of<'a>(&'a self, subject: &'a str, mode: &'a str) -> impl Iterator<Item = &'a Run> {
        self.runs.iter().filter(move |run| run.subject == subject && run.mode == mode)
    }

    /// The observations as JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let runs: Vec<String> = self.runs.iter().map(run_json).collect();
        let failures: Vec<String> = self
            .failures
            .iter()
            .map(|(step, why)| {
                format!("{{\"step\":{},\"reason\":{}}}", json::quote(step.name()), json::quote(why))
            })
            .collect();
        format!(
            "{{\"format\":{},\"skipped\":{},\"seed\":{},\"corpus\":{},\"head\":{},\
             \"commit\":{},\"pr_head\":{},\"failures\":[{}],\"runs\":[\n{}\n]}}\n",
            json::quote(FORMAT),
            self.skipped,
            json::quote(&self.seed.to_string()),
            json::quote(&self.corpus),
            json::quote(&self.head),
            json::quote(&self.commit),
            json::quote(&self.pr_head),
            failures.join(","),
            runs.join(",\n")
        )
    }

    /// Reads observations written by [`Observations::to_json`].
    ///
    /// # Errors
    ///
    /// Returns what is wrong: any missing field or field of the wrong type.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = json::parse(text).map_err(|error| {
            format!("the observations are not JSON: line {}: {}", error.line, error.message)
        })?;
        if text_of(&value, "format")? != FORMAT {
            return Err(format!("the observations are not in format {FORMAT}"));
        }
        let skipped = value
            .get("skipped")
            .and_then(Value::as_bool)
            .ok_or("the observations have no `skipped`")?;
        let seed = text_of(&value, "seed")?
            .parse::<u64>()
            .map_err(|_| "the observations' seed is not a number")?;
        let members =
            value.get("runs").and_then(Value::as_array).ok_or("the observations have no `runs`")?;
        let runs = members.iter().map(run_from).collect::<Result<Vec<_>, _>>()?;
        let (corpus, head) = (text_of(&value, "corpus")?, text_of(&value, "head")?);
        let (commit, pr_head) = (text_of(&value, "commit")?, text_of(&value, "pr_head")?);
        let failures = value
            .get("failures")
            .and_then(Value::as_array)
            .ok_or("the observations have no `failures`")?
            .iter()
            .map(failure_from)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { skipped, seed, corpus, head, commit, pr_head, runs, failures })
    }

    /// Reads observations from a file.
    ///
    /// # Errors
    ///
    /// Returns what is wrong if the file is missing or unreadable.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read the observations {}: {error}", path.display()))?;
        Self::from_json(&text)
    }
}

/// One recorded run as a JSON object, the form [`run_from`] reads back.
fn run_json(run: &Run) -> String {
    let exit = run.exit.map_or_else(|| "null".to_owned(), |code| code.to_string());
    let covers: Vec<String> = run
        .covers
        .iter()
        .map(|covered| {
            format!(
                "{{\"subject\":{},\"placement\":{}}}",
                json::quote(&covered.subject),
                json::quote(&covered.placement)
            )
        })
        .collect();
    format!(
        "{{\"subject\":{},\"placement\":{},\"covers\":[{}],\"mode\":{},\"exit\":{exit},\
         \"stdout\":{},\"stderr\":{}}}",
        json::quote(&run.subject),
        json::quote(&run.placement),
        covers.join(","),
        json::quote(&run.mode),
        json::quote(&run.stdout),
        json::quote(&run.stderr)
    )
}

/// Reads one recorded failure of a phase: the step that reads it, and why.
fn failure_from(value: &Value) -> Result<(Step, String), String> {
    let name = text_of(value, "step")?;
    let step = Step::from_name(&name).ok_or_else(|| format!("no step is named `{name}`"))?;
    let reason = text_of(value, "reason")?;
    if reason.is_empty() {
        return Err(format!("the failure of `{name}` says no reason"));
    }
    Ok((step, reason))
}

/// The string member `key` of an observation's object.
fn text_of(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("an observation has no text `{key}`"))
}

/// Reads one recorded run back from its JSON object. Members it does not read, such as `files`,
/// are ignored (ADR-20261205-1116).
fn run_from(value: &Value) -> Result<Run, String> {
    let exit = match value.get("exit") {
        Some(Value::Null) => None,
        Some(Value::Number(digits)) => {
            Some(digits.parse::<i32>().map_err(|_| "an exit code is not a number")?)
        }
        _ => return Err("a run has no `exit`".to_owned()),
    };
    let covers = value
        .get("covers")
        .and_then(Value::as_array)
        .ok_or("a run has no `covers`")?
        .iter()
        .map(|covered| {
            let (subject, placement) =
                (text_of(covered, "subject")?, text_of(covered, "placement")?);
            Ok(Covered { subject, placement })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Run {
        subject: text_of(value, "subject")?,
        placement: text_of(value, "placement")?,
        covers,
        mode: text_of(value, "mode")?,
        exit,
        stdout: text_of(value, "stdout")?,
        stderr: text_of(value, "stderr")?,
    })
}

/// A fingerprint of the base corpus: the path and content of every tidy fixture, lint UI file
/// and workspace case of the base, in order. The judge compares it with the one the observer
/// planted.
///
/// # Errors
///
/// Returns what failed if the corpus cannot be read.
pub fn corpus_fingerprint(base: &Path) -> Result<(String, u32), String> {
    let mut corpus: Vec<(String, Vec<u8>)> = Vec::new();
    for directory in [super::corpus::FIXTURE_DIRECTORY, super::lint::UI_DIRECTORY] {
        let mut names: Vec<String> = Vec::new();
        for listed in fs::read_dir(base.join(directory))
            .map_err(|error| format!("cannot read the base's {directory}: {error}"))?
        {
            // An entry fails only after the directory opened, which no test can arrange; a
            // failed open is the `?` above, which a missing directory reaches:
            // #[gamma::skip(try.propagate_to_unwrap, reason = "no test can fail an entry")]
            let entry =
                listed.map_err(|error| format!("cannot read the base's {directory}: {error}"))?;
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        for name in names {
            let relative = format!("{directory}/{name}");
            let bytes = fs::read(base.join(&relative))
                .map_err(|error| format!("cannot read {relative}: {error}"))?;
            corpus.push((relative, bytes));
        }
    }
    let cases = super::workspace_cases::files(base);
    corpus.extend(cases.map_err(|reason| format!("the base's {reason}"))?);
    let mut hash = FNV_OFFSET;
    for (relative, bytes) in &corpus {
        hash = dylint::fnv1a(hash, relative.as_bytes());
        hash = dylint::fnv1a(hash, &[0]);
        hash = dylint::fnv1a(hash, bytes);
    }
    // The conversion fails only with at least 2^32 files in the corpus, which no test can
    // write; its message exists only on that path:
    // #[gamma::skip(try, literal, reason = "only 2^32 files fail it")]
    let files = u32::try_from(corpus.len()).map_err(|_| "the corpus has too many files")?;
    let paths: BTreeSet<&str> = corpus.iter().map(|(relative, _)| relative.as_str()).collect();
    assert_eq!(paths.len(), corpus.len(), "each file of the corpus is hashed once");
    Ok((format!("{hash:016x}"), files))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Covered, Observations, Run, Step, corpus_fingerprint};
    use crate::dylint::{self, FNV_OFFSET};
    use crate::tidy::scratch::Scratch;

    fn run(exit: Option<i32>) -> Run {
        Run {
            subject: "xtask/fixtures/tidy/a.fires.fixture".to_owned(),
            placement: "crates/a/src/r1.rs".to_owned(),
            covers: vec![Covered {
                subject: "xtask/fixtures/tidy/a.fires.fixture".to_owned(),
                placement: "crates/a/src/r1.rs".to_owned(),
            }],
            mode: "file".to_owned(),
            exit,
            stdout: "line \"one\"\n".to_owned(),
            stderr: "a.rs:1: error[a]: b\n".to_owned(),
        }
    }

    // Goal: observations survive the trip through JSON exactly, and anything missing or of the
    // wrong type is an error.
    #[test]
    fn observations_round_trip() {
        let observations = Observations {
            skipped: false,
            seed: u64::MAX,
            corpus: "ab".to_owned(),
            head: "cd".to_owned(),
            commit: "ef".to_owned(),
            pr_head: String::new(),
            runs: vec![run(Some(2)), run(None)],
            failures: vec![(Step::LintLibrary, "lints: \"quoted\"".to_owned())],
        };
        assert_eq!(Observations::from_json(&observations.to_json()), Ok(observations.clone()));
        assert_eq!(observations.runs_of("xtask/fixtures/tidy/a.fires.fixture", "file").count(), 2);
        assert_eq!(
            observations.failures_of(Step::LintLibrary).collect::<Vec<_>>(),
            ["lints: \"quoted\""]
        );
        assert_eq!(
            observations.failures_of(Step::LintCases).count(),
            0,
            "only the step's failures"
        );
        assert!(Observations::from_json("{}").is_err());
        assert!(
            Observations::from_json(
                &observations.to_json().replace("\"format\":\"6\"", "\"format\":\"5\"")
            )
            .is_err()
        );
        let uncovered = observations.to_json().replace("\"covers\":[", "\"cover\":[");
        assert!(Observations::from_json(&uncovered).unwrap_err().contains("covers"));
        let broken = observations.to_json().replace("\"exit\":2", "\"exit\":\"2\"");
        assert!(Observations::from_json(&broken).unwrap_err().contains("exit"));
        let unknown = observations.to_json().replace("\"lint library\"", "\"nothing\"");
        assert!(Observations::from_json(&unknown).unwrap_err().contains("no step is named"));
        let silent = observations.to_json().replace("\"lints: \\\"quoted\\\"\"", "\"\"");
        assert!(Observations::from_json(&silent).unwrap_err().contains("says no reason"));
        assert!(Observations::read(Path::new("/no/such/file")).is_err());
    }

    // Goal: the fingerprint changes when any corpus file changes, and counts the files.
    #[test]
    fn the_corpus_has_a_fingerprint() {
        let scratch = Scratch::new("ratchet-fingerprint");
        scratch.write("xtask/fixtures/tidy/a.fires.fixture", "a");
        scratch.write("lints/ui/main.rs", "fn main() {}");
        let (first, count) = corpus_fingerprint(scratch.root()).unwrap();
        assert_eq!(count, 2);
        scratch.write("lints/ui/main.rs", "fn main() { }");
        assert_ne!(corpus_fingerprint(scratch.root()).unwrap().0, first);
        let empty = Scratch::new("ratchet-fingerprint-none");
        assert!(corpus_fingerprint(empty.root()).is_err());
    }

    /// The corpus fingerprint of a fresh base that holds one lint UI file and the tidy fixtures
    /// `fixtures`, each a name with its text, written in that order.
    fn fingerprint_of(fixtures: &[(&str, &str)]) -> String {
        let scratch = Scratch::new("ratchet-fingerprint-of");
        scratch.write("lints/ui/main.rs", "fn main() {}");
        for (name, text) in fixtures {
            scratch.write(&format!("xtask/fixtures/tidy/{name}"), text);
        }
        let (fingerprint, files) = corpus_fingerprint(scratch.root()).unwrap();
        assert_eq!(files, u32::try_from(fixtures.len()).unwrap() + 1, "every file counts");
        fingerprint
    }

    // Goal: corpora that differ have different fingerprints, even where their names and bytes,
    // run together, read the same: a file's name counts as well as its text, a separator ends
    // each name, and the workspace cases count. A corpus file that cannot be read is an error,
    // and so is a file where the case directory belongs.
    #[test]
    fn the_corpus_fingerprint_tells_corpora_apart() {
        use std::fs::{self, Permissions};
        use std::os::unix::fs::PermissionsExt;
        let named = fingerprint_of(&[("a.fires.fixture", "x")]);
        assert_ne!(named, fingerprint_of(&[("b.fires.fixture", "x")]), "the name counts");
        let joined = fingerprint_of(&[("a", "bc")]);
        assert_ne!(joined, fingerprint_of(&[("ab", "c")]), "a separator ends each name");
        let base = Scratch::new("ratchet-fingerprint-cases");
        base.write("lints/ui/main.rs", "fn main() {}");
        base.write("xtask/fixtures/tidy/a", "x");
        let (without, files) = corpus_fingerprint(base.root()).unwrap();
        base.write("xtask/fixtures/workspace/rules-doc/a.fires.fixture", "==> x <==\n");
        let (with, more) = corpus_fingerprint(base.root()).unwrap();
        assert_ne!(with, without, "the workspace cases count");
        assert_eq!(more, files + 1, "a case is a file of the corpus");
        let sealed = base.root().join("xtask/fixtures/tidy/a");
        fs::set_permissions(&sealed, Permissions::from_mode(0o000)).unwrap();
        let read = corpus_fingerprint(base.root());
        fs::set_permissions(&sealed, Permissions::from_mode(0o644)).unwrap();
        let error = read.expect_err("an unreadable fixture is an error");
        assert!(error.starts_with("cannot read xtask/fixtures/tidy/a: "), "{error}");
        fs::remove_dir_all(base.root().join("xtask/fixtures/workspace")).unwrap();
        base.write("xtask/fixtures/workspace", "a file where the directory belongs\n");
        let cases = corpus_fingerprint(base.root()).expect_err("the cases cannot be listed");
        assert_eq!(cases, "the base's xtask/fixtures/workspace is not a directory");
    }

    // Goal: the corpus fingerprint hashes the tidy fixtures, then the lint UI files, each
    // directory's files sorted by name, whatever order the directory lists them in. Twelve
    // fixtures are written in a scrambled order, so that the listing is unsorted where it
    // follows the order of creation, newest first (tmpfs) or oldest first, and, but for a 1 in
    // 12! chance, where it follows a seeded hash of the name (ext4). Method: compute the
    // expected fingerprint from the sorted files.
    #[test]
    fn the_corpus_fingerprint_hashes_the_files_in_sorted_order() {
        let scratch = Scratch::new("ratchet-fingerprint-sorted");
        let fixture = |index: u32| format!("xtask/fixtures/tidy/f{index:02}.fires.fixture");
        for index in [7, 2, 11, 0, 9, 4, 1, 10, 5, 8, 3, 6] {
            scratch.write(&fixture(index), &format!("text {index}"));
        }
        scratch.write("lints/ui/main.rs", "fn main() {}");
        let mut sorted: Vec<(String, String)> =
            (0..12).map(|index| (fixture(index), format!("text {index}"))).collect();
        sorted.push(("lints/ui/main.rs".to_owned(), "fn main() {}".to_owned()));
        let mut hash = FNV_OFFSET;
        for (relative, text) in &sorted {
            hash = dylint::fnv1a(hash, relative.as_bytes());
            hash = dylint::fnv1a(hash, &[0]);
            hash = dylint::fnv1a(hash, text.as_bytes());
        }
        let (fingerprint, files) = corpus_fingerprint(scratch.root()).unwrap();
        assert_eq!(files, 13, "every file counts");
        assert_eq!(fingerprint, format!("{hash:016x}"), "sorted, the fixtures first");
    }
}
