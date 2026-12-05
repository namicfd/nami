//! Outcomes of mutation testing reused by a later observation with the same inputs
//! (ADR-20261204-1241, amending ADR-0022): the outcome key.
//!
//! A pull request is observed again on every push, as GitHub's test merge with `main`. Without
//! `--prior`, an observation runs every mutant of its rule-path diff, about ten minutes for a tidy
//! change, even when nothing that those runs depend on changed in the test merge, such as a fix
//! to the ADR of a lint change while `main` did not move in the lints' inputs. So the observer
//! may be
//! given the pull request's previous observation (`--prior`). A workspace whose [`Key`] equals
//! the key that the previous mutation run recorded takes that run and its null-mutant run as
//! they are, marked [`REUSED`], and cargo-mutants does not run for it ([`reusable`]). Every
//! fresh run whose key can be read records it ([`KEY`]), so that the next observation can reuse
//! it.
//!
//! **The key** of a workspace is what decides what its two runs report:
//! - the files in the observed head, the test merge on a pull request, that its build and tests
//!   read, and the ratchet's code that drives its runs ([`inputs_of`]). For `xtask` that is the
//!   whole tree: its tests read the workflows, the ADRs, the lint library's cases and toolchain,
//!   the hooks' settings and CODEOWNERS, and tidy's own test checks every file. The lint library's
//!   tests read only `lints/`; its key adds cargo's configuration in `.cargo/`, the CI setup that
//!   pins the tools, and the ratchet's code that writes the diff, sets cargo-mutants' flags and
//!   stops a null-mutant run that overruns. In CI the base's ratchet observes, and the test merge
//!   holds `main`'s side of that code, so a change to it on `main` changes the key; a pull
//!   request's own change to it changes the key too, though the base's code runs;
//! - the diff that cargo-mutants is given, as the path and the base text of each mutated file:
//!   their head text is among the inputs.
//!
//! A change to any of them changes the key, and the mutants run again. Both parts are SHA-256
//! digests ([`super::digest`]), so that no key can be matched on purpose with other inputs. Only
//! a run that reached an outcome is reused: a mutation run that caught or missed (exit 0 or 2),
//! with a null-mutant run that passed where there are mutants, and no failure recorded for the
//! workspace. A timeout, which can come from a slow runner, runs again.
//!
//! **The judge** computes the key of the trees that the evidence observed and compares it with
//! the one that a reused run records ([`check`]). Another key, or none, is no verdict: the
//! outcomes were tested on other inputs. A run that records no [`REUSED`] is judged as it is,
//! so observations without keys are read too.
//!
//! **What the key leaves out:** what is not in the tree: the runner, and with it the number of
//! mutants cargo-mutants tests at once (`--jobs`, from the runner's threads), and the versions
//! of tools that the CI setup does not pin. For `lints`, also the files outside its inputs: the
//! rest of `xtask/` and the workflows. A change there that altered a lint run would not run its
//! mutants again.
//!
//! **Extending the key:** a key per mutant, rather than per workspace, would add the mutated
//! function's text and the mutation to [`Key`], and keep [`Key::text`] as the one form that is
//! recorded and compared, under a new [`VERSION`].

use std::path::Path;
use std::{fs, io};

use super::digest::sha256_hex;
use super::mutants::LISTED;
use super::observations::{Observations, Run};
use super::source::read_optional;
use super::{Step, tree};

/// The name under which a run records the key of the inputs it was tested on.
pub(crate) const KEY: &str = "key";

/// The name under which a reused run records the observation its outcomes come from: the
/// commit it observed and the pull request head, separated by a space.
pub(crate) const REUSED: &str = "reused";

/// The form of [`Key::text`]; a key of another form never equals one of this form.
const VERSION: &str = "outcome-key-1";

/// The mode of a mutation run, as `mutants::observe` records it.
const MUTANTS: &str = "mutants";

/// The mode of a null-mutant run, as `mutants::observe` records it.
const NULL: &str = "null";

/// The inputs of each workspace whose rule paths are mutated: paths relative to the root, a
/// directory ending in `/`, and `/` for the whole tree. Besides what the workspace's build and
/// tests read, they hold the ratchet's code that writes the diff, gives cargo-mutants its flags
/// ([`super::mutants`]) and stops a null-mutant run that overruns ([`crate::hook`]).
const INPUTS: [(&str, &[&str]); 2] = [
    ("xtask", &["/"]),
    (
        "lints",
        &[
            ".cargo/",
            ".github/actions/setup/",
            "lints/",
            "xtask/src/hook.rs",
            "xtask/src/ratchet.rs",
            "xtask/src/ratchet/",
        ],
    ),
];

/// The build and test inputs of `workspace`, as [`INPUTS`] lists them.
#[must_use]
pub(crate) fn inputs_of(workspace: &str) -> &'static [&'static str] {
    let found = INPUTS.iter().find(|(name, _)| *name == workspace);
    let (_, inputs) = found.unwrap_or_else(|| panic!("no inputs are listed for `{workspace}`"));
    assert!(!inputs.is_empty(), "a workspace has inputs");
    inputs
}

/// What decides the outcomes of one workspace's mutation and null-mutant runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    /// The workspace, by name.
    workspace: String,
    /// The SHA-256 digest of the workspace's inputs in the head ([`inputs_of`]).
    inputs: String,
    /// The SHA-256 digest of the diff's base side: each mutated file's path and base text.
    diff: String,
}

impl Key {
    /// The key of `workspace` for the trees `base` and `head`, whose `mutated` files, relative
    /// to the root, cargo-mutants is given the diff of.
    ///
    /// # Errors
    ///
    /// An input or a mutated file that cannot be read.
    pub(crate) fn for_workspace(
        base: &Path,
        head: &Path,
        workspace: &str,
        mutated: &[&String],
    ) -> Result<Self, String> {
        assert!(base.is_absolute(), "the trees have absolute paths");
        assert!(head.is_absolute(), "the trees have absolute paths");
        assert!(mutated.is_sorted(), "the mutated files are in order, so the key is one");
        let mut inputs = Vec::new();
        for input in inputs_of(workspace) {
            field(&mut inputs, input.as_bytes());
            field(&mut inputs, input_fingerprint(head, input)?.as_bytes());
        }
        let mut diff = Vec::new();
        for path in mutated {
            field(&mut diff, path.as_bytes());
            match read_optional(base, path)? {
                Some(text) => {
                    diff.push(0);
                    field(&mut diff, text.as_bytes());
                }
                None => diff.push(1),
            }
        }
        Ok(Self {
            workspace: workspace.to_owned(),
            inputs: sha256_hex(&inputs),
            diff: sha256_hex(&diff),
        })
    }

    /// The key as one line, the form that runs record and that is compared.
    #[must_use]
    pub(crate) fn text(&self) -> String {
        let text =
            format!("{VERSION} {} inputs {} diff {}", self.workspace, self.inputs, self.diff);
        assert!(!text.contains('\n'), "a key is one line");
        text
    }
}

/// Appends `bytes` to `message` after their length, so that no two lists of fields encode to
/// the same message.
fn field(message: &mut Vec<u8>, bytes: &[u8]) {
    let length = u64::try_from(bytes.len()).expect("a field shorter than 2^64 bytes");
    let before = message.len();
    message.extend_from_slice(&length.to_be_bytes());
    message.extend_from_slice(bytes);
    assert_eq!(message.len(), before + 8 + bytes.len(), "the length and the bytes");
}

/// The SHA-256 digest of every entry of the tree below `root` ([`tree::entries`]), in order:
/// each one's path, a kind byte (0 for a file, 1 for a link, 2 for a refused entry) and what it
/// stands for (the content, the link's target, or the reason and the content), each field after
/// its length.
fn tree_digest(root: &Path) -> io::Result<String> {
    assert!(root.is_dir(), "a tree is a directory: {}", root.display());
    let mut message = Vec::new();
    for (path, entry) in tree::entries(root)? {
        field(&mut message, path.as_bytes());
        match entry {
            tree::Entry::File(bytes) => {
                message.push(0);
                field(&mut message, &bytes);
            }
            tree::Entry::Link(target) => {
                message.push(1);
                field(&mut message, target.as_os_str().as_encoded_bytes());
            }
            tree::Entry::Refused { why, content } => {
                message.push(2);
                field(&mut message, why.as_bytes());
                field(&mut message, &content);
            }
        }
    }
    Ok(sha256_hex(&message))
}

/// The digest of one input below `head`: a directory's tree ([`tree_digest`]), a file's bytes,
/// or a marker for an input that is not there. The input `/` is the whole tree.
///
/// # Errors
///
/// An input that cannot be read.
pub(crate) fn input_fingerprint(head: &Path, input: &str) -> Result<String, String> {
    assert!(!input.is_empty(), "an input names a path, or `/` for the whole tree");
    let path = head.join(input.trim_end_matches('/'));
    let unreadable = |error: io::Error| format!("cannot read the input {input}: {error}");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok("absent".to_owned());
        }
        Err(error) => return Err(unreadable(error)),
    };
    if input.ends_with('/') && metadata.is_dir() {
        return tree_digest(&path).map_err(unreadable);
    }
    if !input.ends_with('/') && metadata.is_file() {
        let bytes = fs::read(&path).map_err(unreadable)?;
        return Ok(sha256_hex(&bytes));
    }
    Err(format!(
        "the input {input} is not a regular {}",
        if input.ends_with('/') { "directory" } else { "file" }
    ))
}

/// The runs of `workspace` in `prior` that an observation whose key is `key` takes as they are:
/// the mutation run and, where it has mutants, the null-mutant run, each marked [`REUSED`] with
/// the observation they come from, unless they already name an earlier one. `None` if `prior`
/// holds no such pair that reached an outcome under this key.
#[must_use]
pub(crate) fn reusable(prior: &Observations, workspace: &str, key: &Key) -> Option<Vec<Run>> {
    let text = key.text();
    let keyed = |run: &&Run| run.files.get(KEY).cloned().flatten().as_deref() == Some(&text);
    let prefix = format!("{workspace}: ");
    let failed = [Step::Mutants, Step::NullRun]
        .iter()
        .any(|step| prior.failures_of(*step).any(|reason| reason.starts_with(&prefix)));
    if prior.skipped || failed {
        return None;
    }
    let mutation = prior.runs_of(workspace, MUTANTS).find(keyed)?;
    let listed = mutation.files.get(LISTED).cloned().flatten()?;
    let null = prior.runs_of(workspace, NULL).find(keyed);
    let reached = matches!(mutation.exit, Some(0 | 2))
        && match null {
            Some(run) => run.exit == Some(0),
            None => listed.trim() == "0",
        };
    if !reached {
        return None;
    }
    let origin = format!("{} {}", prior.commit, prior.pr_head);
    let runs: Vec<Run> = [Some(mutation), null]
        .into_iter()
        .flatten()
        .map(|run| {
            let mut reused = run.clone();
            let _kept = reused.files.entry(REUSED.to_owned()).or_insert(Some(origin.clone()));
            reused
        })
        .collect();
    assert!(runs.iter().all(|run| run.subject == workspace), "the runs are the workspace's");
    Some(runs)
}

/// Checks `run` against `key`, the key of the trees that its evidence observed, which is
/// computed only for a run that records [`REUSED`]: such a run must record that key. Returns
/// the summary's note for a reused run, and `None` for a fresh one, which is judged as it is.
///
/// # Errors
///
/// No verdict: the run was reused from outcomes tested on other inputs, or the key of the
/// trees cannot be read.
pub(crate) fn check<Keyed>(run: &Run, key: Keyed) -> Result<Option<String>, String>
where
    Keyed: FnOnce() -> Result<Key, String>,
{
    let Some(origin) = run.files.get(REUSED).cloned().flatten() else {
        return Ok(None);
    };
    let what = format!("the {} run of {}", run.mode, run.subject);
    let expected =
        key().map_err(|error| format!("{what} reuses earlier outcomes, and its key: {error}"))?;
    assert_eq!(expected.workspace, run.subject, "the key is of the run's workspace");
    let recorded = run.files.get(KEY).cloned().flatten().unwrap_or_default();
    if recorded != expected.text() {
        return Err(format!(
            "{what} reuses the outcomes of {origin}, which were tested on other inputs (key \
             `{recorded}`, these trees' `{}`); observe the head again without `--prior`",
            expected.text()
        ));
    }
    let (commit, pr_head) = origin.split_once(' ').unwrap_or((origin.as_str(), ""));
    Ok(Some(format!(
        "The {} run of {} reuses the outcomes of the observation of {} (pull request head {}): \
         its inputs and diff are these trees' (ADR-20261204-1241).",
        run.mode,
        run.subject,
        if commit.is_empty() { "an earlier run" } else { commit },
        if pr_head.is_empty() { "not recorded" } else { pr_head },
    )))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::{INPUTS, KEY, Key, LISTED, REUSED, check, inputs_of, reusable};
    use crate::ratchet::Step;
    use crate::ratchet::observations::{Observations, Run};
    use crate::tidy::scratch::Scratch;

    /// A run of `mode` on the workspace of `key` that exited with `exit`, records `key` and
    /// lists `listed` mutants.
    fn run(mode: &str, exit: i32, key: &Key, listed: &str) -> Run {
        let mut files = BTreeMap::from([(KEY.to_owned(), Some(key.text()))]);
        if mode == "mutants" {
            let _listed = files.insert(LISTED.to_owned(), Some(listed.to_owned()));
        }
        Run {
            subject: key.workspace.clone(),
            placement: String::new(),
            mode: mode.to_owned(),
            exit: Some(exit),
            stdout: String::new(),
            stderr: String::new(),
            files,
        }
    }

    /// Two trees with one changed xtask rule file, an unrelated document and the lint library.
    fn trees(scratch: &Scratch) -> (PathBuf, PathBuf) {
        for (tree, rule) in [("base", "fn a() {}\n"), ("head", "fn a() {}\nfn b() {}\n")] {
            scratch.write(&format!("{tree}/xtask/src/tidy/text.rs"), rule);
            scratch.write(&format!("{tree}/Cargo.lock"), "lock\n");
            scratch.write(&format!("{tree}/docs/notes.md"), "notes\n");
            scratch.write(&format!("{tree}/lints/src/lib.rs"), "lint\n");
        }
        (scratch.root().join("base"), scratch.root().join("head"))
    }

    // Goal: a change to any entry of a workspace's inputs, a file or below a directory, changes
    // that workspace's key, and leaves the other workspace's key as it is unless the path is its
    // input too.
    #[test]
    fn every_input_is_in_the_key() {
        let scratch = Scratch::new("ratchet-reuse-inputs");
        let (base, head) = trees(&scratch);
        let names = ["xtask", "lints"];
        let keys =
            || names.map(|workspace| Key::for_workspace(&base, &head, workspace, &[]).unwrap());
        let entries = INPUTS
            .iter()
            .flat_map(|(workspace, inputs)| inputs.iter().map(move |input| (*workspace, *input)));
        let mut changes = 0_u32;
        for (workspace, input) in entries {
            let before = keys();
            let named = if input.ends_with('/') { format!("{input}p") } else { input.to_owned() };
            let probe = named.trim_start_matches('/');
            changes += 1;
            scratch.write(&format!("head/{probe}"), &format!("change {changes}\n"));
            let after = keys();
            let changed = names.map(|name| {
                let index = usize::from(name == "lints");
                before[index] != after[index]
            });
            let covers = |name: &str| {
                inputs_of(name).iter().any(|own| probe.starts_with(own.trim_start_matches('/')))
            };
            let expected = names.map(|name| name == workspace || covers(name));
            assert_eq!(changed, expected, "{input}: which keys change, xtask's and lints'");
        }
        assert_eq!(changes, 7, "every entry of both workspaces was changed");
    }

    // Goal: xtask's key changes with every file of the head, the lints' only with their own
    // inputs; both change with the base side of the diff and the set of mutated files, and
    // neither with the base's other files. An input of the wrong kind cannot be keyed.
    #[test]
    fn the_key_follows_the_inputs_and_the_diff() {
        let scratch = Scratch::new("ratchet-reuse-key");
        let (base, head) = trees(&scratch);
        let rule = "xtask/src/tidy/text.rs".to_owned();
        let key = || Key::for_workspace(&base, &head, "xtask", &[&rule]).unwrap();
        let lints = || Key::for_workspace(&base, &head, "lints", &[]).unwrap();
        let (first, first_lints) = (key(), lints());
        let text = first.text();
        assert!(text.starts_with("outcome-key-1 xtask inputs "), "{text}");
        assert_eq!(text.len(), "outcome-key-1 xtask inputs  diff ".len() + 2 * 64, "{text}");
        scratch.write("base/xtask/src/other.rs", "core\n");
        assert_eq!(key(), first, "the base's other files do not count");
        scratch.write("head/docs/notes.md", "other notes\n");
        let documented = key();
        assert_ne!(documented, first, "xtask's tests read the documents");
        assert_eq!(lints(), first_lints, "the lints' tests do not");
        scratch.write("head/.cargo/config.toml", "[build]\n");
        let configured = key();
        assert_ne!(configured, documented, "an input that appears");
        assert_ne!(lints(), first_lints, "the cargo configuration is the lints' input");
        scratch.write("base/xtask/src/tidy/text.rs", "fn z() {}\n");
        assert_ne!(key(), configured, "the diff's base side");
        let none = Key::for_workspace(&base, &head, "xtask", &[]).unwrap();
        assert_ne!(none, key(), "which files are mutated");
        scratch.write("head/.github/actions/setup", "a file where a directory is an input\n");
        assert!(Key::for_workspace(&base, &head, "lints", &[]).unwrap_err().contains("setup"));
        assert!(INPUTS.iter().all(|(_, inputs)| inputs.is_sorted()), "keep the inputs sorted");
        assert_eq!(inputs_of("xtask"), ["/"], "xtask's tests read the whole tree");
    }

    // Goal: only a run pair that reached an outcome under the same key is reused, marked with
    // the observation it comes from; a timeout, a failed null run, a recorded failure, another
    // key or a missing null run where there are mutants runs again. A reused run keeps the
    // first observation it came from.
    #[test]
    fn only_outcomes_under_the_same_key_are_reused() {
        let scratch = Scratch::new("ratchet-reuse-runs");
        let (base, head) = trees(&scratch);
        let rule = "xtask/src/tidy/text.rs".to_owned();
        let key = Key::for_workspace(&base, &head, "xtask", &[&rule]).unwrap();
        let mut prior = Observations {
            commit: "c".to_owned(),
            pr_head: "p".to_owned(),
            runs: vec![run("mutants", 2, &key, "3"), run("null", 0, &key, "")],
            ..Observations::default()
        };
        let reused = reusable(&prior, "xtask", &key).unwrap();
        assert_eq!(reused.len(), 2, "the mutation and the null run");
        assert!(reused.iter().all(|run| run.files[REUSED].as_deref() == Some("c p")));
        assert!(reusable(&prior, "lints", &key).is_none(), "another workspace's runs");
        let again = Observations { runs: reused, commit: "d".to_owned(), ..prior.clone() };
        let chained = reusable(&again, "xtask", &key).unwrap();
        assert_eq!(chained[0].files[REUSED].as_deref(), Some("c p"), "the first origin stays");
        let other = Key::for_workspace(&base, &head, "xtask", &[]).unwrap();
        assert!(reusable(&prior, "xtask", &other).is_none(), "another key");
        prior.runs[1].exit = Some(101);
        assert!(reusable(&prior, "xtask", &key).is_none(), "a failed null run");
        prior.runs[1].exit = Some(0);
        prior.runs[0].exit = Some(3);
        assert!(reusable(&prior, "xtask", &key).is_none(), "a timeout");
        prior.runs[0].exit = Some(0);
        prior.fail(Step::NullRun, "xtask: killed");
        assert!(reusable(&prior, "xtask", &key).is_none(), "a recorded failure");
        prior.failures.clear();
        let _null = prior.runs.pop();
        assert!(reusable(&prior, "xtask", &key).is_none(), "mutants without a null run");
        prior.runs[0] = run("mutants", 0, &key, "0");
        assert_eq!(reusable(&prior, "xtask", &key).unwrap().len(), 1, "no mutants, no null run");
        prior.skipped = true;
        assert!(reusable(&prior, "xtask", &key).is_none(), "a skipped observation");
    }

    // Goal: the judge takes a reused run only when the key it records is the trees' key, and
    // judges a fresh run as it is, with or without a key.
    #[test]
    fn the_judge_checks_a_reused_run_s_key() {
        let scratch = Scratch::new("ratchet-reuse-check");
        let (base, head) = trees(&scratch);
        let rule = "xtask/src/tidy/text.rs".to_owned();
        let key = Key::for_workspace(&base, &head, "xtask", &[&rule]).unwrap();
        let mut fresh = run("mutants", 0, &key, "1");
        let unused = || -> Result<Key, String> { panic!("a fresh run's key is not computed") };
        assert_eq!(check(&fresh, unused), Ok(None), "a fresh run");
        let _key = fresh.files.remove(KEY);
        assert_eq!(check(&fresh, unused), Ok(None), "a fresh run without a key");
        let prior = Observations {
            commit: "c".to_owned(),
            pr_head: "p".to_owned(),
            runs: vec![run("mutants", 0, &key, "0")],
            ..Observations::default()
        };
        let reused = reusable(&prior, "xtask", &key).unwrap().remove(0);
        let note = check(&reused, || Ok(key.clone())).unwrap().unwrap();
        assert!(note.contains("of the observation of c (pull request head p)"), "{note}");
        scratch.write("head/xtask/src/tidy/text.rs", "fn changed() {}\n");
        let moved = || Key::for_workspace(&base, &head, "xtask", &[&rule]);
        let error = check(&reused, moved).unwrap_err();
        assert!(error.contains("tested on other inputs"), "{error}");
        let unreadable = check(&reused, || Err("cannot read".to_owned())).unwrap_err();
        assert!(unreadable.contains("its key: cannot read"), "{unreadable}");
    }
}
