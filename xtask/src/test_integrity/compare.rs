//! The comparison of the base's tests with the head's: what needs the `changes-tests` label,
//! which in the repository's own tools [`super::findings`] then turns into notes
//! (ADR-20261222-1326).
//!
//! - a test of the base that the head lacks, removed or renamed;
//! - an assertion of the base's tests that the head's tests of the same package, by the nearest
//!   manifest with `[package]` in each tree, hold fewer times, normalised to its macro's name and
//!   its condition arguments' tokens, without the message, among the tests that run under the same
//!   conditions or a subset of them: gates on every route and on the test, `ignore`s and
//!   `should_panic`s, and whether its body catches panics. A moved assertion passes, a removed or
//!   changed one does not, and additions are free (ADR-20261217-1031);
//! - a float literal of the base's test missing from the head's (changed or removed), but one in
//!   the condition arguments of an assertion that moved to another test, where the head's test
//!   holds no assertion that the base's lacks (ADR-20261217-1031), and a changed or removed
//!   constant whose name holds `TOLERANCE` or `THRESHOLD` as a word between underscores, wherever
//!   it stands in the name;
//! - an `ignore` or `should_panic` whose predicate a test of the base did not have (the bare
//!   attribute's predicate is empty; ADR-20261202-1021, points 1 and 3). A new test may carry
//!   either, except the Miri skip (ADR-20261205-1811);
//! - a weakened `should_panic` (ADR-20261202-2046): for a predicate under which the test has a
//!   `should_panic` in both trees, the head's `expected` must equal or contain the base's; one the
//!   check cannot read as a string counts unless its tokens are unchanged, and so does a predicate
//!   under which either tree has more than one. A `should_panic` removed from a test whose head
//!   body names `catch_unwind` or an identifier beginning with `spawn` counts too;
//! - a gate of test code that the base does not have at the same place, but one on a new test's own
//!   attributes, such as `#[cfg(target_os = "linux")]` (ADR-20261217-1031), and each gate of the
//!   modules around a test that is new (ADR-20261202-1021, point 4), except a gate of the new
//!   test's own file, such as `#![cfg(unix)]`, that the base has at the same place (one whose file
//!   holds the same inner attributes' predicates) over tests: the file is in a Cargo `tests/`
//!   directory, the `tests/` of the package nearest above it on the base (by its manifest with
//!   `[package]`), or it held a test on the base (ADR-20261206-1321);
//! - a gate that the base holds and that now stands around a test both have on every route of
//!   module declarations down to its file, of its file, of a module around it or of the files and
//!   module declarations above it, where on the base some route lacked it: a gate or a module
//!   declaration moved onto the test, such as `mod common;` moved into a file under
//!   `#![cfg(unix)]`, or the last ungated `mod common;` removed (ADR-20261202-1021, point 4). A
//!   declaration counts as a route to each file that it may stand in, in either form that the check
//!   cannot tell apart, so a declaration that only seems to reach the file without the gate hides
//!   the change. A file that may be a crate root has no route of its own, since the check cannot
//!   tell a crate root from another file: a gated declaration that newly reaches a crate root, such
//!   as `mod a;` in a `tests/unix.rs` under `#![cfg(unix)]` beside `tests/a.rs`, reports the root's
//!   kept tests though Cargo still builds them ungated (when in doubt, it counts).
//!
//! Removing a predicate, an `ignore` or a `should_panic` otherwise, and changing only the
//! reason of `ignore = ".."`, is never a finding.

use std::collections::{BTreeMap, BTreeSet};

use super::model::{Expected, Model, ShouldPanic, Spot, Test, names};
use super::walk::is_manifest;
use super::{Finding, Lift};

/// The findings in `head` against `base`, all of which the label lifts; `packages` are the
/// base's package directories ([`packages`]), and `head_packages` the head's.
pub(crate) fn compare(
    base: &Model,
    head: &Model,
    packages: &BTreeSet<String>,
    head_packages: &BTreeSet<String>,
) -> Vec<Finding> {
    let (mut found, moved_floats) = removed_assertions(base, head, packages, head_packages);
    for (identity, before) in &base.tests {
        match head.tests.get(identity) {
            None => found.push(finding(
                &before.spot,
                format!(
                    "the test `{identity}` is gone from the head: removing or renaming a test \
                     needs the `changes-tests` label (ADR-0033, point 7)"
                ),
            )),
            Some(after) => {
                let moved = moved_floats_of(&moved_floats, identity, before, after);
                found.extend(kept_test(identity, before, after, moved));
                found.extend(moved_gates(identity, before, after, &base.gates));
            }
        }
    }
    let tested: BTreeSet<&str> = base.tests.values().map(|test| test.spot.path.as_str()).collect();
    for (identity, after) in &head.tests {
        if !base.tests.contains_key(identity) {
            found.extend(new_test(identity, after));
            found.extend(untested_file_gates(base, &tested, packages, after));
        }
    }
    for (identity, before) in &base.constants {
        let current = head.constants.get(identity);
        if current.is_none_or(|constant| constant.value != before.value) {
            let spot = current.map_or(&before.spot, |constant| &constant.spot);
            found.push(finding(
                spot,
                format!(
                    "the constant `{identity}` was `{}` and changed or is gone: a tolerance or \
                     threshold changes only with the `changes-tests` label (ADR-0033, point 7)",
                    before.value
                ),
            ));
        }
    }
    let new_own: BTreeSet<&(String, String)> = head
        .tests
        .iter()
        .filter(|(identity, _)| !base.tests.contains_key(*identity))
        .flat_map(|(_, test)| &test.own_gates)
        .collect();
    for (gate, spot) in &head.gates {
        if !base.gates.contains_key(gate) && !new_own.contains(gate) {
            let (_, predicate) = gate;
            found.push(finding(spot, gained(predicate)));
        }
    }
    assert!(found.iter().all(|finding| finding.lift == Lift::Label), "the label lifts these");
    found
}

/// The conditions under which a test runs ([`conditions`]).
struct Runs<'model> {
    /// The predicates of its gates, its `ignore`s, and whether its body catches panics, as text.
    plain: BTreeSet<String>,
    /// Its `should_panic` attributes.
    panics: &'model [ShouldPanic],
}

impl Runs<'_> {
    /// True if a test under these conditions runs under those of `base` or fewer: its plain
    /// conditions are among `base`'s, and each of its `should_panic`s has one of `base` under
    /// the same predicate whose `expected` it does not weaken ([`is_weakened`]), so that adding
    /// `expected` or lengthening it keeps the test's assertions (ADR-20261202-2046, point 2).
    fn within(&self, base: &Runs<'_>) -> bool {
        let panics = self.panics.iter().all(|head| {
            base.panics.iter().any(|before| {
                before.predicate == head.predicate && !is_weakened(&before.expected, &head.expected)
            })
        });
        self.plain.is_subset(&base.plain) && panics
    }

    /// How many conditions there are.
    fn count(&self) -> usize {
        self.plain.len() + self.panics.len()
    }

    /// The conditions as text, for a message.
    fn text(&self) -> String {
        let mut parts: Vec<String> = self.plain.iter().cloned().collect();
        for ShouldPanic { predicate, expected } in self.panics {
            parts.push(format!("should_panic under [{predicate}] expecting {expected:?}"));
        }
        assert_eq!(parts.len(), self.count(), "one part per condition");
        parts.join("; ")
    }
}

/// One assertion of a tree's tests: the identity of the test that holds it, the conditions
/// under which that test runs ([`conditions`]), and the assertion's float literals.
struct Held<'model> {
    /// The test's identity.
    identity: &'model str,
    /// The test's conditions.
    runs: Runs<'model>,
    /// The float literals of the assertion's condition arguments.
    floats: &'model [String],
}

/// Each assertion of `model`'s tests, by the package that holds its test, by directory
/// ([`package_of`]), and the assertion, normalised: once per time a test holds it, with that
/// test; `packages` are the tree's package directories.
fn assertions_by_package<'model>(
    model: &'model Model,
    packages: &BTreeSet<String>,
) -> BTreeMap<(String, &'model str), Vec<Held<'model>>> {
    let mut keyed: BTreeMap<(String, &str), Vec<Held<'_>>> = BTreeMap::new();
    for (identity, test) in &model.tests {
        let package = package_of(&test.spot.path, packages).unwrap_or("").to_owned();
        for assertion in &test.assertions {
            let (runs, floats) = (conditions(test), assertion.floats.as_slice());
            let held = Held { identity: identity.as_str(), runs, floats };
            keyed.entry((package.clone(), assertion.text.as_str())).or_default().push(held);
        }
    }
    assert!(keyed.values().all(|holders| !holders.is_empty()), "a key has a holder");
    keyed
}

/// The conditions under which `test` runs: the predicates of the gates that stand around it on
/// every route and of its own attributes, its `ignore` and `should_panic` attributes, and
/// whether its body names a way to catch a panic. An assertion of the base counts as kept only
/// in a test of the head that runs under the base test's conditions or fewer ([`Runs::within`]),
/// so that moving one into an ignored, gated or `should_panic` test, which a new test may be,
/// removes it, while removing a skip from a test never does (ADR-20261217-1031).
fn conditions(test: &Test) -> Runs<'_> {
    let mut plain: BTreeSet<String> = BTreeSet::new();
    let gates = test.required_gates.iter().chain(&test.own_gates);
    plain.extend(gates.map(|(_, predicate)| format!("cfg({predicate})")));
    plain.extend(test.ignores.iter().map(|predicate| format!("ignore under [{predicate}]")));
    if test.catches_panics {
        let _: bool = plain.insert("catches panics".to_owned());
    }
    assert!(plain.iter().all(|condition| !condition.is_empty()), "a condition says something");
    Runs { plain, panics: &test.should_panics }
}

/// What [`unmatched`] finds among a base's assertions of one package and text.
struct Matched<'base> {
    /// Those that no head assertion matches.
    missing: Vec<&'base Held<'base>>,
    /// Those that a head assertion of another test matches: moved.
    moved: Vec<&'base Held<'base>>,
}

/// The base's assertions among `base`, of one package and text, that no assertion among `head`,
/// of the same package and text, matches, and those that one of another test matches. Each head
/// assertion matches at most one, of a test that runs under the base test's conditions or fewer.
/// A base assertion first takes one of its own test, if the head keeps it there; the rest take,
/// in order of fewer conditions first, the match with the most conditions. That greedy order may
/// miss a matching that exists, when copies of one assertion move between tests under different
/// conditions; then it reports one, as "when in doubt, it counts" asks.
fn unmatched<'base>(base: &'base [Held<'base>], head: &[Held<'_>]) -> Matched<'base> {
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    let mut left = Vec::new();
    for held in base {
        let own = head.iter().enumerate().position(|(index, other)| {
            !taken.contains(&index)
                && other.identity == held.identity
                && other.runs.within(&held.runs)
        });
        match own {
            Some(index) => {
                let _: bool = taken.insert(index);
            }
            None => left.push(held),
        }
    }
    left.sort_by_key(|held| held.runs.count());
    let mut found = Matched { missing: Vec::new(), moved: Vec::new() };
    for held in left {
        let best = head
            .iter()
            .enumerate()
            .filter(|(index, other)| !taken.contains(index) && other.runs.within(&held.runs))
            .max_by_key(|(_, other)| other.runs.count());
        match best {
            Some((index, other)) => {
                let _: bool = taken.insert(index);
                if other.identity != held.identity {
                    found.moved.push(held);
                }
            }
            None => found.missing.push(held),
        }
    }
    assert_eq!(taken.len() + found.missing.len(), base.len(), "each matched or missing");
    found
}

/// The findings for the assertions of `base`'s tests that `head`'s tests of the same package do
/// not hold as often under the same conditions or fewer ([`unmatched`]): one per missing
/// assertion, at the test of the base that held it, by the head's spot of that test where it is
/// kept. A moved assertion passes; one that is removed or changed, or moved to another package
/// or into a test that runs under other conditions, does not; an added one is free
/// (ADR-20261217-1031). Also returns, by the identity of each base test, the float literals of
/// its assertions that moved to another test, which [`kept_test`] does not look for in it where
/// the head's test gained no assertion ([`moved_floats_of`]; ADR-20261217-1031).
/// `packages` and `head_packages` are the package directories of the two trees.
fn removed_assertions(
    base: &Model,
    head: &Model,
    packages: &BTreeSet<String>,
    head_packages: &BTreeSet<String>,
) -> (Vec<Finding>, BTreeMap<String, Vec<String>>) {
    let after = assertions_by_package(head, head_packages);
    let mut found = Vec::new();
    let mut moved_floats: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let before = assertions_by_package(base, packages);
    for ((package, assertion), holders) in &before {
        let kept = after.get(&(package.clone(), *assertion)).map_or(&[][..], Vec::as_slice);
        let matched = unmatched(holders, kept);
        for held in matched.moved {
            moved_floats
                .entry(held.identity.to_owned())
                .or_default()
                .extend(held.floats.iter().cloned());
        }
        for held in matched.missing {
            let holder = head.tests.get(held.identity).or_else(|| base.tests.get(held.identity));
            let test = holder.expect("a holder is a test of the base");
            let place = if package.is_empty() {
                "outside any package".to_owned()
            } else {
                format!("of `{package}`")
            };
            let runs = held.runs.text();
            let under = if runs.is_empty() { String::new() } else { format!(" ({runs})") };
            found.push(finding(
                &test.spot,
                format!(
                    "the assertion `{assertion}` of the test `{}` is missing from the head: none \
                     is left in the tests {place} that run under the same conditions{under} or \
                     fewer; a moved assertion passes, but removing or changing one needs the \
                     `changes-tests` label (ADR-0033, point 7; ADR-20261217-1031)",
                    held.identity
                ),
            ));
        }
    }
    for floats in moved_floats.values_mut() {
        floats.sort();
    }
    (found, moved_floats)
}

/// The float literals of the assertions of the test `identity` that moved to another test,
/// among `moved_floats` ([`removed_assertions`]), which [`kept_test`] does not look for in the
/// test: none if the head's test, `after`, holds an assertion that the base's, `before`, holds
/// fewer times, so that an assertion replaced in place, such as `err() < 1e-12` loosened to
/// `err() < 1e-6` while a copy of the old one stands in another test, is no move and its old
/// float still counts (ADR-20261217-1031).
fn moved_floats_of<'moved>(
    moved_floats: &'moved BTreeMap<String, Vec<String>>,
    identity: &str,
    before: &Test,
    after: &Test,
) -> &'moved [String] {
    let texts = |test: &Test| -> Vec<String> {
        let mut found: Vec<String> = test.assertions.iter().map(|one| one.text.clone()).collect();
        found.sort();
        found
    };
    let gained = !contains_all(&texts(before), &texts(after));
    let moved = moved_floats.get(identity).map_or(&[][..], Vec::as_slice);
    assert!(moved.is_sorted(), "the moved floats are sorted, as contains_all needs");
    if gained { &[] } else { moved }
}

/// The message for a gained gate with `predicate`.
fn gained(predicate: &str) -> String {
    format!(
        "test code gains the gate `{predicate}`, or a gate moved to a new place: a skip under a \
         `cfg` predicate needs the `changes-tests` label (ADR-20261202-1021, point 4)"
    )
}

/// A finding at `spot` that the label lifts.
fn finding(spot: &Spot, message: String) -> Finding {
    Finding::new(&spot.path, spot.line, message, Lift::Label)
}

/// The findings for the test `identity`, new in the head as `after`: its Miri skip and the gates
/// of the modules around it other than its file's own. Its bare `ignore` and `should_panic` need
/// no label (ADR-20261205-1811); `compare` reports the `cfg` predicates of its other ones as
/// gates, and its file's own gates where the base lacks them at the same place, and
/// [`untested_file_gates`] where the base holds them but had no test in a file outside a Cargo
/// `tests/` directory (ADR-20261206-1321).
fn new_test(identity: &str, after: &Test) -> Vec<Finding> {
    let mut found = Vec::new();
    for predicate in after.ignores.iter().filter(|predicate| names(predicate, "miri")) {
        found.push(finding(&after.spot, added("ignore", identity, predicate)));
    }
    for (_, predicate) in &after.enclosing_gates {
        found.push(finding(&after.spot, gained(predicate)));
    }
    assert!(found.len() >= after.enclosing_gates.len(), "a finding per gate around the test");
    found
}

/// The findings for the file gates of `after`, a new test, that `base` holds in a file outside
/// a Cargo `tests/` directory of `packages` ([`in_cargo_tests`]) where the base had no test;
/// `tested` holds the files of the base's tests. The base may hold such a gate without any test
/// under it in the file: for example where a module declaration in test code may reach the
/// file, by one of the two forms that the check cannot tell apart, where its own predicate
/// requires `test`, where it lies below some other directory named `tests`, such as one inside
/// `src/` or `benches/`, or where a file it declares held a
/// test ([`super::model`]'s inherited gates). So only a test that stood in the file shows that
/// its gate covered one. A file gate that `base` lacks is `compare`'s to report.
fn untested_file_gates(
    base: &Model,
    tested: &BTreeSet<&str>,
    packages: &BTreeSet<String>,
    after: &Test,
) -> Vec<Finding> {
    let path = after.spot.path.as_str();
    if in_cargo_tests(path, packages) || tested.contains(path) {
        return Vec::new();
    }
    let held: Vec<&(String, String)> =
        after.file_gates.iter().filter(|gate| base.gates.contains_key(*gate)).collect();
    assert!(
        held.iter().all(|(place, _)| place.starts_with(&format!("{path}::"))),
        "a file gate's place starts with its file"
    );
    held.iter()
        .map(|(_, predicate)| {
            let message = format!(
                "a new test under the file gate `{predicate}`, in a file outside a Cargo \
                 `tests/` directory that held no test on the base: only a file gate that gated \
                 tests there exempts a new test, so this needs the `changes-tests` label \
                 (ADR-20261206-1321)"
            );
            finding(&after.spot, message)
        })
        .collect()
}

/// The directories of the packages among `manifests`, each a manifest's path and text: those
/// whose manifest has a `[package]` table, on a line of its own. A virtual manifest, with only
/// `[workspace]`, such as the root's, is no package: Cargo builds no test from its `tests/`.
/// Each directory is relative to the root, the root itself as the empty path; these are the
/// packages whose `tests/` directory [`in_cargo_tests`] accepts.
pub(crate) fn packages(manifests: &[(String, String)]) -> BTreeSet<String> {
    let declared = manifests.iter().filter(|(path, text)| {
        is_manifest(path) && text.lines().any(|line| line.trim() == "[package]")
    });
    let found: BTreeSet<String> = declared
        .map(|(path, _)| path.rsplit_once('/').map_or("", |(directory, _)| directory).to_owned())
        .collect();
    assert!(
        found.iter().all(|directory| !directory.starts_with('/') && !directory.ends_with('/')),
        "a package directory is relative, without a trailing slash"
    );
    found
}

/// True for a file in a Cargo `tests/` directory: one whose nearest package above it, among
/// `packages`, holds it below `tests/`, such as `crates/a/tests/x.rs` or
/// `crates/a/tests/common/mod.rs` beside a `crates/a/Cargo.toml` with `[package]`. Not
/// `crates/a/src/tests/x.rs`, `crates/a/benches/tests/x.rs`, `tests/src/lib.rs` of a package
/// named `tests`, or `tests/x.rs` below a root manifest with only `[workspace]`, which Cargo does
/// not build as tests. Narrower than `walk::is_under_tests`, which matches a `tests` directory at
/// any depth.
fn in_cargo_tests(path: &str, packages: &BTreeSet<String>) -> bool {
    assert!(!path.is_empty(), "a file has a path");
    let Some(package) = package_of(path, packages) else {
        return false;
    };
    let below_package = if package.is_empty() {
        Some(path)
    } else {
        path.strip_prefix(package).and_then(|rest| rest.strip_prefix('/'))
    };
    assert!(below_package.is_some(), "a file stands below its package");
    below_package.is_some_and(|rest| rest.starts_with("tests/"))
}

/// The directory of the package nearest above the file `path` among `packages`, the root as
/// the empty path, or `None` if no package holds it.
fn package_of<'path>(path: &'path str, packages: &BTreeSet<String>) -> Option<&'path str> {
    assert!(!path.is_empty(), "a file has a path");
    let mut ancestor = path;
    for _ in 0..=path.matches('/').count() {
        ancestor = ancestor.rsplit_once('/').map_or("", |(parent, _)| parent);
        if packages.contains(ancestor) {
            return Some(ancestor);
        }
        if ancestor.is_empty() {
            return None;
        }
    }
    panic!("a path of n separators has n + 1 directories above its file, the root included");
}

/// The message for an `attribute` that the test `identity` gains under `predicate`.
fn added(attribute: &str, identity: &str, predicate: &str) -> String {
    let form = if predicate.is_empty() {
        format!("`#[{attribute}]`")
    } else {
        format!("`{attribute}` under `cfg_attr({predicate})`")
    };
    format!(
        "the test `{identity}` gains {form}: an added or re-gated `{attribute}` needs the \
         `changes-tests` label (ADR-0033, point 7; ADR-20261202-1021, points 1 and 3)"
    )
}

/// The findings for the test `identity`, which is `before` in the base and `after` in the head.
fn kept_test(identity: &str, before: &Test, after: &Test, moved: &[String]) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut held: Vec<String> = after.floats.iter().chain(moved).cloned().collect();
    held.sort();
    assert!(contains_all(&before.floats, moved), "a moved float stood in the base's test");
    if !contains_all(&held, &before.floats) {
        found.push(finding(
            &after.spot,
            format!(
                "a float literal of the test `{identity}` changed or is gone: that needs the \
                 `changes-tests` label (ADR-0033, point 7)"
            ),
        ));
    }
    for predicate in after.ignores.difference(&before.ignores) {
        found.push(finding(&after.spot, added("ignore", identity, predicate)));
    }
    for message in should_panic_changes(identity, before, after) {
        found.push(finding(&after.spot, message));
    }
    found
}

/// The findings for the gates around the test `identity`, which is `before` in the base and
/// `after` in the head: each gate that stands around `after` on every route of module
/// declarations ([`Test::required_gates`]: its file's own, those of the modules inside its file,
/// and those
/// that every route of module declarations down to its file carries), but did not around
/// `before` on some route, though `held`, the base's gates, holds it. Such a gate moved onto the
/// test: `mod common;` moves from an ungated `tests/a.rs` into a `tests/unix.rs` under
/// `#![cfg(unix)]`, or the ungated `tests/a.rs` drops its `mod common;` while the gated
/// `tests/unix.rs` keeps one, and the tests of `tests/common/mod.rs` become Unix-only
/// (ADR-20261202-1021, point 4). A gate that `held` lacks is `compare`'s to report as gained,
/// once for all the tests under it.
fn moved_gates(
    identity: &str,
    before: &Test,
    after: &Test,
    held: &BTreeMap<(String, String), Spot>,
) -> Vec<Finding> {
    assert_eq!(before.spot.path, after.spot.path, "a kept test stands in the same file");
    assert!(
        after.file_gates.iter().all(|gate| after.required_gates.contains(gate)),
        "a test's own file gates stand around it on every route"
    );
    let moved = after.required_gates.difference(&before.required_gates);
    moved
        .filter(|gate| held.contains_key(*gate))
        .map(|(_, predicate)| {
            let message = format!(
                "the test `{identity}` now stands under the gate `{predicate}`, which did not \
                 stand around it on every route of module declarations on the base: a gate moved \
                 onto it, or a module declaration that reached it without the gate moved or is \
                 gone, and a skip under a `cfg` predicate needs the `changes-tests` label \
                 (ADR-20261202-1021, point 4)"
            );
            finding(&after.spot, message)
        })
        .collect()
}

/// True if `outer` holds each of `inner`'s items at least as often; both are sorted.
fn contains_all(outer: &[String], inner: &[String]) -> bool {
    let mut rest = outer.iter();
    inner.iter().all(|wanted| rest.by_ref().any(|item| item == wanted))
}

/// The `should_panic` attributes of `test` by predicate.
fn by_predicate(test: &Test) -> BTreeMap<&str, Vec<&Expected>> {
    let mut grouped: BTreeMap<&str, Vec<&Expected>> = BTreeMap::new();
    for ShouldPanic { predicate, expected } in &test.should_panics {
        grouped.entry(predicate.as_str()).or_default().push(expected);
    }
    grouped
}

/// The messages for the `should_panic` changes of the test `identity` from `before` to `after`.
fn should_panic_changes(identity: &str, before: &Test, after: &Test) -> Vec<String> {
    let (base, head) = (by_predicate(before), by_predicate(after));
    let weakened = |predicate: &str| {
        format!(
            "the test `{identity}` weakens its `should_panic` under `{predicate}`: its `expected` \
             no longer contains the base's, cannot be read or paired, or its panic is now caught \
             in the body; that needs the `changes-tests` label (ADR-20261202-2046)"
        )
    };
    let mut found = Vec::new();
    for (predicate, after_panics) in &head {
        match base.get(predicate) {
            None => found.push(added("should_panic", identity, predicate)),
            Some(before_panics) => {
                let paired = matches!((before_panics.as_slice(), after_panics.as_slice()),
                    ([one], [other]) if !is_weakened(one, other));
                if !paired {
                    found.push(weakened(predicate));
                }
            }
        }
    }
    let removed = base.keys().any(|predicate| !head.contains_key(predicate));
    if removed && after.catches_panics {
        found.push(weakened("a removed `should_panic`"));
    }
    found
}

/// True if `after` lets through a panic that `before` rejected, or the check cannot tell.
fn is_weakened(before: &Expected, after: &Expected) -> bool {
    match (before, after) {
        (Expected::Absent, _) => false,
        (Expected::Text(old), Expected::Text(new)) => !new.contains(old.as_str()),
        (Expected::Unread(old), Expected::Unread(new)) => old != new,
        (Expected::Text(_) | Expected::Unread(_), _) => true,
    }
}
