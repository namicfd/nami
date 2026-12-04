//! The outcome store: the last outcome of each mutant, by its key ([`super::key`]).
//!
//! The store is a text file. Its first line is [`HEADER`]; each line after it is one entry,
//! five fields separated by tabs: the key, the outcome (`caught`, `missed`, `timeout` or
//! `unviable`), the night on which the mutant was tested, as days since 1970-01-01 UTC, the
//! commit that was tested, and the mutant's name, for people who read the file. The entries are
//! sorted by name and then by key, so that two stores compare line by line.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::key::Key;
use crate::json::{self, Value};

/// The first line of a store; a change to the format changes it.
pub const HEADER: &str = "nami mutants store 1";

/// What testing a mutant showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// The build failed with the mutant: no test could run.
    Unviable,
    /// A test failed with the mutant.
    Caught,
    /// The tests ran past their time limit with the mutant.
    Timeout,
    /// Every test passed with the mutant.
    Missed,
}

impl Outcome {
    /// Every outcome, from the best to the worst.
    pub const ALL: [Self; 4] = [Self::Unviable, Self::Caught, Self::Timeout, Self::Missed];

    /// The outcome's word in the store.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Unviable => "unviable",
            Self::Caught => "caught",
            Self::Timeout => "timeout",
            Self::Missed => "missed",
        }
    }

    /// The outcome whose word is `word`.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        let found = Self::ALL.into_iter().find(|outcome| outcome.word() == word);
        assert!(found.is_none_or(|outcome| outcome.word() == word), "the word maps back");
        found
    }

    /// The outcome of a mutant's `summary` in cargo-mutants' `outcomes.json`.
    #[must_use]
    pub fn from_summary(summary: &str) -> Option<Self> {
        let found = match summary {
            "CaughtMutant" => Some(Self::Caught),
            "MissedMutant" => Some(Self::Missed),
            "Timeout" => Some(Self::Timeout),
            "Unviable" => Some(Self::Unviable),
            _ => None,
        };
        assert!(found.is_none() || summary.len() >= "Timeout".len(), "a known summary");
        found
    }

    /// Whether the outcome leaves nothing to fix: the mutant was caught, or cannot be built.
    #[must_use]
    pub fn passes(self) -> bool {
        let passes = matches!(self, Self::Caught | Self::Unviable);
        assert_eq!(passes, self <= Self::Caught, "the passing outcomes are the best two");
        passes
    }
}

/// One entry of the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What testing the mutant showed.
    pub outcome: Outcome,
    /// The night on which it was tested, as days since 1970-01-01 UTC.
    pub night: u32,
    /// The commit that was tested.
    pub commit: String,
    /// The mutant's name when it was tested.
    pub name: String,
}

/// The store: the last outcome of each key.
pub type Store = BTreeMap<Key, Entry>;

/// Whether `commit` looks like a git object name: 40 or 64 lowercase hexadecimal digits.
fn is_commit(commit: &str) -> bool {
    let hexadecimal = commit.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    hexadecimal && matches!(commit.len(), 40 | 64)
}

/// Reads one entry line of a store.
fn entry(line: &str) -> Result<(Key, Entry), String> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [key, word, digits, commit, name] = fields.as_slice() else {
        return Err(format!("{} fields instead of 5", fields.len()));
    };
    let outcome = Outcome::from_word(word).ok_or(format!("unknown outcome `{word}`"))?;
    let night = digits.parse::<u32>().map_err(|error| format!("night `{digits}`: {error}"))?;
    if !is_commit(commit) {
        return Err(format!("`{commit}` is not a commit"));
    }
    if name.is_empty() {
        return Err("the name is empty".to_owned());
    }
    let parsed = Entry { outcome, night, commit: (*commit).to_owned(), name: (*name).to_owned() };
    Ok((key.parse()?, parsed))
}

/// Reads a store's text.
///
/// # Errors
///
/// Returns an error if the first line is not [`HEADER`], a line is not an entry, or a key comes
/// twice.
pub fn parse(text: &str) -> Result<Store, String> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(format!("the store does not start with the line `{HEADER}`"));
    }
    let mut store = Store::new();
    for (number, line) in (2_u32..).zip(lines) {
        let (key, parsed) = entry(line).map_err(|error| format!("line {number}: {error}"))?;
        if store.insert(key, parsed).is_some() {
            return Err(format!("line {number}: the key {key} comes twice"));
        }
    }
    assert!(text.starts_with(HEADER), "a parsed store starts with its header");
    Ok(store)
}

/// The text of `store`, which [`parse`] reads back.
#[must_use]
pub fn render(store: &Store) -> String {
    let mut entries: Vec<(&Key, &Entry)> = store.iter().collect();
    entries.sort_by(|left, right| left.1.name.cmp(&right.1.name).then(left.0.cmp(right.0)));
    let mut text = format!("{HEADER}\n");
    for (key, stored) in entries {
        assert!(!stored.name.contains(['\t', '\n']), "a name holds no tab or line break");
        let Entry { outcome, night, commit, name } = stored;
        writeln!(text, "{key}\t{}\t{night}\t{commit}\t{name}", outcome.word())
            .expect("writing to a String does not fail");
    }
    assert_eq!(text.lines().count(), store.len() + 1, "one line per entry and the header");
    text
}

/// The mutants' outcomes in cargo-mutants' `outcomes.json`, as `(name, outcome)` in the file's
/// order. The baseline's entry is skipped.
///
/// # Errors
///
/// Returns an error if the text is not an `outcomes.json` of cargo-mutants 27, or a mutant's
/// summary is not one of its four outcomes.
pub fn outcomes(text: &str) -> Result<Vec<(String, Outcome)>, String> {
    let parsed = json::parse(text).map_err(|error| format!("not JSON: {error:?}"))?;
    let entries = parsed.get("outcomes").and_then(Value::as_array).ok_or("no `outcomes` array")?;
    let mut found = Vec::new();
    for scenario_entry in entries {
        let scenario = scenario_entry.get("scenario").ok_or("an outcome without `scenario`")?;
        if scenario.as_str() == Some("Baseline") {
            continue;
        }
        let mutant =
            scenario.get("Mutant").ok_or("a scenario that is neither baseline nor mutant")?;
        let name = mutant.get("name").and_then(Value::as_str).ok_or("a mutant without a name")?;
        let summary = scenario_entry
            .get("summary")
            .and_then(Value::as_str)
            .ok_or("an outcome without a summary")?;
        let outcome = Outcome::from_summary(summary)
            .ok_or_else(|| format!("{name}: unknown summary `{summary}`"))?;
        found.push((name.to_owned(), outcome));
    }
    assert!(found.len() <= entries.len(), "at most one outcome per entry");
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{Entry, HEADER, Outcome, Store, outcomes, parse, render};
    use crate::mutants::key::Key;

    /// A commit name.
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    // Goal: render and parse are inverse, and entries are sorted by name.
    #[test]
    fn a_store_reads_back_what_it_wrote() {
        let mut store = Store::new();
        for (key, outcome, name) in
            [(2, Outcome::Missed, "b.rs:1:1: x"), (1, Outcome::Caught, "c.rs:1:1: y")]
        {
            let stored =
                Entry { outcome, night: 20_000, commit: COMMIT.to_owned(), name: name.to_owned() };
            assert!(store.insert(Key::numbered(key), stored).is_none(), "fresh keys");
        }
        let text = render(&store);
        assert_eq!(
            text,
            format!(
                "{HEADER}\n{two}\tmissed\t20000\t{COMMIT}\tb.rs:1:1: x\n\
                 {one}\tcaught\t20000\t{COMMIT}\tc.rs:1:1: y\n",
                one = Key::numbered(1),
                two = Key::numbered(2),
            )
        );
        assert_eq!(parse(&text), Ok(store));
        assert_eq!(parse(&format!("{HEADER}\n")), Ok(Store::new()), "an empty store");
    }

    // Goal: every malformed line, a missing header and a repeated key are errors.
    #[test]
    fn a_store_that_is_not_one_is_refused() {
        let one = Key::numbered(1).to_string();
        let line = format!("{one}\tcaught\t1\t{COMMIT}\tname");
        for wrong in [
            String::new(),
            line.clone(),
            format!("{HEADER}\n{line}\n{line}"),
            format!("{HEADER}\n{}", line.replace("caught", "killed")),
            format!("{HEADER}\n{}", line.replace("\t1\t", "\t-1\t")),
            format!("{HEADER}\n{}", line.replace(COMMIT, "main")),
            format!("{HEADER}\n{}", line.replace(COMMIT, &COMMIT[1..])),
            format!("{HEADER}\n{}", line.replace(COMMIT, &COMMIT.replace('0', "g"))),
            format!("{HEADER}\n{}", line.replace("\tname", "\t")),
            format!("{HEADER}\n{}", line.replace("\tname", "")),
            format!("{HEADER}\n{}", line.replace(&one, "1")),
        ] {
            assert!(parse(&wrong).is_err(), "refused: {wrong:?}");
        }
    }

    // Goal: each mutant's summary maps to its outcome, the baseline is skipped, and an
    // unknown summary is an error.
    #[test]
    fn outcomes_are_read_from_cargo_mutants_outcomes_json() {
        let mutant = |name: &str, summary: &str| {
            format!(r#"{{"scenario": {{"Mutant": {{"name": "{name}"}}}}, "summary": "{summary}"}}"#)
        };
        let all = [
            r#"{"scenario": "Baseline", "summary": "Success"}"#.to_owned(),
            mutant("a", "CaughtMutant"),
            mutant("b", "MissedMutant"),
            mutant("c", "Timeout"),
            mutant("d", "Unviable"),
        ];
        let text = format!(r#"{{"total_mutants": 4, "outcomes": [{}]}}"#, all.join(","));
        let expected = [
            ("a", Outcome::Caught),
            ("b", Outcome::Missed),
            ("c", Outcome::Timeout),
            ("d", Outcome::Unviable),
        ];
        let found = outcomes(&text).expect("readable");
        let names: Vec<(&str, Outcome)> =
            found.iter().map(|(name, o)| (name.as_str(), *o)).collect();
        assert_eq!(names, expected);
        let unknown = format!(r#"{{"outcomes": [{}]}}"#, mutant("e", "Success"));
        assert!(outcomes(&unknown).is_err(), "a mutant cannot succeed");
        assert!(outcomes("{}").is_err(), "no outcomes array");
        assert!(outcomes("[").is_err(), "not JSON");
    }

    // Goal: the words and summaries map one to one, and only the two best outcomes pass.
    #[test]
    fn only_caught_and_unviable_pass() {
        for outcome in Outcome::ALL {
            assert_eq!(Outcome::from_word(outcome.word()), Some(outcome));
        }
        let passing: Vec<Outcome> = Outcome::ALL.into_iter().filter(|o| o.passes()).collect();
        assert_eq!(passing, [Outcome::Unviable, Outcome::Caught]);
        assert_eq!(Outcome::from_word("Caught"), None);
        assert_eq!(Outcome::from_summary("Success"), None);
    }
}
