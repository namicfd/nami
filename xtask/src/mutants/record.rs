//! The record of a night: tonight's outcomes go into the store, and the report covers every
//! mutant of the listing.
//!
//! The new store holds one entry per mutant of tonight's listing that has an outcome:
//! tonight's if it was tested, else its stored one, renamed to tonight's name, since its lines
//! may have moved. A new mutant that waits for a later night has none yet.
//! Entries for keys that are no longer listed are dropped. When two shards test the same
//! mutant, which happens only to the field deletions that cargo-mutants' `--re` does not filter
//! ([`super::plan`]), the worse outcome counts.
//!
//! The night passes when every mutant of the listing has an outcome, caught or unviable, at
//! most `nights` nights old; every planned mutant was tested; and every outcome tonight names a
//! mutant of the listing. A stored miss fails every night until a change to its function or a
//! revalidation finds it caught, so that the report shows every miss of the workspace each
//! night (ADR-20261204-1305).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::key::Key;
use super::store::{Entry, Outcome, Store};

/// The most names of untested or stale mutants that the report lists.
const NAMES_LISTED_MAX: usize = 50;

/// One line of the plan: a mutant of the listing, and the shard that tests it tonight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    /// The mutant's key.
    pub key: Key,
    /// The shard that tests it tonight, or `None`.
    pub shard: Option<u32>,
    /// Its name in tonight's listing.
    pub name: String,
}

/// Reads the plan's lines: `key`, the shard or `-`, and the name, separated by tabs.
///
/// # Errors
///
/// Returns an error if a line has another shape, or a name or a key comes twice.
pub fn parse_plan(text: &str) -> Result<Vec<Planned>, String> {
    let mut planned = Vec::new();
    let mut names = BTreeMap::new();
    for (number, line) in (1_u32..).zip(text.lines()) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [hexadecimal, position, name] = fields.as_slice() else {
            return Err(format!("plan line {number}: not `key<TAB>shard<TAB>name`"));
        };
        let shard = match *position {
            "-" => None,
            digits => {
                Some(digits.parse::<u32>().map_err(|error| format!("line {number}: {error}"))?)
            }
        };
        let key: Key =
            hexadecimal.parse().map_err(|error| format!("plan line {number}: {error}"))?;
        if names.insert((*name).to_owned(), key).is_some() || name.is_empty() {
            return Err(format!("plan line {number}: the name `{name}` is empty or comes twice"));
        }
        planned.push(Planned { key, shard, name: (*name).to_owned() });
    }
    let mut keys: Vec<Key> = planned.iter().map(|entry| entry.key).collect();
    keys.sort_unstable();
    keys.dedup();
    if keys.len() != planned.len() {
        return Err("a key comes twice in the plan".to_owned());
    }
    Ok(planned)
}

/// What a night leaves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The new store.
    pub store: Store,
    /// The report, in Markdown.
    pub report: String,
    /// Whether the night passes.
    pub passes: bool,
}

/// What was tested tonight, and how old an outcome may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tonight<'c> {
    /// The commit that was tested.
    pub commit: &'c str,
    /// Tonight, in days since 1970-01-01 UTC.
    pub night: u32,
    /// An outcome more than this many nights old is stale.
    pub nights: u32,
}

/// The night's facts, which the report states.
#[derive(Default)]
struct Facts {
    /// How many mutants were tested tonight.
    tested: usize,
    /// The names of the mutants planned tonight that have no outcome from tonight.
    planned_untested: Vec<String>,
    /// The names in tonight's outcomes that the plan does not hold.
    unknown: Vec<String>,
    /// The names of the mutants with no outcome at all.
    untested: Vec<String>,
    /// The names of the mutants whose outcome is stale.
    stale: Vec<String>,
    /// The age of the oldest outcome, in nights.
    oldest: u32,
    /// The mutants by their outcome, each name with when it was tested.
    by_outcome: BTreeMap<Outcome, Vec<String>>,
}

impl Facts {
    /// How many listed mutants have the outcome `outcome`.
    fn count(&self, outcome: Outcome) -> usize {
        let count = self.by_outcome.get(&outcome).map_or(0, Vec::len);
        assert!(count > 0 || !self.by_outcome.contains_key(&outcome), "no empty list is kept");
        count
    }

    /// Whether the night passes: no gap of any kind.
    fn passes(&self) -> bool {
        let failing = Outcome::ALL.into_iter().filter(|outcome| !outcome.passes());
        let failed: usize = failing.map(|outcome| self.count(outcome)).sum();
        let passes = failed == 0
            && self.untested.is_empty()
            && self.stale.is_empty()
            && self.planned_untested.is_empty()
            && self.unknown.is_empty();
        assert!(!passes || self.count(Outcome::Missed) == 0, "a miss never passes");
        passes
    }
}

/// Tonight's outcomes by index into `planned`, the worse one where a mutant was tested twice,
/// and the names that are not in the plan.
fn fresh(
    planned: &[Planned],
    lists: &[Vec<(String, Outcome)>],
) -> (BTreeMap<usize, Outcome>, Vec<String>) {
    let index: BTreeMap<&str, usize> =
        planned.iter().enumerate().map(|(i, entry)| (entry.name.as_str(), i)).collect();
    assert_eq!(index.len(), planned.len(), "the plan's names are distinct");
    let mut found: BTreeMap<usize, Outcome> = BTreeMap::new();
    let mut unknown = Vec::new();
    for (name, outcome) in lists.iter().flatten() {
        match index.get(name.as_str()) {
            Some(&i) => {
                let worst = found.get(&i).map_or(*outcome, |earlier| (*earlier).max(*outcome));
                let _earlier = found.insert(i, worst);
            }
            None => unknown.push(name.clone()),
        }
    }
    assert!(found.len() <= planned.len(), "at most one outcome per planned mutant");
    (found, unknown)
}

/// The record of a night: `planned` is tonight's plan, `old` the store it was made from, and
/// `lists` the shards' outcomes.
#[must_use]
pub fn record(
    planned: &[Planned],
    old: &Store,
    lists: &[Vec<(String, Outcome)>],
    tonight: Tonight<'_>,
) -> Record {
    assert!(tonight.nights >= 1, "outcomes stay fresh for at least one night");
    let (outcomes, unknown) = fresh(planned, lists);
    let mut store = Store::new();
    let mut facts = Facts { tested: outcomes.len(), unknown, ..Facts::default() };
    for (i, mutant) in planned.iter().enumerate() {
        let name = mutant.name.clone();
        let commit = tonight.commit.to_owned();
        let found = match (outcomes.get(&i), old.get(&mutant.key)) {
            (Some(&outcome), _) => Some(Entry { outcome, night: tonight.night, commit, name }),
            (None, Some(stored)) => Some(Entry { name, ..stored.clone() }),
            (None, None) => None,
        };
        if mutant.shard.is_some() && !outcomes.contains_key(&i) {
            facts.planned_untested.push(mutant.name.clone());
        }
        let Some(entry) = found else {
            facts.untested.push(mutant.name.clone());
            continue;
        };
        // An outcome dated after tonight is the store's error: it fails the night with the
        // stale ones, and the next plan tests it first.
        let Some(age) = tonight.night.checked_sub(entry.night) else {
            facts
                .stale
                .push(format!("{} (dated night {}, after tonight)", mutant.name, entry.night));
            facts.by_outcome.entry(entry.outcome).or_default().push(mutant.name.clone());
            let _none = store.insert(mutant.key, entry);
            continue;
        };
        facts.oldest = facts.oldest.max(age);
        if age > tonight.nights {
            facts.stale.push(mutant.name.clone());
        }
        let label = if outcomes.contains_key(&i) {
            format!("{} (tonight)", mutant.name)
        } else {
            format!("{} (night {}, {age} nights ago)", mutant.name, entry.night)
        };
        facts.by_outcome.entry(entry.outcome).or_default().push(label);
        let _none = store.insert(mutant.key, entry);
    }
    let report = report(&facts, planned.len(), tonight);
    let fits = store.len() + facts.untested.len() == planned.len();
    assert!(fits, "each mutant is stored or untested");
    Record { store, report, passes: facts.passes() }
}

/// Appends a heading and the lines `names` in a code block, if there are any.
fn list(text: &mut String, heading: &str, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let before = text.len();
    writeln!(text, "\n{heading}:\n\n```").expect("writing to a String does not fail");
    for name in names {
        writeln!(text, "{name}").expect("writing to a String does not fail");
    }
    text.push_str("```\n");
    assert!(text.len() > before, "the list was written");
}

/// Appends a heading and the first [`NAMES_LISTED_MAX`] of `names`, if there are any.
fn list_some(text: &mut String, heading: &str, names: &[String]) {
    let shown = names.len().min(NAMES_LISTED_MAX);
    let counted = format!("{heading} ({shown} of {})", names.len());
    list(text, &counted, names.get(..shown).unwrap_or_default());
    assert!(shown <= NAMES_LISTED_MAX, "at most the limit is listed");
}

/// The night's report in Markdown.
fn report(facts: &Facts, listed: usize, tonight: Tonight<'_>) -> String {
    let Tonight { commit, night, nights } = tonight;
    let mut text = String::from("### mutants (full): the night's record\n\n");
    writeln!(
        text,
        "Commit {commit}, night {night}. {listed} mutants listed; {} tested tonight. Every \
         listed mutant's last outcome: {} caught, {} missed, {} timed out, {} unviable; {} with \
         no outcome yet. The oldest outcome is {} nights old; {} are older than {nights} nights.",
        facts.tested,
        facts.count(Outcome::Caught),
        facts.count(Outcome::Missed),
        facts.count(Outcome::Timeout),
        facts.count(Outcome::Unviable),
        facts.untested.len(),
        facts.oldest,
        facts.stale.len(),
    )
    .expect("writing to a String does not fail");
    let passes = facts.passes();
    let result = if passes { "every mutant is caught or unviable." } else { "the night fails." };
    writeln!(text, "\nResult: {result}").expect("writing to a String does not fail");
    let missed = facts.by_outcome.get(&Outcome::Missed).map_or(&[][..], Vec::as_slice);
    let timeout = facts.by_outcome.get(&Outcome::Timeout).map_or(&[][..], Vec::as_slice);
    list(&mut text, "Missed", missed);
    list(&mut text, "Timed out", timeout);
    list(&mut text, "Outcomes for mutants that the listing does not hold", &facts.unknown);
    list(
        &mut text,
        "Planned tonight but not tested (a shard failed or ran out of time)",
        &facts.planned_untested,
    );
    list_some(
        &mut text,
        &format!("Older than {nights} nights, or dated after tonight"),
        &facts.stale,
    );
    list_some(&mut text, "With no outcome yet", &facts.untested);
    assert!(text.contains("Result: "), "the report states its result");
    text
}

#[cfg(test)]
mod tests {
    use super::{Planned, Tonight, parse_plan, record};
    use crate::mutants::key::Key;
    use crate::mutants::store::{Entry, Outcome, Store};

    /// The commit tested in these tests.
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    /// An earlier commit.
    const EARLIER: &str = "fedcba9876543210fedcba9876543210fedcba98";

    /// A plan of the mutants `m0` to `m{count - 1}`, key `i`; those in `shards` are planned.
    fn plan(count: u64, shards: &[u64]) -> Vec<Planned> {
        (0..count)
            .map(|i| Planned {
                key: Key::numbered(i),
                shard: shards.contains(&i).then_some(0),
                name: format!("m{i}"),
            })
            .collect()
    }

    /// A store entry for key `key`: `outcome` on `night`.
    fn entry(key: u64, outcome: Outcome, night: u32) -> (Key, Entry) {
        let stored =
            Entry { outcome, night, commit: EARLIER.to_owned(), name: format!("old{key}") };
        (Key::numbered(key), stored)
    }

    /// Tonight is `night`, testing [`COMMIT`], and outcomes stay fresh for 7 nights.
    fn tonight(night: u32) -> Tonight<'static> {
        Tonight { commit: COMMIT, night, nights: 7 }
    }

    /// The outcomes `(name, outcome)` of one shard.
    fn shard(outcomes: &[(&str, Outcome)]) -> Vec<(String, Outcome)> {
        outcomes.iter().map(|&(name, outcome)| (name.to_owned(), outcome)).collect()
    }

    // Goal: tonight's outcomes replace stored ones, the rest are kept under tonight's names,
    // and keys that left the listing are dropped.
    #[test]
    fn the_new_store_holds_every_listed_mutant_once() {
        let old: Store = [
            entry(0, Outcome::Caught, 100),
            entry(1, Outcome::Missed, 101),
            entry(9, Outcome::Caught, 90),
        ]
        .into_iter()
        .collect();
        let lists = [shard(&[("m1", Outcome::Caught), ("m2", Outcome::Unviable)])];
        let night = record(&plan(3, &[1, 2]), &old, &lists, tonight(104));
        let expected: Store = [
            (Key::numbered(0), Entry { name: "m0".to_owned(), ..entry(0, Outcome::Caught, 100).1 }),
            (
                Key::numbered(1),
                Entry {
                    outcome: Outcome::Caught,
                    night: 104,
                    commit: COMMIT.to_owned(),
                    name: "m1".to_owned(),
                },
            ),
            (
                Key::numbered(2),
                Entry {
                    outcome: Outcome::Unviable,
                    night: 104,
                    commit: COMMIT.to_owned(),
                    name: "m2".to_owned(),
                },
            ),
        ]
        .into_iter()
        .collect();
        assert_eq!(night.store, expected);
        assert!(night.passes, "all caught or unviable, none stale: {}", night.report);
        assert!(night.report.contains("3 mutants listed; 2 tested tonight"), "{}", night.report);
        assert!(night.report.contains("The oldest outcome is 4 nights old"), "{}", night.report);
    }

    // Goal: each reason to fail fails the night on its own, and the report names the mutants.
    #[test]
    fn every_gap_fails_the_night() {
        let old: Store =
            [entry(0, Outcome::Caught, 100), entry(1, Outcome::Caught, 100)].into_iter().collect();
        let fine = [shard(&[("m1", Outcome::Caught)])];
        assert!(record(&plan(2, &[1]), &old, &fine, tonight(107)).passes, "seven nights is fresh");
        let cases = [
            (
                plan(2, &[1]),
                vec![shard(&[("m1", Outcome::Caught)])],
                108,
                "Older than 7 nights, or dated after tonight (1 of 1):\n\n```\nm0",
            ),
            (
                plan(2, &[1]),
                vec![shard(&[("m1", Outcome::Caught)])],
                99,
                "m0 (dated night 100, after tonight)",
            ),
            (
                plan(2, &[1]),
                vec![shard(&[("m1", Outcome::Missed)])],
                101,
                "Missed:\n\n```\nm1 (tonight)",
            ),
            (plan(2, &[1]), vec![shard(&[("m1", Outcome::Timeout)])], 101, "Timed out:\n\n```\nm1"),
            (plan(2, &[1]), vec![shard(&[])], 101, "not tested (a shard failed"),
            (
                plan(2, &[1]),
                vec![shard(&[("m1", Outcome::Caught), ("m7", Outcome::Caught)])],
                101,
                "does not hold:\n\n```\nm7",
            ),
            (
                plan(3, &[1]),
                vec![shard(&[("m1", Outcome::Caught)])],
                101,
                "With no outcome yet (1 of 1):\n\n```\nm2",
            ),
        ];
        for (planned, lists, night, needle) in cases {
            let result = record(&planned, &old, &lists, tonight(night));
            assert!(!result.passes, "fails: {needle}");
            assert!(
                result.report.contains(needle),
                "the report says `{needle}`: {}",
                result.report
            );
            assert!(result.report.contains("Result: the night fails."), "{}", result.report);
        }
    }

    // Goal: a mutant that two shards tested keeps the worse outcome, and a stored miss fails.
    #[test]
    fn the_worse_outcome_counts_and_a_stored_miss_fails() {
        let lists = [shard(&[("m0", Outcome::Caught)]), shard(&[("m0", Outcome::Missed)])];
        let twice = record(&plan(1, &[0]), &Store::new(), &lists, tonight(5));
        assert_eq!(
            twice.store.get(&Key::numbered(0)).map(|stored| stored.outcome),
            Some(Outcome::Missed)
        );
        let old: Store = [entry(0, Outcome::Missed, 3)].into_iter().collect();
        let stored = record(&plan(1, &[]), &old, &[], tonight(5));
        assert!(!stored.passes, "a stored miss fails");
        assert!(stored.report.contains("m0 (night 3, 2 nights ago)"), "{}", stored.report);
    }

    // Goal: the plan's lines read back, and malformed or repeated lines are errors.
    #[test]
    fn a_plan_reads_its_lines() {
        let (one, two) = (Key::numbered(1), Key::numbered(2));
        let text = format!("{one}\t0\tm1: replace\n{two}\t-\tm2\n");
        let expected = vec![
            Planned { key: one, shard: Some(0), name: "m1: replace".to_owned() },
            Planned { key: two, shard: None, name: "m2".to_owned() },
        ];
        assert_eq!(parse_plan(&text), Ok(expected));
        for wrong in [
            format!("{one}\t0"),
            format!("{one}\t0\tm\ttab"),
            "1\t0\tm".to_owned(),
            format!("{one}\tx\tm"),
            format!("{one}\t0\t"),
            format!("{one}\t0\tm\n{two}\t0\tm"),
            format!("{one}\t0\tm\n{one}\t0\tn"),
        ] {
            assert!(parse_plan(&wrong).is_err(), "refused: {wrong:?}");
        }
    }
}
