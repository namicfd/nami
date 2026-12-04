//! Tonight's plan: which mutants the nightly run tests, in which shard.
//!
//! A mutant whose key is not in the store is new: its function, its mutation or the
//! environment changed since it was last tested, or it never was. The other mutants have a
//! stored outcome, which is tested again, the oldest first: at least a seventh of them
//! (`ceil(known / nights)`) each night, as far as the night's capacity allows, so that every
//! stored outcome is tested again within `nights` nights (ADR-20261204-1305). That revalidation
//! bounds what the key leaves out: a changed test or a change elsewhere in the package shows within
//! `nights` nights. The order ([`select`]) is the overdue stored outcomes, then the new mutants in
//! the listing's order, then the rest of the revalidation. The night tests at most `shards_max *
//! per_shard` mutants; whatever does not fit waits for the next night, and the record says so
//! ([`super::record`]).
//!
//! The selection is split into as few shards as hold it at `per_shard` mutants or fewer, of
//! near-equal size, each in the listing's order. A shard runs cargo-mutants with its arguments
//! ([`arguments`]): a `--file` for each file it tests and a `--re` that matches exactly the name
//! of each of its mutants. cargo-mutants 27.1 applies neither `--re` nor `--exclude-re` to the
//! mutants that delete a field from a struct expression, so a shard also tests those of its
//! files' mutants; the `--file` filters keep them to its own files, and the record keeps their
//! outcomes like any other.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::key::Mutant;
use super::store::Store;

/// The limits of one night.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Every stored outcome is tested again within this many nights while nothing changes.
    pub nights: u32,
    /// The most mutants in one shard.
    pub per_shard: u32,
    /// The most shards in one night.
    pub shards_max: u32,
    /// Tonight, in days since 1970-01-01 UTC.
    pub tonight: u32,
}

/// Tonight's selection: indices into the listing, by shard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The listing's indices that each shard tests, in the listing's order.
    pub shards: Vec<Vec<usize>>,
    /// How many of the listing's mutants are new.
    pub new: usize,
    /// How many new mutants the night tests; the rest wait.
    pub new_tested: usize,
    /// How many mutants with a stored outcome the night tests again.
    pub revalidated: usize,
}

/// The listing's indices of the new mutants, and of those with a stored outcome as
/// `(night, index)` sorted oldest first. An outcome dated after `tonight` sorts as night 0, the
/// oldest: the store is wrong about it, and testing it again replaces it.
fn split(mutants: &[Mutant], store: &Store, tonight: u32) -> (Vec<usize>, Vec<(u32, usize)>) {
    let mut new = Vec::new();
    let mut known = Vec::new();
    for (listing_index, mutant) in mutants.iter().enumerate() {
        match store.get(&mutant.key) {
            Some(stored) if stored.night > tonight => known.push((0, listing_index)),
            Some(stored) => known.push((stored.night, listing_index)),
            None => new.push(listing_index),
        }
    }
    known.sort_unstable();
    assert_eq!(new.len() + known.len(), mutants.len(), "each mutant is new or known");
    (new, known)
}

/// The plan for `mutants`, the listing, against `store`, within `limits`.
///
/// Stored outcomes that are `nights` nights old or older come first: without a test
/// tonight they would be stale tomorrow. Then the new mutants, then the oldest of
/// the other stored outcomes, until a seventh of the stored outcomes (or all the overdue ones,
/// if more) are tested again. So a night that fell short, because a shard ran out of time, a
/// night was dropped or new mutants filled it, is made up on the nights after.
#[must_use]
pub fn select(mutants: &[Mutant], store: &Store, limits: Limits) -> Plan {
    assert!(limits.nights >= 1 && limits.per_shard >= 1, "the limits are positive: {limits:?}");
    assert!(limits.shards_max >= 1, "a night has at least one shard: {limits:?}");
    let (new, known) = split(mutants, store, limits.tonight);
    let nights = usize::try_from(limits.nights).expect("a u32 fits usize");
    let per_shard = usize::try_from(limits.per_shard).expect("a u32 fits usize");
    let capacity = per_shard * usize::try_from(limits.shards_max).expect("a u32 fits usize");
    let soon = limits.tonight.saturating_sub(limits.nights);
    let overdue = known.iter().take_while(|&&(night, _)| night <= soon).count();
    let due = known.len().div_ceil(nights).max(overdue);
    let index = |&(_, listing_index): &(u32, usize)| listing_index;
    let wanted: Vec<usize> = known
        .iter()
        .take(overdue)
        .map(index)
        .chain(new.iter().copied())
        .chain(known.iter().take(due).skip(overdue).map(index))
        .take(capacity)
        .collect();
    let new_tested = wanted.len().saturating_sub(overdue).min(new.len());
    let count = wanted.len().div_ceil(per_shard);
    let length = if count == 0 { 1 } else { wanted.len().div_ceil(count) };
    let shards: Vec<Vec<usize>> = wanted
        .chunks(length)
        .map(|chunk| {
            let mut shard = chunk.to_vec();
            shard.sort_unstable();
            shard
        })
        .collect();
    assert_eq!(shards.len(), count, "as few shards as hold the selection");
    assert!(shards.iter().all(|shard| shard.len() <= per_shard), "no shard over its limit");
    Plan { shards, new: new.len(), new_tested, revalidated: wanted.len() - new_tested }
}

/// `name` as a regular expression, in the syntax of Rust's `regex` crate, that matches it and
/// only it.
#[must_use]
pub fn exact(name: &str) -> String {
    let mut pattern = String::with_capacity(name.len() + 8);
    pattern.push('^');
    for character in name.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(character) {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('$');
    assert!(pattern.len() >= name.len() + 2, "the pattern holds the name and its anchors");
    pattern
}

/// The arguments of cargo-mutants, one per line, that test the mutants `shard` of the listing
/// `mutants`: a `--file` for each of their files, then a `--re` for each of their names.
///
/// # Errors
///
/// Returns an error if a file's path holds a character that cargo-mutants' globs read as a
/// pattern, so that `--file` could select other files too.
pub fn arguments(mutants: &[Mutant], shard: &[usize]) -> Result<String, String> {
    assert!(!shard.is_empty(), "a shard tests at least one mutant");
    let chosen: Vec<&Mutant> = shard.iter().filter_map(|&i| mutants.get(i)).collect();
    assert_eq!(chosen.len(), shard.len(), "every index is in the listing");
    let files: BTreeSet<&str> = chosen.iter().map(|mutant| mutant.file.as_str()).collect();
    let mut text = String::new();
    for file in files {
        if file.contains(['*', '?', '[', ']', '{', '}', '!', '\n']) {
            return Err(format!("the path `{file}` holds a glob's special character"));
        }
        writeln!(text, "--file={file}").expect("writing to a String does not fail");
    }
    for mutant in chosen {
        writeln!(text, "--re={}", exact(&mutant.name)).expect("writing to a String does not fail");
    }
    Ok(text)
}

/// How many mutants cargo-mutants tests with the arguments of `shard` ([`arguments`]).
///
/// They are its own, and every other mutant of its files that `--re` does not filter
/// ([`Mutant::unfiltered`]). The shard's report compares this count with the `outcomes.json`
/// of a shard that finished.
#[must_use]
pub fn tested(mutants: &[Mutant], shard: &[usize]) -> usize {
    let own: BTreeSet<usize> = shard.iter().copied().collect();
    assert_eq!(own.len(), shard.len(), "a shard names each mutant once");
    let files: BTreeSet<&str> =
        shard.iter().filter_map(|&i| mutants.get(i)).map(|mutant| mutant.file.as_str()).collect();
    let extra = mutants
        .iter()
        .enumerate()
        .filter(|(i, mutant)| {
            mutant.unfiltered && !own.contains(i) && files.contains(mutant.file.as_str())
        })
        .count();
    shard.len() + extra
}

#[cfg(test)]
mod tests {
    use super::{Limits, Plan, arguments, exact, select, tested};
    use crate::mutants::key::{Key, Mutant};
    use crate::mutants::store::{Entry, Outcome, Store};

    /// The listing of `count` mutants, in `a.rs` and `b.rs`, keyed 0 to `count - 1`.
    fn listing(count: u64) -> Vec<Mutant> {
        (0..count)
            .map(|i| Mutant {
                name: format!("{}.rs:{i}:1: replace", if i < 3 { "a" } else { "b" }),
                file: format!("{}.rs", if i < 3 { "a" } else { "b" }),
                key: Key::numbered(i),
                unfiltered: false,
            })
            .collect()
    }

    /// A store with the keys `keys`, each tested on the night given with it.
    fn stored(keys: &[(u64, u32)]) -> Store {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        keys.iter()
            .map(|&(key, night)| {
                let entry = Entry {
                    outcome: Outcome::Caught,
                    night,
                    commit: commit.to_owned(),
                    name: String::from("n"),
                };
                (Key::numbered(key), entry)
            })
            .collect()
    }

    /// Limits of `nights` nights and `shards_max` shards of `per_shard` mutants, on night 10.
    fn limits(nights: u32, per_shard: u32, shards_max: u32) -> Limits {
        Limits { nights, per_shard, shards_max, tonight: 10 }
    }

    // Goal: with an empty store every mutant is new, and the shards split them evenly.
    #[test]
    fn a_cold_store_tests_the_new_mutants_first_up_to_the_capacity() {
        let plan = select(&listing(10), &Store::new(), limits(7, 4, 2));
        let expected = Plan {
            shards: vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]],
            new: 10,
            new_tested: 8,
            revalidated: 0,
        };
        assert_eq!(plan, expected);
        let even = select(&listing(5), &Store::new(), limits(7, 4, 2));
        assert_eq!(even.shards, [vec![0, 1, 2], vec![3, 4]], "near-equal shards");
    }

    // Goal: with no outcome overdue, the oldest seventh of the stored outcomes is tested again
    // after the new mutants.
    #[test]
    fn the_oldest_seventh_of_the_known_outcomes_is_tested_again() {
        let store = stored(&[(0, 9), (1, 5), (2, 6), (3, 5), (4, 8), (5, 7), (6, 6), (7, 9)]);
        let plan = select(&listing(10), &store, limits(7, 10, 1));
        // Night 10, 7 nights: none is overdue (night 3 or older). 8 known: ceil(8 / 7) = 2,
        // the two oldest, keys 1 and 3 from night 5.
        let expected =
            Plan { shards: vec![vec![1, 3, 8, 9]], new: 2, new_tested: 2, revalidated: 2 };
        assert_eq!(plan, expected);
        let nightly = select(&listing(10), &store, limits(1, 10, 1));
        assert_eq!(nightly.revalidated, 8, "with one night, every known outcome every night");
    }

    // Goal: overdue outcomes come before the new mutants and are all due, so a night that fell
    // behind is made up; an outcome dated in the future counts as overdue.
    #[test]
    fn overdue_outcomes_come_first_and_all_of_them() {
        let store = stored(&[(0, 1), (1, 4), (2, 3), (3, 9)]);
        let plan = select(&listing(6), &store, limits(7, 2, 2));
        // Overdue (night 3 or older): keys 0 and 2 by age, more than ceil(4 / 7) = 1.
        let expected =
            Plan { shards: vec![vec![0, 2], vec![4, 5]], new: 2, new_tested: 2, revalidated: 2 };
        assert_eq!(plan, expected);
        let future = select(&listing(1), &stored(&[(0, 50)]), limits(7, 1, 1));
        assert_eq!((future.shards, future.revalidated), (vec![vec![0]], 1), "night 50 is wrong");
    }

    // Goal: night after night, a cold store fills in five nights; from then on every outcome is
    // tested again within `nights` nights, and a night tests no more than it must.
    #[test]
    fn nights_in_a_row_keep_every_outcome_within_the_bound() {
        let mutants = listing(100);
        let mut store = Store::new();
        let limits = |tonight| Limits { nights: 7, per_shard: 5, shards_max: 4, tonight };
        for tonight in 1..=60 {
            let plan = select(&mutants, &store, limits(tonight));
            assert!(plan.shards.iter().flatten().count() <= 20, "night {tonight} over capacity");
            for &index in plan.shards.iter().flatten() {
                let mutant = mutants.get(index).expect("an index of the listing");
                let entry = stored(&[(0, tonight)]).into_values().next().expect("one entry");
                let _old = store.insert(mutant.key, entry);
            }
            if tonight < 5 {
                assert!(store.len() < mutants.len(), "night {tonight}: 20 a night fill 100 in 5");
                continue;
            }
            assert_eq!(store.len(), mutants.len(), "night {tonight}: the store is full");
            let oldest = store.values().map(|entry| entry.night).min().expect("a full store");
            assert!(tonight - oldest < 7, "night {tonight}: an outcome from night {oldest}");
            if tonight > 30 {
                assert_eq!(plan.new, 0, "nothing new in a steady state");
                assert_eq!(plan.revalidated, 15, "night {tonight}: ceil(100 / 7) once caught up");
            }
        }
    }

    // Goal: the capacity cuts revalidation first, then new mutants, never past the limit.
    #[test]
    fn a_full_night_keeps_to_its_capacity() {
        let store = stored(&[(0, 9), (1, 9)]);
        let plan = select(&listing(6), &store, limits(7, 2, 2));
        let expected =
            Plan { shards: vec![vec![2, 3], vec![4, 5]], new: 4, new_tested: 4, revalidated: 0 };
        assert_eq!(plan, expected);
        let room = select(&listing(6), &store, limits(7, 5, 1));
        assert_eq!(room.shards, [vec![0, 2, 3, 4, 5]], "one revalidation fits, the oldest");
        let short = select(&listing(6), &Store::new(), limits(7, 2, 1));
        assert_eq!(short.shards, [vec![0, 1]], "new mutants beyond the capacity wait");
        assert_eq!((short.new, short.new_tested), (6, 2), "two of six new mutants fit");
    }

    // Goal: nothing to test gives no shard at all.
    #[test]
    fn an_empty_listing_has_no_shards() {
        let plan = select(&[], &Store::new(), limits(7, 250, 4));
        assert_eq!(plan, Plan { shards: Vec::new(), new: 0, new_tested: 0, revalidated: 0 });
    }

    // Goal: the pattern escapes every special character of the regex syntax.
    #[test]
    fn a_name_becomes_an_anchored_literal_pattern() {
        let name = r"a.rs:1: <impl F for X>::f -> R<(), E> with Ok(())";
        let expected = r"^a\.rs:1: <impl F for X>::f \-> R<\(\), E> with Ok\(\(\)\)$";
        assert_eq!(exact(name), expected);
        assert_eq!(exact(r"| x[0] {} ^$#&-~\"), r"^\| x\[0\] \{\} \^\$\#\&\-\~\\$");
        assert_eq!(exact("plain"), "^plain$");
    }

    // Goal: a shard's arguments name each file once, then each mutant, and refuse glob paths.
    #[test]
    fn a_shard_names_its_files_and_its_mutants() {
        let mutants = listing(5);
        let text = arguments(&mutants, &[1, 3, 4]).expect("plain paths");
        let expected = "--file=a.rs\n--file=b.rs\n--re=^a\\.rs:1:1: replace$\n\
                        --re=^b\\.rs:3:1: replace$\n--re=^b\\.rs:4:1: replace$\n";
        assert_eq!(text, expected);
        let mut globbed = listing(1);
        if let Some(first) = globbed.first_mut() {
            first.file = String::from("src/*.rs");
        }
        assert!(arguments(&globbed, &[0]).is_err(), "a glob in a path is refused");
    }

    // Goal: a shard's count is its own mutants and the unfiltered ones of its files that it does
    // not plan; an unfiltered mutant in another file, or one it plans, is not counted twice.
    #[test]
    fn a_shard_counts_the_unfiltered_mutants_of_its_files() {
        let mut mutants = listing(6);
        for i in [1, 2, 4] {
            if let Some(mutant) = mutants.get_mut(i) {
                mutant.unfiltered = true;
            }
        }
        // Shard [0, 1] covers a.rs: its own 0 and 1, and 2, unfiltered in a.rs.
        assert_eq!(tested(&mutants, &[0, 1]), 3);
        // Shard [3] covers b.rs: its own 3, and 4, unfiltered in b.rs.
        assert_eq!(tested(&mutants, &[3]), 2);
        assert_eq!(tested(&listing(6), &[0, 3]), 2, "nothing unfiltered, the shard alone");
    }
}
