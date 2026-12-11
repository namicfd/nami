//! The comparison of the base's tests with the head's: what needs the `changes-tests` label.
//!
//! - a test of the base that the head lacks, removed or renamed;
//! - fewer assertion macros in a test that both have;
//! - a float literal of the base's test missing from the head's (changed or removed), and a changed
//!   or removed constant whose name holds `TOLERANCE` or `THRESHOLD` as a word between underscores,
//!   wherever it stands in the name;
//! - an `ignore` or `should_panic` whose predicate a test of the base did not have (the bare
//!   attribute's predicate is empty; ADR-20261202-1021, points 1 and 3). A new test may carry
//!   either, except the Miri skip (ADR-20261205-1811);
//! - a weakened `should_panic` (ADR-20261202-2046): for a predicate under which the test has a
//!   `should_panic` in both trees, the head's `expected` must equal or contain the base's; one the
//!   check cannot read as a string counts unless its tokens are unchanged, and so does a predicate
//!   under which either tree has more than one. A `should_panic` removed from a test whose head
//!   body names `catch_unwind` or an identifier beginning with `spawn` counts too;
//! - a gate of test code that the base does not have at the same place, and each gate of the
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
/// base's package directories ([`packages`]).
pub(crate) fn compare(base: &Model, head: &Model, packages: &BTreeSet<String>) -> Vec<Finding> {
    let mut found = Vec::new();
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
                found.extend(kept_test(identity, before, after));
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
    for ((place, predicate), spot) in &head.gates {
        if !base.gates.contains_key(&(place.clone(), predicate.clone())) {
            found.push(finding(spot, gained(predicate)));
        }
    }
    assert!(found.iter().all(|finding| finding.lift == Lift::Label), "the label lifts these");
    found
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
    let mut ancestor = path;
    for _ in 0..=path.matches('/').count() {
        ancestor = ancestor.rsplit_once('/').map_or("", |(parent, _)| parent);
        if packages.contains(ancestor) {
            let below_package = if ancestor.is_empty() {
                Some(path)
            } else {
                path.strip_prefix(ancestor).and_then(|rest| rest.strip_prefix('/'))
            };
            return below_package.is_some_and(|rest| rest.starts_with("tests/"));
        }
        if ancestor.is_empty() {
            return false;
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
fn kept_test(identity: &str, before: &Test, after: &Test) -> Vec<Finding> {
    let mut found = Vec::new();
    if after.assertions < before.assertions {
        found.push(finding(
            &after.spot,
            format!(
                "the test `{identity}` invokes {} assertion macros, {} in the base: removing an \
                 assertion needs the `changes-tests` label (ADR-0033, point 7)",
                after.assertions, before.assertions
            ),
        ));
    }
    if !contains_all(&after.floats, &before.floats) {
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
