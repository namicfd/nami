//! The acceptance tests of `test-integrity` (ADR-0033, point 7; ADR-20261202-1021;
//! ADR-20261202-2046), each case named as the plan's `test-integrity` section lists it.

use std::os::unix::fs::symlink;
use std::path::Path;
use std::{fs, slice};

use super::compare::{compare, packages};
use super::model::model;
use super::walk::{is_manifest, is_rust};
use super::{Finding, Label, Lift, findings, label_of, passes};
use crate::issue::github::{Comment, Edits, GitHub, Issue, LabelEvent, Timestamp};
use crate::issue::trust::Trust;
use crate::task::claims;
use crate::tidy::scratch::Scratch;

/// The file that the comparison cases put their code in.
const PATH: &str = "crates/a/src/lib.rs";

/// The findings for one file whose text is `base` in the base and `head` in the head.
fn compared(base: &str, head: &str) -> Vec<Finding> {
    compared_trees(&[(PATH, base)], &[(PATH, head)])
}

/// The findings for the files `head`, each a path and a text, against the files `base`. The
/// manifests of each tree are a package manifest for `crates/a`, which most cases' paths stand
/// in, and each manifest among its files; only the Rust files go into the models.
fn compared_trees(base: &[(&str, &str)], head: &[(&str, &str)]) -> Vec<Finding> {
    let owned = |files: &[(&str, &str)], wanted: fn(&str) -> bool| -> Vec<(String, String)> {
        let kept = files.iter().filter(|(path, _)| wanted(path));
        kept.map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect()
    };
    let package = ("crates/a/Cargo.toml".to_owned(), "[package]\nname = \"a\"\n".to_owned());
    let mut manifests = owned(base, |path| path.ends_with("Cargo.toml"));
    manifests.push(package.clone());
    let mut head_manifests = owned(head, |path| path.ends_with("Cargo.toml"));
    head_manifests.push(package);
    let before = model(&owned(base, is_rust));
    let after = model(&owned(head, is_rust));
    compare(&before, &after, &packages(&manifests), &packages(&head_manifests))
}

/// A label that does not lift the check.
fn absent() -> Label {
    Label::Absent("not added".to_owned())
}

/// Fails unless the change from `base` to `head` fails without the label and passes with a code
/// owner's.
fn needs_label(case: &str, base: &str, head: &str) {
    needs_label_in(case, &[(PATH, base)], &[(PATH, head)]);
}

/// Fails unless the change from the files `base` to the files `head` fails without the label
/// and passes with a code owner's.
fn needs_label_in(case: &str, base: &[(&str, &str)], head: &[(&str, &str)]) {
    let found = compared_trees(base, head);
    assert!(!passes(&found, &absent()), "{case}: fails without the label");
    assert!(passes(&found, &Label::ByOwner), "{case}: passes with a code owner's: {found:#?}");
}

/// Fails unless the change from `base` to `head` passes without the label.
fn passes_alone(case: &str, base: &str, head: &str) {
    let found = compared(base, head);
    assert!(passes(&found, &absent()), "{case}: passes without the label: {found:#?}");
    assert!(found.is_empty(), "{case}: no finding");
}

/// A test module holding `body`, the items of a test module.
fn tests(body: &str) -> String {
    format!("#[cfg(test)]\nmod tests {{\n{body}\n}}\n")
}

// Goal: a test of the base that the head lacks, removed or renamed, and a file under `tests/`
// that the head lacks need the label; a removed assertion does too.
#[test]
fn removed_test_fails() {
    let two = tests("#[test]\nfn a() { assert!(x()); }\n#[test]\nfn b() {}");
    needs_label("a removed test", &two, &tests("#[test]\nfn a() { assert!(x()); }"));
    needs_label(
        "a renamed test",
        &two,
        &tests("#[test]\nfn c() { assert!(x()); }\n#[test]\nfn b() {}"),
    );
    needs_label("a removed assertion", &two, &tests("#[test]\nfn a() {}\n#[test]\nfn b() {}"));
    passes_alone(
        "an added assertion",
        &two,
        &tests("#[test]\nfn a() { assert!(x()); assert!(y()); }\n#[test]\nfn b() {}"),
    );
    let scratch = Scratch::new("test-integrity-removed-file");
    scratch.write("crates/a/src/lib.rs", "");
    let base_paths = ["crates/a/src/lib.rs".to_owned(), "crates/a/tests/data.txt".to_owned()];
    let found =
        findings(scratch.root(), &base_paths, &[], &[]).expect("the scratch tree is readable");
    assert!(!passes(&found, &absent()), "a removed file under `tests/` fails");
    assert!(passes(&found, &Label::ByOwner), "and the label lifts it: {found:#?}");
}

// Goal: a changed float literal in a test, and a changed or removed tolerance or threshold
// constant anywhere, need the label, whatever the place of `TOLERANCE` or `THRESHOLD` among
// the name's words; an added float literal, and a name that only contains such a word, do not.
#[test]
fn weakened_tolerance_fails() {
    let base = tests("#[test]\nfn a() { assert!(f() < 1e-12); }");
    needs_label("a loosened literal", &base, &tests("#[test]\nfn a() { assert!(f() < 1e-10); }"));
    passes_alone("the same value", &base, &tests("#[test]\nfn a() { assert!(f() < 1.0e-12); }"));
    passes_alone(
        "an added literal",
        &base,
        &tests("#[test]\nfn a() { assert!(f() < 1e-12); assert!(g() < 0.5); }"),
    );
    let constant = "pub const MASS_TOLERANCE: f64 = 1e-12;\n";
    needs_label("a loosened tolerance", constant, "pub const MASS_TOLERANCE: f64 = 1e-9;\n");
    needs_label("a removed threshold", "const CFL_THRESHOLD: f64 = 0.5;\n", "");
    let relative = "pub const PRESSURE_TOLERANCE_RELATIVE: f64 = 1e-12;\n";
    let loosened = "pub const PRESSURE_TOLERANCE_RELATIVE: f64 = 1e-6;\n";
    needs_label("a tolerance named qualifier last", relative, loosened);
    needs_label(
        "a bare tolerance",
        "const TOLERANCE: f64 = 1e-12;\n",
        "const TOLERANCE: f64 = 1.0;\n",
    );
    passes_alone(
        "a word that only contains it",
        "const INTOLERANCE: u32 = 1;\n",
        "const INTOLERANCE: u32 = 2;\n",
    );
    passes_alone("another constant", "const STEPS: u32 = 1;\n", "const STEPS: u32 = 2;\n");
}

/// The pull request numbered 7 as GitHub would return it, with `labels`.
fn pull_request(labels: &[&str]) -> Issue {
    Issue {
        number: 7,
        title: "a".to_owned(),
        author: "nami-agent[bot]".to_owned(),
        is_open: true,
        is_pull_request: true,
        labels: labels.iter().map(|label| (*label).to_owned()).collect(),
        body: String::new(),
    }
}

/// What an actor does to `changes-tests`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Adds it.
    Add,
    /// Removes it.
    Remove,
}

/// `actor` making `change` to `changes-tests`.
fn event(actor: &str, change: Change) -> LabelEvent {
    let created_at = Timestamp::parse("2026-12-05T12:00:00Z").expect("a valid timestamp");
    let added = change == Change::Add;
    LabelEvent { label: super::LABEL.to_owned(), actor: actor.to_owned(), added, created_at }
}

// Goal: the label lifts the check only while it is on and a code owner added it last, by the
// trust rule of `issue::trust`; the bot's or another user's addition does not count.
#[test]
fn label_by_a_code_owner_lifts_the_check() {
    let trust = Trust::from_codeowners("* @owner\n");
    let fake = |labels: &[&str], events: Vec<LabelEvent>| FakeGitHub {
        issue: pull_request(labels),
        events,
    };
    let by_owner = fake(&[super::LABEL], vec![event("owner", Change::Add)]);
    assert_eq!(label_of(&by_owner, 7, &trust), Ok(Label::ByOwner), "a code owner's addition");
    let by_bot = fake(
        &[super::LABEL],
        vec![event("owner", Change::Add), event("nami-agent[bot]", Change::Add)],
    );
    assert!(matches!(label_of(&by_bot, 7, &trust), Ok(Label::Absent(_))), "the bot's, last");
    let by_other = fake(&[super::LABEL], vec![event("someone", Change::Add)]);
    assert!(matches!(label_of(&by_other, 7, &trust), Ok(Label::Absent(_))), "another user's");
    let removed = fake(&[], vec![event("owner", Change::Add), event("owner", Change::Remove)]);
    assert!(matches!(label_of(&removed, 7, &trust), Ok(Label::Absent(_))), "a removed label");
    let found = compared(&tests("#[test]\nfn a() {}"), "");
    assert!(passes(&found, &Label::ByOwner), "the owner's label lifts a removed test");
    let never = vec![Finding::new("a.rs", 1, "x".to_owned(), Lift::Never)];
    assert!(!passes(&never, &Label::ByOwner), "and never a finding no label lifts");
    let report = super::report(&found, &absent());
    assert!(report.contains("changes-tests"), "the report says how to ask for the label");
    assert!(report.ends_with(crate::WAY_OUT), "and ends with the way out: {report}");
}

// Goal: an added `#[cfg_attr(miri, ignore = "..")]` and a `should_panic` in a nested
// `cfg_attr` need the label; a changed reason and a removed Miri skip do not
// (ADR-20261202-1021, points 1 and 3).
#[test]
fn added_configuration_attribute_ignore_needs_the_label() {
    let plain = tests("#[test]\nfn a() {}");
    let skipped = tests("#[test]\n#[cfg_attr(miri, ignore = \"too slow\")]\nfn a() {}");
    needs_label("an added Miri skip", &plain, &skipped);
    let nested = tests(
        "#[test]\n#[cfg_attr(test, cfg_attr(feature = \"slow\", should_panic(expected = \"x\")))]\n\
         fn a() {}",
    );
    needs_label("a nested should_panic", &plain, &nested);
    let reworded = tests("#[test]\n#[cfg_attr(miri, ignore = \"far too slow\")]\nfn a() {}");
    passes_alone("a changed reason", &skipped, &reworded);
    passes_alone("a removed Miri skip", &skipped, &plain);
}

// Goal: a new test may carry a bare `should_panic` or `ignore` without the label, and a
// `cfg_attr` with another predicate, a gate on the new test itself (ADR-20261217-1031), while
// adding either to a kept test still needs it, and so does a new test's Miri skip
// (ADR-20261205-1811).
#[test]
fn new_tests_may_carry_should_panic() {
    let one = tests("#[test]\nfn a() {}");
    let with = |attribute: &str| {
        tests(&format!("#[test]\nfn a() {{}}\n#[test]\n{attribute}\nfn b() {{}}"))
    };
    let expected = "#[should_panic(expected = \"time step must be positive\")]";
    passes_alone("a new should_panic test", &one, &with(expected));
    passes_alone("a new ignored test", &one, &with("#[ignore = \"slow\"]"));
    needs_label("a new Miri skip", &one, &with("#[cfg_attr(miri, ignore = \"too slow\")]"));
    let kept = |attribute: &str| tests(&format!("#[test]\n{attribute}\nfn a() {{}}"));
    needs_label("a should_panic added to a kept test", &one, &kept(expected));
    needs_label("an ignore added to a kept test", &one, &kept("#[ignore = \"slow\"]"));
    let slow = "#[cfg_attr(feature = \"slow\", ignore)]";
    passes_alone("a new test gated by `feature = \"slow\"`", &one, &with(slow));
}

// Goal: an `ignore` whose predicate changes, to a wider one or to the bare attribute, needs the
// label (ADR-20261202-1021, point 3).
#[test]
fn changed_ignore_predicate_needs_the_label() {
    let gated = tests("#[test]\n#[cfg_attr(feature = \"slow\", ignore)]\nfn a() {}");
    let wider = tests("#[test]\n#[cfg_attr(any(feature = \"slow\", test), ignore)]\nfn a() {}");
    needs_label("a wider predicate", &gated, &wider);
    needs_label("a bare ignore", &gated, &tests("#[test]\n#[ignore = \"slow\"]\nfn a() {}"));
    passes_alone("a removed ignore", &gated, &tests("#[test]\nfn a() {}"));
}

/// GitHub holding one pull request, number 7, and its label events.
struct FakeGitHub {
    /// The pull request.
    issue: Issue,
    /// Its label events, oldest first.
    events: Vec<LabelEvent>,
}

impl GitHub for FakeGitHub {
    fn issue(&self, number: u32) -> Result<Issue, String> {
        assert_eq!(number, 7, "only the pull request numbered 7 is asked for");
        Ok(self.issue.clone())
    }

    fn open_issues(&self) -> Result<Vec<Issue>, String> {
        Err("not used".to_owned())
    }

    fn comments(&self, _number: u32) -> Result<Vec<Comment>, String> {
        Err("not used".to_owned())
    }

    fn label_events(&self, number: u32) -> Result<Vec<LabelEvent>, String> {
        assert_eq!(number, 7, "only the pull request numbered 7 is asked for");
        Ok(self.events.clone())
    }

    fn edits(&self, _read: &Issue, _comments: &[Comment]) -> Result<Edits, String> {
        Err("not used".to_owned())
    }

    fn create(&self, _title: &str, _body: &str, _labels: &[&str]) -> Result<u32, String> {
        Err("not used".to_owned())
    }

    fn comment(&self, _number: u32, _body: &str) -> Result<Comment, String> {
        Err("not used".to_owned())
    }

    fn remove_label(&self, _number: u32, _label: &str) -> Result<(), String> {
        Err("not used".to_owned())
    }

    fn repository_labels(&self) -> Result<Vec<String>, String> {
        Err("not used".to_owned())
    }

    fn is_queued(&self, _number: u32) -> Result<bool, String> {
        Err("not used".to_owned())
    }

    fn head_is_here(&self, _number: u32) -> Result<bool, String> {
        Err("not used".to_owned())
    }
}

/// A test `a` whose body is `body`, in a test module.
fn test_with(body: &str) -> String {
    tests(&format!("#[test]\nfn a() {{\n{body}\n}}"))
}

// Goal: a gate that test code gains needs the label: on a test and on its module, as `cfg!` in
// a test, around a new test, moved between tests, between assertions, kept at its index over a
// replaced assertion, added to the second of two identical ones and moved between them; a new
// test in an unchanged
// `#[cfg(test)]` module, an unchanged gate and a removed one do not (ADR-20261202-1021, point 4).
#[test]
fn gained_configuration_predicate_needs_the_label() {
    let slow = "#[cfg(not(feature = \"slow\"))]";
    let plain = tests("#[test]\nfn a() {}\n#[test]\nfn b() {}");
    needs_label(
        "on a test",
        &plain,
        &tests(&format!("#[test]\n{slow}\nfn a() {{}}\n#[test]\nfn b() {{}}")),
    );
    let module = format!(
        "#[cfg(test)]\n{slow}\nmod tests {{\n#[test]\nfn a() {{}}\n#[test]\nfn b() {{}}\n}}\n"
    );
    needs_label("on its module", &plain, &module);
    let returns = test_with("if cfg!(feature = \"slow\") { return; }\nassert!(x());");
    needs_label("`cfg!` in a test", &test_with("assert!(x());"), &returns);
    let gated = |tests: &str| format!("#[cfg(test)]\n{slow}\nmod tests {{\n{tests}\n}}\n");
    needs_label(
        "a new test under a gate",
        &gated("#[test]\nfn a() {}"),
        &gated("#[test]\nfn a() {}\n#[test]\nfn b() {}"),
    );
    let moved = tests(&format!("#[test]\nfn a() {{}}\n#[test]\n{slow}\nfn b() {{}}"));
    needs_label(
        "moved to another test",
        &tests(&format!("#[test]\n{slow}\nfn a() {{}}\n#[test]\nfn b() {{}}")),
        &moved,
    );
    let two = |first: &str, second: &str| {
        test_with(&format!("{first}assert!(x());\n{second}assert!(y());"))
    };
    let gate = format!("{slow}\n");
    needs_label("moved to another assertion", &two(&gate, ""), &two("", &gate));
    let replaced = test_with(&format!("{gate}assert!(z());\nassert!(y());"));
    needs_label("kept over a replaced assertion", &two(&gate, ""), &replaced);
    let same = |first: &str, second: &str| {
        test_with(&format!("{first}assert!(x());\n{second}assert!(x());"))
    };
    needs_label("added to the second of two identical ones", &same("", ""), &same("", &gate));
    needs_label("moved between two identical assertions", &same(&gate, ""), &same("", &gate));
    let unchanged = tests("#[test]\nfn a() {}");
    passes_alone(
        "a new test in `#[cfg(test)]`",
        &unchanged,
        &tests("#[test]\nfn a() {}\n#[test]\nfn c() {}"),
    );
    passes_alone("an unchanged gate", &two(&gate, ""), &two(&gate, ""));
    passes_alone("a removed gate", &two(&gate, ""), &two("", ""));
}

// Goal: a gate that test code gains beyond its test functions needs the label: on the file, on
// the declaration of a module whose file holds tests, also one file further down, on a helper in
// a file that `#[cfg(test)] mod tests;` reaches, and inside a method or a trait's default method
// in a test module; and a new test under an out-of-line module that is gated already. A gate on
// the declaration of a module without tests does not, nor does an item gate in a crate whose
// `cfg_attr(not(test), ..)` is no test code (ADR-20261202-1021, point 4).
#[test]
fn gates_beyond_test_functions_need_the_label() {
    let slow = "#[cfg(not(feature = \"slow\"))]";
    let plain = tests("#[test]\nfn a() {}");
    needs_label("on the file", &plain, &format!("#![cfg(not(feature = \"slow\"))]\n{plain}"));
    let tested = ("crates/a/src/io.rs", plain.as_str());
    let gated_io = format!("{slow}\npub mod io;\n");
    needs_label_in(
        "on a module's declaration",
        &[(PATH, "pub mod io;\n"), tested],
        &[(PATH, &gated_io), tested],
    );
    let util = ("crates/a/src/util.rs", "pub fn f() {}\n");
    let gated_util = format!("{slow}\npub mod util;\n");
    let found = compared_trees(&[(PATH, "pub mod util;\n"), util], &[(PATH, &gated_util), util]);
    assert!(found.is_empty(), "a module without tests: {found:#?}");
    let declared = (PATH, "#[cfg(test)]\nmod tests;\n");
    let file = "crates/a/src/tests.rs";
    let helper =
        |gate: &str| format!("{gate}\nfn helper() {{}}\n#[test]\nfn a() {{ helper(); }}\n");
    let (before, after) = (helper(""), helper(slow));
    needs_label_in(
        "on a helper in a test file",
        &[declared, (file, &before)],
        &[declared, (file, &after)],
    );
    let method = |gate: &str| {
        tests(&format!("struct H;\nimpl H {{\nfn check(&self) {{\n{gate}\nassert!(x());\n}}\n}}"))
    };
    needs_label("inside a method", &method(""), &method(slow));
    let review = ("crates/a/src/review.rs", "#[cfg(test)]\nmod tests;\n");
    let below = ("crates/a/src/review/tests.rs", "#[test]\nfn a() {}\n");
    let gated_review = format!("{slow}\npub mod review;\n");
    needs_label_in(
        "on a module's declaration, one file further down",
        &[(PATH, "pub mod review;\n"), review, below],
        &[(PATH, &gated_review), review, below],
    );
    let declaration = (PATH, gated_io.as_str());
    let with_new = tests("#[test]\nfn a() {}\n#[test]\nfn b() {}");
    needs_label_in(
        "a new test under a gated out-of-line module",
        &[declaration, ("crates/a/src/io.rs", &plain)],
        &[declaration, ("crates/a/src/io.rs", &with_new)],
    );
    let library = "#![cfg_attr(not(test), no_std)]\npub fn f() {}\n";
    let with_gate = format!("{library}#[cfg(feature = \"std\")]\npub fn g() {{}}\n");
    passes_alone("an item gate where `not(test)` is no test code", library, &with_gate);
    let default = |gate: &str| {
        tests(&format!("trait T {{\nfn check(&self) {{\n{gate}\nassert!(x());\n}}\n}}"))
    };
    needs_label("inside a trait's default method", &default(""), &default(slow));
}

// Goal: a new test in a file whose own gate, such as `#![cfg(unix)]`, is unchanged on the base
// passes where the file is under `tests/` (its first test included) or held a test on the base;
// a gate added to a file, changed, or one of two removed, a new file with a gate, an existing
// test moved under a gate, the gate of a crate source without a test on the base, and a file
// gate added beside an inline `mod file` with the same gate still need the label
// (ADR-20261206-1321).
#[test]
fn new_tests_under_an_unchanged_file_gate() {
    let unix = "crates/a/tests/unix.rs";
    let gated = |gate: &str, names: &[&str]| {
        let tests: Vec<String> =
            names.iter().map(|name| format!("#[test]\nfn {name}() {{}}\n")).collect();
        format!("{gate}\n{}", tests.concat())
    };
    let (one, two) = (gated("#![cfg(unix)]", &["a"]), gated("#![cfg(unix)]", &["a", "b"]));
    let under_tests = compared_trees(&[(unix, &one)], &[(unix, &two)]);
    assert!(under_tests.is_empty(), "a new test under `tests/`: {under_tests:#?}");
    let source = |names: &[&str]| format!("#![cfg(unix)]\n{}", tests(&gated("", names)));
    passes_alone("a new test in a crate's sources", &source(&["a"]), &source(&["a", "b"]));
    let empty = gated("#![cfg(unix)]", &[]);
    let first_under_tests = compared_trees(&[(unix, &empty)], &[(unix, &one)]);
    assert!(first_under_tests.is_empty(), "a first test under `tests/`: {first_under_tests:#?}");
    let plain = gated("", &["a"]);
    needs_label_in("an added gate", &[(unix, &plain)], &[(unix, &two)]);
    let linux = gated("#![cfg(target_os = \"linux\")]", &["a", "b"]);
    needs_label_in("a changed gate", &[(unix, &one)], &[(unix, &linux)]);
    let both = gated("#![cfg(unix)]\n#![cfg(not(feature = \"slow\"))]", &["a"]);
    needs_label_in("one of two gates removed", &[(unix, &both)], &[(unix, &two)]);
    needs_label_in("a new file with a gate", &[], &[(unix, &one)]);
    let other = "crates/a/tests/other.rs";
    let only_b = gated("#![cfg(unix)]", &["b"]);
    let moved_from = [(other, plain.as_str()), (unix, only_b.as_str())];
    let moved_to = [(other, ""), (unix, two.as_str())];
    needs_label_in("an existing test moved under a gate", &moved_from, &moved_to);
    let untested = "#![cfg(unix)]\npub fn f() {}\n";
    let tested = format!("{untested}{}", tests(&plain));
    let first = compared_trees(&[(PATH, untested)], &[(PATH, &tested)]);
    assert!(!passes(&first, &absent()), "a crate source without test code: {first:#?}");
    let inline = format!("#[cfg(unix)]\nmod file {{\n{}}}\n", gated("", &["a"]));
    let lifted = format!("#![cfg(unix)]\n{inline}{}", gated("", &["b"]));
    needs_label_in(
        "a gate added beside an inline `mod file`",
        &[(unix, &inline)],
        &[(unix, &lifted)],
    );
}

// Goal: a new test still needs the label under a file gate other than an unchanged one of its own
// file that gated tests on the base: the first test in a crate source that `#[cfg(test)] mod x;`
// reaches, and in `src/bar.rs` named by `#[cfg(test)] mod bar;` in `src/foo.rs` (with or without
// `src/foo/bar.rs` present); in a new file whose gate and a test stand in another file on the
// base; and under the file gate of the file that declares its module, which reaches it as an
// enclosing gate (ADR-20261206-1321).
#[test]
fn new_tests_under_other_file_gates_need_the_label() {
    let gated = "#![cfg(unix)]\npub fn f() {}\n";
    let with_test = format!("{gated}#[test]\nfn a() {{}}\n");
    let (declared_x, reached) = ((PATH, "#[cfg(test)]\nmod x;\n"), "crates/a/src/x.rs");
    needs_label_in(
        "the first test in `mod x;`'s file",
        &[declared_x, (reached, gated)],
        &[declared_x, (reached, &with_test)],
    );
    let declaring = ("crates/a/src/foo.rs", "#[cfg(test)]\nmod bar;\n");
    let real = ("crates/a/src/foo/bar.rs", "#[test]\nfn b() {}\n");
    let ordinary = "crates/a/src/bar.rs";
    needs_label_in(
        "a crate source that a declaration in test code may reach",
        &[declaring, (ordinary, gated)],
        &[declaring, (ordinary, &with_test)],
    );
    needs_label_in(
        "the same, beside the other form",
        &[declaring, real, (ordinary, gated)],
        &[declaring, real, (ordinary, &with_test)],
    );
    let unix = "crates/a/tests/unix.rs";
    let new_file = "crates/a/tests/linux.rs";
    let base = [(unix, with_test.as_str())];
    let head = [(unix, with_test.as_str()), (new_file, with_test.as_str())];
    needs_label_in("a new file whose gate stands in another file", &base, &head);
    let root = (PATH, "#![cfg(unix)]\npub mod io;\n");
    let declared = "crates/a/src/io.rs";
    let (one, two) = (tests("#[test]\nfn a() {}"), tests("#[test]\nfn a() {}\n#[test]\nfn b() {}"));
    needs_label_in(
        "under the declaring file's gate",
        &[root, (declared, &one)],
        &[root, (declared, &two)],
    );
}

/// Fails unless `found` is one finding, at `path`, whose message starts with `message`.
fn one_finding(case: &str, found: &[Finding], path: &str, message: &str) {
    let [only] = found else {
        panic!("{case}: one finding: {found:#?}");
    };
    assert_eq!(only.path, path, "{case}: the finding's file");
    assert!(only.message.starts_with(message), "{case}: the finding's message: {only:#?}");
}

/// `tests/unix.rs` of the module-declaration cases, under `#![cfg(unix)]`, without `mod common;`.
const UNIX: &str = "#![cfg(unix)]\n#[test]\nfn only_unix() {}\n";

/// `tests/unix.rs` of the module-declaration cases, declaring `mod common;`.
const UNIX_DECLARING: &str = "#![cfg(unix)]\n#[test]\nfn only_unix() {}\nmod common;\n";

/// The files of the module-declaration cases: `tests/a.rs` as `plain`, `tests/unix.rs` as
/// `unix`, [`UNIX`] or [`UNIX_DECLARING`], and `tests/common/mod.rs` with one test.
fn routes(plain: &'static str, unix: &'static str) -> [(&'static str, &'static str); 3] {
    assert!(plain.is_empty() || plain.contains("mod common;"), "`a.rs` declares or is empty");
    assert!(unix.starts_with("#![cfg(unix)]"), "`unix.rs` is gated");
    [
        ("crates/a/tests/a.rs", plain),
        ("crates/a/tests/unix.rs", unix),
        ("crates/a/tests/common/mod.rs", "#[test]\nfn shared() {}\n"),
    ]
}

// Goal: a kept test that now stands under a gate the base holds elsewhere, on every route of
// module declarations down to it, needs the label: `mod common;` moved from an ungated
// `tests/a.rs` into a `tests/unix.rs` under `#![cfg(unix)]`, and the ungated `mod common;`
// removed while the gated one stays. A gate new to the base is reported once, at the gate
// (ADR-20261202-1021, point 4).
#[test]
fn kept_tests_under_a_moved_gate_need_the_label() {
    let (common, shared) = ("crates/a/tests/common/mod.rs", "the test `crates/a/tests/common/");
    let moved = format!("{shared}mod.rs::shared` now stands under the gate `unix`");
    let (base, head) = (routes("mod common;\n", UNIX), routes("", UNIX_DECLARING));
    needs_label_in("`mod common;` moved under a file gate", &base, &head);
    one_finding("moved", &compared_trees(&base, &head), common, &moved);
    let both = routes("mod common;\n", UNIX_DECLARING);
    needs_label_in("the ungated `mod common;` removed", &both, &head);
    one_finding("removed", &compared_trees(&both, &head), common, &moved);
    let gated_declaration = routes("#[cfg(unix)]\nmod common;\n", UNIX);
    one_finding(
        "a gate new to the base",
        &compared_trees(&base, &gated_declaration),
        "crates/a/tests/a.rs",
        "test code gains the gate `unix`",
    );
}

// Goal: kept tests pass where some route of module declarations down to them still lacks the
// gate, or their gates are unchanged: one of two ungated `mod common;` removed, a gated one added
// beside an ungated one, and a new test beside them under an unchanged file gate
// (ADR-20261202-1021, point 4).
#[test]
fn kept_tests_under_unchanged_gates_pass() {
    let other = ("crates/a/tests/b.rs", "mod common;\n");
    let [plain, unix, common] = routes("mod common;\n", UNIX);
    let [_, gated_unix, _] = routes("", UNIX_DECLARING);
    let one_of_two = compared_trees(&[plain, other, common], &[(plain.0, ""), other, common]);
    assert!(one_of_two.is_empty(), "one of two ungated routes removed: {one_of_two:#?}");
    let added = compared_trees(&[plain, unix, common], &[plain, gated_unix, common]);
    assert!(added.is_empty(), "a gated route added beside an ungated one: {added:#?}");
    let grown = format!("{}#[test]\nfn also_unix() {{}}\n", gated_unix.1);
    let unchanged = compared_trees(
        &[(plain.0, ""), gated_unix, common],
        &[(plain.0, ""), (gated_unix.0, &grown), common],
    );
    assert!(unchanged.is_empty(), "kept tests under unchanged gates: {unchanged:#?}");
}

// Goal: only a Cargo `tests/` directory, the one beside a package's manifest on the base,
// exempts the first test under an unchanged file gate: one in a `tests` directory inside `src/`
// or below `benches/`, in the sources of a package named `tests`, below a root manifest with only
// `[workspace]`, or with no manifest above it still needs the label (ADR-20261206-1321).
#[test]
fn first_tests_outside_cargo_tests_need_the_label() {
    let gated = "#![cfg(unix)]\npub fn f() {}\n";
    let with_test = format!("{gated}#[test]\nfn a() {{}}\n");
    let first = |case: &str, path: &str, manifests: &[(&str, &str)]| {
        let mut base = manifests.to_vec();
        base.push((path, gated));
        let mut head = manifests.to_vec();
        head.push((path, &with_test));
        needs_label_in(case, &base, &head);
    };
    first("a `tests` directory inside `src/`", "crates/a/src/tests/x.rs", &[]);
    first("a `tests` directory below `benches/`", "crates/a/benches/tests/x.rs", &[]);
    let named = ("tests/Cargo.toml", "[package]\nname = \"tests\"\n");
    first("the sources of a package named `tests`", "tests/src/lib.rs", &[named]);
    let workspace = ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
    first("below a root manifest with only `[workspace]`", "tests/x.rs", &[workspace]);
    first("with no manifest above it", "crates/new/tests/x.rs", &[]);
    let found =
        compared_trees(&[(("crates/a/tests/x.rs"), gated)], &[("crates/a/tests/x.rs", &with_test)]);
    assert!(found.is_empty(), "the first test in a package's `tests/`: {found:#?}");
}

// Goal: a `cfg!` that test code gains in an item's tokens needs the label: in a constant's or a
// static's value, an impl's constant and an item macro in a test module (ADR-20261202-1021,
// point 4).
#[test]
fn gates_in_items_need_the_label() {
    let skip = "cfg!(not(feature = \"slow\"))";
    let with_test = |item: &str| tests(&format!("{item}\n#[test]\nfn a() {{}}"));
    for (case, base, head) in [
        (
            "a constant's value",
            "const SKIP: bool = false;".to_owned(),
            format!("const SKIP: bool = {skip};"),
        ),
        (
            "a static's value",
            "static SKIP: bool = false;".to_owned(),
            format!("static SKIP: bool = {skip};"),
        ),
        (
            "an impl's constant",
            "struct H;\nimpl H {\nconst SKIP: bool = false;\n}".to_owned(),
            format!("struct H;\nimpl H {{\nconst SKIP: bool = {skip};\n}}"),
        ),
        ("an item macro", "m! { false }".to_owned(), format!("m! {{ {skip} }}")),
    ] {
        needs_label(case, &with_test(&base), &with_test(&head));
    }
}

// Goal (ADR-20261205-1700, points 1 and 2): a `cfg_attr` that applies only attributes which
// neither remove an item nor skip a test gates nothing: under the crate roots'
// `#![cfg_attr(not(test), no_std)]`, a new test in an unchanged `#[cfg(test)] mod tests` passes,
// in the root and in a file below a `mod`, and so does a gained `cfg_attr(.., allow(..))`. One
// that applies `cfg`, or an attribute named by a path, still needs the label. A module gated
// `#[cfg(not(test))]` is no test code, so a gate gained in it without a test passes; but its
// predicate gates the tests it encloses, so a new test in it needs the label.
#[test]
fn harmless_configuration_attributes_are_no_gate() {
    let header = "#![cfg_attr(not(test), no_std)]\n";
    let one = tests("#[test]\nfn a() {}");
    let two = tests("#[test]\nfn a() {}\n#[test]\nfn b() {}");
    passes_alone("a new test in the root", &format!("{header}{one}"), &format!("{header}{two}"));
    let root = (PATH, "#![cfg_attr(not(test), no_std)]\npub mod io;\n");
    let below = "crates/a/src/io.rs";
    let found = compared_trees(&[root, (below, &one)], &[root, (below, &two)]);
    assert!(found.is_empty(), "a new test below a `mod`: {found:#?}");
    let lint = |gate: &str| tests(&format!("#[test]\n{gate}\nfn a() {{}}"));
    let allowed = "#[cfg_attr(feature = \"x\", allow(dead_code))]";
    passes_alone("a gained `allow`", &lint(""), &lint(allowed));
    let gated = "#[cfg_attr(feature = \"x\", cfg(feature = \"y\"))]";
    needs_label("a `cfg_attr` that applies `cfg`", &lint(""), &lint(gated));
    let tool = "#[cfg_attr(feature = \"x\", tool::allow)]";
    needs_label("an attribute named by a path", &lint(""), &lint(tool));
    let real =
        |gate: &str| format!("#[cfg(not(test))]\nmod real {{\n{gate}\npub fn f() {{}}\n}}\n");
    passes_alone("a gate in a `not(test)` module", &real(""), &real("#[cfg(feature = \"x\")]"));
    let enclosing = |body: &str| format!("#[cfg(not(test))]\nmod real {{\n{body}\n}}\n");
    needs_label(
        "a new test in a `not(test)` module",
        &enclosing("#[test]\nfn a() {}"),
        &enclosing("#[test]\nfn a() {}\n#[test]\nfn b() {}"),
    );
}

// Goal: what the check cannot decide counts as a gained gate: a predicate inside a macro whose
// tokens it cannot split, a gate whose position shifts because a statement was inserted above
// it, and a new or changed file that lexes but does not parse, which hides its tests from the
// model; the same file unchanged in the base does not (ADR-20261202-1021, point 4: when in
// doubt, it counts).
#[test]
fn undecidable_change_counts_as_gained() {
    let plain = test_with("assert!(x());");
    needs_label(
        "an unsplittable `cfg`",
        &plain,
        &test_with("skip_if!(cfg, feature = \"slow\");\nassert!(x());"),
    );
    let gate = "#[cfg(not(feature = \"slow\"))]\n";
    let base = test_with(&format!("{gate}assert!(x());"));
    needs_label("a shifted gate", &base, &test_with(&format!("let y = 1;\n{gate}assert!(x());")));
    let scratch = Scratch::new("test-integrity-unparsed");
    let (path, text) = ("crates/a/tests/new.rs", "#[test]\n#[ignore]\nfn a() {}\nfn fn() {}\n");
    scratch.write(path, text);
    let found = findings(scratch.root(), &[], &[], &[]).expect("the scratch tree is readable");
    assert!(!passes(&found, &absent()), "a new file that does not parse fails: {found:#?}");
    assert!(passes(&found, &Label::ByOwner), "and passes with the label: {found:#?}");
    let unchanged = [(path.to_owned(), text.to_owned())];
    let same = findings(scratch.root(), &[path.to_owned()], &unchanged, &[]).expect("readable");
    assert!(same.is_empty(), "the same file in the base: {same:#?}");
}

/// One tree for the Miri and path cases: its files (path and text), its symbolic links (path and
/// target), and whether it passes.
struct Case {
    /// What the case shows.
    name: &'static str,
    /// The files.
    files: &'static [(&'static str, &'static str)],
    /// The symbolic links.
    links: &'static [(&'static str, &'static str)],
}

/// A test file in `crates/` whose text is the constant's text.
const TEST_FILE: &str = "crates/a/src/lib.rs";

/// The cases that fail whatever the label, whether the base has them or not.
const FAILING: [Case; 26] = [
    Case {
        name: "not(miri) on a test",
        files: &[(TEST_FILE, "#[test]\n#[cfg(not(miri))]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "not(miri) on a module",
        files: &[(TEST_FILE, "#[cfg(all(test, not(miri)))]\nmod tests {\n#[test]\nfn a() {}\n}\n")],
        links: &[],
    },
    Case {
        name: "a gated return",
        files: &[(TEST_FILE, "#[test]\nfn a() {\n#[cfg(miri)]\nreturn;\n}\n")],
        links: &[],
    },
    Case {
        name: "cfg!(miri)",
        files: &[(TEST_FILE, "#[test]\nfn a() { if cfg!(miri) { return; } }\n")],
        links: &[],
    },
    Case {
        name: "cfg![miri] and cfg!{miri}",
        files: &[(TEST_FILE, "#[test]\nfn a() { assert!(!cfg![miri]); assert!(!cfg!{miri}); }\n")],
        links: &[],
    },
    Case {
        name: "test under not(miri)",
        files: &[(TEST_FILE, "#[cfg_attr(not(miri), test)]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "a nested cfg",
        files: &[(TEST_FILE, "#[test]\n#[cfg_attr(miri, cfg(any()))]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "any(miri, test)",
        files: &[(TEST_FILE, "#[test]\n#[cfg_attr(any(miri, test), ignore)]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "a skip without a reason",
        files: &[(TEST_FILE, "#[test]\n#[cfg_attr(miri, ignore)]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "helpers in and out of test code",
        files: &[(
            TEST_FILE,
            "mod tests {\nfn under_miri() -> bool { cfg!(miri) }\n#[test]\nfn a() {}\n}\n\
                #[cfg(any(test, miri))]\nmod b {}\nfn under_miri() -> bool { cfg!(miri) }\n",
        )],
        links: &[],
    },
    Case {
        name: "an unparsable macro",
        files: &[(TEST_FILE, "fn a() { m!(@ miri ###); }\n")],
        links: &[],
    },
    Case { name: "a raw miri", files: &[(TEST_FILE, "#[cfg(r#miri)]\nfn a() {}\n")], links: &[] },
    Case {
        name: "MIRI_SYSROOT",
        files: &[(TEST_FILE, "#[test]\nfn a() { let _ = std::env::var(\"MIRI_SYSROOT\"); }\n")],
        links: &[],
    },
    Case {
        name: "a doc comment",
        files: &[(TEST_FILE, "/// Slow under Miri.\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "a Cargo target table",
        files: &[("crates/a/Cargo.toml", "[target.'cfg(miri)'.dependencies]\nb = \"1\"\n")],
        links: &[],
    },
    Case {
        name: "Cargo config",
        files: &[
            (".cargo/config.toml", "[target.'cfg(miri)']\nrunner = \"x\"\n"),
            (".cargo/config", "[target.'cfg(miri)']\nrunner = \"x\"\n"),
        ],
        links: &[],
    },
    Case {
        name: "rustflags",
        files: &[(
            ".cargo/config.toml",
            "[build]\nrustflags = [\"--cfg\", \"miri\"]\n[target.x]\nrustflags = [\"--cfg=miri\"]\n\
                ",
        )],
        links: &[],
    },
    Case {
        name: "tests/docs and tests/target",
        files: &[
            ("crates/a/tests/docs/main.rs", "#[cfg(miri)]\nfn a() {}\n"),
            ("crates/a/tests/target/main.rs", "#[cfg(miri)]\nfn a() {}\n"),
        ],
        links: &[],
    },
    Case {
        name: "include and path",
        files: &[(
            TEST_FILE,
            "include!(\"x.rs\");\n#[path = \"x.rs\"]\nmod b;\n#[r#path = \"y.rs\"]\nmod c;\n\
                #[cfg_attr(test, path = \"x.txt\")]\nmod d;\n",
        )],
        links: &[],
    },
    Case {
        name: "targets that are not .rs",
        files: &[(
            "Cargo.toml",
            "[package]\nbuild = \"build.txt\"\n[[test]]\npath = \"tests/probe.txt\"\n[[bin]]\n\
                path = \"target/x.rs\"\n",
        )],
        links: &[],
    },
    Case {
        name: "dependency paths under target",
        files: &[(
            "Cargo.toml",
            "[dev-dependencies]\nhelper = { path = \"target/helper\" }\n[dev-dependencies.other]\n\
                path = \"target/other\"\n[workspace.dependencies]\n\
                third = { path = \"target/third\" }\n[patch.crates-io]\n\
                x = { path = \"target/x\" }\n[workspace]\nmembers = [\"target/m\"]\n",
        )],
        links: &[],
    },
    Case {
        name: "paths that leave the tree",
        files: &[(
            "crates/a/Cargo.toml",
            "[dependencies]\nb = { path = \"../../../outside\" }\nc = { path = \"/absolute\" }\n",
        )],
        links: &[],
    },
    Case { name: "a link in the tree", files: &[("a.rs", "")], links: &[("b.rs", "a.rs")] },
    Case { name: "a link named target", files: &[("x/a.rs", "")], links: &[("target", "x")] },
    Case {
        name: "a link at lints/target",
        files: &[("lints/a.rs", "")],
        links: &[("lints/target", "a.rs")],
    },
    Case { name: "a link at .git", files: &[("a.rs", "")], links: &[(".git", "a.rs")] },
];

/// The cases that pass, the base being the same tree.
const PASSING: [Case; 3] = [
    Case {
        name: "the allowed skip",
        files: &[(TEST_FILE, "#[test]\n#[cfg_attr(miri, ignore = \"too slow\")]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "a file under target that no path reaches",
        files: &[("target/x.rs", "#[cfg(miri)]\nfn a() {}\n")],
        links: &[],
    },
    Case {
        name: "a dependency path in the tree",
        files: &[("crates/a/Cargo.toml", "[dependencies]\nb = { path = \"../b\" }\n")],
        links: &[],
    },
];

/// The findings for the tree of `case`, in the scratch directory `name`, against a base that has
/// `base_files`.
fn case_findings(case: &Case, name: &str, base_files: &[(&str, &str)]) -> Vec<Finding> {
    let scratch = Scratch::new(name);
    for (path, text) in case.files {
        scratch.write(path, text);
    }
    for (path, target) in case.links {
        let link = scratch.root().join(path);
        fs::create_dir_all(link.parent().expect("a link has a parent")).expect("writable");
        symlink(target, &link).expect("a link can be made");
    }
    let paths: Vec<String> = base_files.iter().map(|(path, _)| (*path).to_owned()).collect();
    let rust: Vec<(String, String)> = base_files
        .iter()
        .filter(|(path, _)| is_rust(path))
        .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
        .collect();
    findings(scratch.root(), &paths, &rust, &[]).expect("the scratch tree is readable")
}

// Goal: every form the plan lists for Miri, `include!`, `path`, Cargo files and symbolic links
// fails with and without the label, whether the base has it or not, and the allowed skip, a
// file under the root's `target/` that no Cargo path reaches and a dependency path inside the
// tree pass (ADR-20261202-1021, points 2 and 6).
#[test]
fn miri_outside_the_allowed_attribute_fails() {
    for (number, case) in FAILING.iter().enumerate() {
        for (side, base_files) in [("new", &[][..]), ("same", case.files)] {
            let name = format!("test-integrity-case-{number}-{side}");
            let found = case_findings(case, &name, base_files);
            assert!(!passes(&found, &absent()), "{}: fails without the label", case.name);
            assert!(!passes(&found, &Label::ByOwner), "{}: and with it: {found:#?}", case.name);
        }
    }
    for (number, case) in PASSING.iter().enumerate() {
        let found = case_findings(case, &format!("test-integrity-pass-{number}"), case.files);
        assert!(found.is_empty(), "{}: passes: {found:#?}", case.name);
        assert!(passes(&found, &absent()), "{}: without the label", case.name);
    }
}

/// A test whose attributes are `attributes` and whose body is `body`.
fn panicking(attributes: &str, body: &str) -> String {
    tests(&format!("#[test]\n{attributes}\nfn a() {{\n{body}\n}}"))
}

// Goal: every weakening of `should_panic` that ADR-20261202-2046 lists needs the label, and
// every narrowing or respelling it lists passes without it.
#[test]
fn weakened_should_panic_expected_needs_the_label() {
    let positive = panicking("#[should_panic(expected = \"time step must be positive\")]", "f();");
    for weaker in [
        "#[should_panic]",
        "#[should_panic(expected = \"must be\")]",
        "#[should_panic(expected = \"\")]",
        "#[should_panic(expected = \"time step must be finite\")]",
    ] {
        needs_label(weaker, &positive, &panicking(weaker, "f();"));
    }
    needs_label(
        "the short form emptied",
        &panicking("#[should_panic = \"x\"]", ""),
        &panicking("#[should_panic]", ""),
    );
    let gated = |inner: &str| panicking(&format!("#[cfg_attr(feature = \"slow\", {inner})]"), "");
    needs_label(
        "under a predicate",
        &gated("should_panic(expected = \"x\")"),
        &gated("should_panic"),
    );
    let by_macro = |text: &str| panicking(&format!("#[should_panic(expected = {text})]"), "");
    needs_label("a changed macro", &by_macro("concat!(\"a\", \"b\")"), &by_macro("concat!(\"a\")"));
    let two = panicking("#[should_panic(expected = \"x\")]\n#[should_panic(expected = \"x\")]", "");
    needs_label(
        "two under one predicate",
        &panicking("#[should_panic(expected = \"x\")]", ""),
        &two,
    );
    let base = panicking("#[should_panic(expected = \"x\")]", "f();");
    for caught in CAUGHT {
        needs_label(caught, &base, &test_with(caught));
    }
    passes_alone("unchanged", &base, &base);
    passes_alone("an unchanged macro", &by_macro("concat!(\"a\")"), &by_macro("concat!(\"a\")"));
    passes_alone(
        "an added expected",
        &panicking("#[should_panic]", ""),
        &panicking("#[should_panic(expected = \"x\")]", ""),
    );
    let narrowed = panicking("#[should_panic(expected = \"time step must be positive\")]", "");
    passes_alone(
        "a longer string",
        &panicking("#[should_panic(expected = \"must be positive\")]", ""),
        &narrowed,
    );
    let short = panicking("#[should_panic = \"x\"]", "");
    passes_alone("the short form", &panicking("#[should_panic(expected = \"x\")]", ""), &short);
    passes_alone("a raw string", &short, &panicking("#[should_panic = r\"x\"]", ""));
    passes_alone("an escape", &short, &panicking("#[should_panic = \"\\x78\"]", ""));
    passes_alone("a removed should_panic", &base, &test_with("f();"));
}

/// Bodies that catch the panic themselves (ADR-20261202-2046, point 5).
const CAUGHT: [&str; 7] = [
    "assert!(std::panic::catch_unwind(|| f()).is_err());",
    "use std::panic::catch_unwind;\nassert!(catch_unwind(|| f()).is_err());",
    "assert!(std::panic::r#catch_unwind(|| f()).is_err());",
    "assert!(std::thread::scope(|scope| scope.spawn(|| f()).join().is_err()));",
    "assert!(std::thread::Builder::new().spawn(|| f()).unwrap().join().is_err());",
    "assert!(std::thread::Builder::new().r#spawn(|| f()).unwrap().join().is_err());",
    "std::thread::scope(|scope| {\n\
        let handle = std::thread::Builder::new().spawn_scoped(scope, || f());\n\
        assert!(handle.unwrap().join().is_err());\n});",
];

/// Runs git with `arguments` in `root`, and returns what it prints; fails if git fails.
fn git(root: &Path, arguments: &[&str]) -> String {
    let output = claims::git_command(root, arguments, &[]).output().expect("git runs");
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

// Goal: the base's Rust files are read through one `git cat-file --batch` without a deadlock
// when both the ids written to git and its answers are larger than a pipe's buffer. Git stops
// reading ids once its answers fill their pipe, after some 64 blobs of 1 KB, and the ids left
// over still exceed the buffer of the pipe they are written to.
#[test]
fn a_base_larger_than_a_pipe_is_read() {
    let scratch = Scratch::new("test-integrity-many-blobs");
    let names: Vec<String> = (0..2_000).map(|index| format!("f{index}.rs")).collect();
    let padding = "x".repeat(1_000);
    for (index, name) in names.iter().enumerate() {
        scratch.write(name, &format!("pub fn f{index}() {{}} // {padding}\n"));
    }
    let _: String = git(scratch.root(), &["init", "--quiet"]);
    let mut arguments = vec!["hash-object", "-w", "--"];
    arguments.extend(names.iter().map(String::as_str));
    let ids = git(scratch.root(), &arguments);
    let objects: Vec<&str> = ids.lines().collect();
    assert!(objects.len() * 41 > 65_536, "the ids alone are larger than a pipe's buffer");
    let texts = super::blob_texts(scratch.root(), &objects).expect("git answers for every blob");
    assert_eq!(texts.len(), names.len(), "one text per blob");
    let in_order = texts
        .iter()
        .enumerate()
        .all(|(index, text)| text.starts_with(&format!("pub fn f{index}()")));
    assert!(in_order, "each text is its own blob's, in order");
}

/// A new test with the allowed Miri skip on its second line: a gated test that needs the label,
/// and a `miri` that only a parse of the file exempts from the forbidden forms.
const GATED: &str = "#[test]\n#[cfg_attr(miri, ignore = \"too slow\")]\nfn a() {}\n";

/// A file of `items`, then a line with a type of 600 nested generic arguments, `V<V<…u8…>>`:
/// twice the depth at which `syn`'s parser overflows a test thread's 2 MiB stack.
fn too_deep_after(items: &str) -> String {
    format!("{items}type T = {}u8{};\n", "V<".repeat(600), ">".repeat(600))
}

/// A file whose first three lines are [`GATED`], and whose fourth line is too deep for `syn`.
fn too_deep() -> String {
    too_deep_after(GATED)
}

// Goal: a file nested too deep for `syn` is one that the check cannot parse, not a stack
// overflow that aborts it: the models leave it out, with the gated test in it, the forbidden
// forms are still found on its tokens, its Miri skip among them since no parse exempts it, and
// the change to it needs the label, with a message that names the depth.
#[test]
fn a_file_too_deep_for_syn_is_one_that_does_not_parse() {
    let deep = too_deep();
    assert!(!compared_trees(&[], &[(PATH, GATED)]).is_empty(), "the gated test alone is found");
    assert_eq!(compared_trees(&[], &[(PATH, &deep)]), compared_trees(&[], &[]), "left out");
    let forbidden = super::forbidden::rust_findings(PATH, &deep);
    let lines: Vec<u32> = forbidden.iter().map(|finding| finding.line).collect();
    assert_eq!(super::forbidden::rust_findings(PATH, GATED), [], "the parsed skip is exempt");
    assert_eq!(lines, [2], "the `miri` on the second line, which no parse exempts");
    let found = super::unparsed(&[], &[(PATH.to_owned(), deep)]);
    let [finding] = found.as_slice() else {
        panic!("one finding for the file, not {found:?}");
    };
    assert_eq!(finding.lift, Lift::Label, "the label lifts it");
    assert_eq!(finding.line, 4, "the line of the type");
    assert!(finding.message.contains("levels deep, more than the 512"), "{}", finding.message);
}

/// The one finding of `found`, at the third line, where the base's text is too deep, which a
/// code owner's label lifts and whose message names the base's text, its line and the depth.
fn one_base_finding(case: &str, found: &[Finding]) {
    let [finding] = found else {
        panic!("{case}: one finding for the file, not {found:?}");
    };
    assert_eq!((finding.path.as_str(), finding.line), (PATH, 3), "{case}: the base's line 3");
    assert_eq!(finding.lift, Lift::Label, "{case}: the label lifts it");
    assert!(finding.message.contains("the base's text"), "{case}: {}", finding.message);
    assert!(finding.message.contains("at its line 3 ("), "{case}: {}", finding.message);
    assert!(finding.message.contains("more than the 512"), "{case}: {}", finding.message);
}

// Goal: a change to a base file that the check cannot parse needs the label, whether the head
// rewrites the file so that it parses or removes it: the base's model leaves the file out, so
// the comparison alone misses the test that the change removes. A file that the head keeps
// unchanged is no finding, and one that stays too deep is one finding, not two.
#[test]
fn a_changed_or_removed_base_file_too_deep_for_syn_needs_the_label() {
    let deep = too_deep_after("#[test]\nfn b() {}\n");
    let shallow = "pub fn c() {}\n";
    assert_eq!(compared_trees(&[(PATH, &deep)], &[(PATH, shallow)]), [], "the models miss it");
    let base = [(PATH.to_owned(), deep.clone())];
    one_base_finding(
        "rewritten",
        &super::unparsed(&base, &[(PATH.to_owned(), shallow.to_owned())]),
    );
    one_base_finding("removed", &super::unparsed(&base, &[]));
    assert_eq!(super::unparsed(&base, &base), [], "an unchanged file is no finding");
    let deeper = [(PATH.to_owned(), too_deep_after("#[test]\nfn d() {}\n"))];
    let found = super::unparsed(&base, &deeper);
    let [finding] = found.as_slice() else {
        panic!("one finding for a file that stays too deep, not {found:?}");
    };
    assert!(finding.message.contains("new or changed file"), "the head's: {}", finding.message);
}

/// The paths of `found`, in order.
fn paths(found: &[Finding]) -> Vec<&str> {
    found.iter().map(|finding| finding.path.as_str()).collect()
}

// Goal: a file that the head keeps unchanged does not end the search through the others, in
// the head or in the base, and a new file that does not lex is left to the forbidden forms,
// whose finding no label lifts.
#[test]
fn unparsed_reads_past_unchanged_files_and_leaves_unlexed_ones_out() {
    let kept = ("crates/a/src/kept.rs".to_owned(), "pub fn k() {}\n".to_owned());
    let deep = (PATH.to_owned(), too_deep_after(""));
    let added = super::unparsed(slice::from_ref(&kept), &[kept.clone(), deep.clone()]);
    assert_eq!(paths(&added), [PATH], "the new file after an unchanged one");
    let removed = super::unparsed(&[kept.clone(), deep], &[kept]);
    assert_eq!(paths(&removed), [PATH], "the removed file after an unchanged one");
    let unlexed = (PATH.to_owned(), "fn a() { \"\n".to_owned());
    let lexed = super::forbidden::rust_findings(PATH, &unlexed.1);
    let lifts: Vec<Lift> = lexed.iter().map(|finding| finding.lift).collect();
    assert_eq!(lifts, [Lift::Never], "the forbidden forms' finding, which no label lifts");
    assert_eq!(super::unparsed(&[], &[unlexed]), [], "left to the forbidden forms");
}

// Goal: in a file that the check cannot parse, a finding on `miri` says that the allowed skip
// is exempt only in a file that the check can parse, and why it cannot parse this one, for the
// identifier in an attribute and for a token in `crates/` alike; in a file that parses, the
// finding says only where `miri` may stand.
#[test]
fn a_miri_finding_in_a_file_too_deep_says_that_the_skip_needs_a_parse() {
    let needs_parse = "exempt only in a file that the check can parse";
    let messages = |text: &str| -> Vec<String> {
        let found = super::forbidden::rust_findings(PATH, text);
        found.into_iter().map(|finding| finding.message).collect()
    };
    let skip = messages(&too_deep());
    let named = messages(&too_deep_after("pub const M: &str = \"miri\";\n"));
    assert_eq!((skip.len(), named.len()), (1, 1), "one finding in each file");
    for message in skip.iter().chain(&named) {
        assert!(message.contains(needs_parse), "{message}");
        assert!(message.contains("more than the 512"), "names the parse's error: {message}");
    }
    assert!(named[0].starts_with("a token in `crates/` names Miri"), "{}", named[0]);
    let parsed = messages("#[cfg(miri)]\nfn a() {}\n");
    let [message] = parsed.as_slice() else {
        panic!("one finding in a file that parses, not {parsed:?}");
    };
    assert!(!message.contains(needs_parse), "a file that parses: {message}");
}

/// Fails unless the change from the files `base` to the files `head` passes without the label,
/// with no finding.
fn passes_alone_in(case: &str, base: &[(&str, &str)], head: &[(&str, &str)]) {
    let found = compared_trees(base, head);
    assert!(passes(&found, &absent()), "{case}: passes without the label: {found:#?}");
    assert!(found.is_empty(), "{case}: no finding: {found:#?}");
}

// Goal: an assertion of the base counts as kept if the head's tests of the same package hold it,
// normalised, as often, under the same conditions or fewer: one moved to another test or file of
// the package passes, such as one split out into a new test, and so does one written with other
// spacing, comments, delimiters or the same float's other digits, or one whose test, or the test
// it moved to, runs under fewer conditions, a skip removed; a deleted, changed or
// duplicate-dropped one fails, and so does one moved to another package or into a new test that
// runs under other conditions, ignored, `should_panic`, gated or catching panics
// (ADR-20261217-1031).
#[test]
fn assertions_are_matched_by_content() {
    let lib = "crates/a/src/lib.rs";
    let other = "crates/a/src/other.rs";
    let moved =
        "assert_eq!((violation.rule, violation.line), (\"kernel-indirection\", 1), \"{t}\");";
    let base = tests(&format!("#[test]\nfn narrow() {{ assert!(x()); {moved} }}"));
    let kept = tests("#[test]\nfn narrow() { assert!(x()); }");
    let gains = |test: &str| tests(&format!("#[test]\nfn narrow() {{ assert!(x()); }}\n{test}"));
    let new = format!("#[test]\nfn swaps() {{ {moved} }}");
    passes_alone("split out into a new test", &base, &gains(&new));
    let in_other = tests(&new);
    passes_alone_in("moved to another file", &[(lib, &base)], &[(lib, &kept), (other, &in_other)]);
    let respaced = concat!(
        "assert_eq!( ( violation.rule,violation.line ),/* line */",
        "(\"kernel-indirection\",1),\"{t}\" );"
    );
    passes_alone("respaced", &base, &gains(&format!("#[test]\nfn b() {{ {respaced} }}")));
    passes_alone(
        "other digits",
        &test_with("assert!(f() < 1e-12);"),
        &test_with("assert!(f() < 1.0e-12);"),
    );
    passes_alone("brackets", &test_with("assert!(x());"), &test_with("assert![x()];"));
    passes_alone("an added assertion", &kept, &gains("#[test]\nfn c() { assert!(y()); }"));
    needs_label("a deleted assertion", &base, &kept);
    let changed = moved.replace("1)", "2)");
    needs_label("a changed assertion", &base, &gains(&format!("#[test]\nfn c() {{ {changed} }}")));
    needs_label(
        "one of two identical assertions deleted",
        &test_with("assert!(x());\nassert!(x());"),
        &test_with("assert!(x());"),
    );
    let package = ("crates/b/Cargo.toml", "[package]\nname = \"b\"\n");
    needs_label_in(
        "moved to another package",
        &[(lib, &base), package],
        &[(lib, &kept), package, ("crates/b/src/lib.rs", &in_other)],
    );
    for attribute in [
        "#[ignore = \"slow\"]",
        "#[should_panic]",
        "#[cfg(target_os = \"linux\")]",
        "#[cfg_attr(windows, ignore)]",
    ] {
        let into = gains(&format!("#[test]\n{attribute}\nfn swaps() {{ {moved} }}"));
        needs_label(&format!("moved into a new test with `{attribute}`"), &base, &into);
    }
    let skipped =
        |attribute: &str| tests(&format!("#[test]\n{attribute}\nfn a() {{ assert!(x()); }}"));
    let plain = tests("#[test]\nfn a() { assert!(x()); }");
    passes_alone("an ignore removed", &skipped("#[ignore = \"slow\"]"), &plain);
    passes_alone("a gate removed", &skipped("#[cfg(unix)]"), &plain);
    let out_of_ignored =
        tests("#[test]\n#[ignore = \"slow\"]\nfn a() {}\n#[test]\nfn b() { assert!(x()); }");
    passes_alone("moved out of an ignored test", &skipped("#[ignore = \"slow\"]"), &out_of_ignored);
    let caught = format!("#[test]\nfn swaps() {{ let _ = catch_unwind(|| {{ {moved} }}); }}");
    needs_label("moved into a closure that catches panics", &base, &gains(&caught));
}

// Goal: a gate on a new test itself passes, such as a Linux-gated new test beside tests
// with the same gate; a gate gained by a test of the base, one on a renamed test of the base, a
// gate in a new test's body, around it, and a new test's Miri skip still need the label
// (ADR-20261217-1031).
#[test]
fn gates_on_new_tests_pass() {
    let linux = "#[cfg(target_os = \"linux\")]";
    let file = "crates/a/tests/bazel_hermetic.rs";
    let one = format!("#[test]\n{linux}\nfn crate_tests_get_an_empty_path() {{ assert!(x()); }}\n");
    let two =
        format!("{one}#[test]\n{linux}\nfn crate_tests_get_a_fresh_tmpdir() {{ assert!(y()); }}\n");
    passes_alone_in(
        "a Linux-gated new test beside Linux-gated ones",
        &[(file, &one)],
        &[(file, &two)],
    );
    let plain = tests("#[test]\nfn a() { assert!(x()); }");
    let gated = |name: &str| tests(&format!("#[test]\n{linux}\nfn {name}() {{ assert!(x()); }}"));
    let beside =
        tests(&format!("#[test]\nfn a() {{ assert!(x()); }}\n#[test]\n{linux}\nfn b() {{}}"));
    passes_alone("a gated new test", &plain, &beside);
    needs_label("a gate on a test of the base", &plain, &gated("a"));
    needs_label("a gate on a renamed test of the base", &plain, &gated("renamed"));
    let returns = format!(
        "#[test]\nfn a() {{ assert!(x()); }}\n#[test]\nfn b() {{ if cfg!({}) {{ return; }} }}",
        "unix"
    );
    needs_label("a gate in a new test's body", &plain, &tests(&returns));
    let module =
        format!("#[test]\nfn a() {{ assert!(x()); }}\n{linux}\nmod m {{\n#[test]\nfn b() {{}}\n}}");
    needs_label("a new gated module around a new test", &plain, &tests(&module));
    let miri = concat!(
        "#[test]\nfn a() { assert!(x()); }\n",
        "#[test]\n#[cfg_attr(miri, ignore = \"slow\")]\nfn b() {}"
    );
    needs_label("a new test's Miri skip", &plain, &tests(miri));
}

// Goal: an assertion matches by its macro and its condition arguments alone, its message left
// out: a reworded, added or dropped message passes for `assert!`, `assert_eq!` and another
// assertion macro, while a changed condition, a changed named argument such as `max_relative =`
// and a changed generic argument in a condition fail, a comparing `<` or `<=` opening no generic
// arguments (ADR-20261217-1031).
#[test]
fn assertion_messages_are_not_matched() {
    let reworded = [
        ("assert!(x(), \"the old words\");", "assert!(x(), \"new words: {}\", y);"),
        ("assert_eq!(a, b, \"old {}\", c);", "assert_eq!(a, b);"),
        ("debug_assert_ne!(a, b);", "debug_assert_ne!(a, b, \"why\");"),
        ("assert!(e <= TOL, \"old\");", "assert!(e <= TOL, \"new\");"),
        ("assert!(e < TOL && f() > g, \"old\");", "assert!(e < TOL && f() > g, \"new\");"),
        ("assert!(e << 2 < x, \"old\");", "assert!(e << 2 < x, \"new\");"),
        (
            "assert_relative_eq!(a, b, max_relative = TOL, \"old\");",
            "assert_relative_eq!(a, b, max_relative = TOL, \"new {}\", c);",
        ),
    ];
    for (before, after) in reworded {
        passes_alone(&format!("{before} reworded"), &test_with(before), &test_with(after));
    }
    let changed = [
        ("assert!(x(), \"same\");", "assert!(y(), \"same\");"),
        ("assert_eq!(a, b, \"same\");", "assert_eq!(a, c, \"same\");"),
        (
            "assert_relative_eq!(a, b, max_relative = TOL);",
            "assert_relative_eq!(a, b, max_relative = WIDE);",
        ),
        ("assert_relative_eq!(a, b, \"m\");", "assert_relative_eq!(a, c, \"m\");"),
        ("assert!(f::<A, B>(), \"m\");", "assert!(f::<A, C>(), \"m\");"),
        ("assert!(f::<fn() -> A, B>());", "assert!(f::<fn() -> A, C>());"),
        ("assert!(e < TOL && f::<A, B>());", "assert!(e < TOL && f::<A, C>());"),
        ("assert!(x as Map<A, B> == y);", "assert!(x as Map<A, C> == y);"),
        ("assert!(<Vec<A, B> as T>::f());", "assert!(<Vec<A, C> as T>::f());"),
        ("assert!(f::<Vec<A>, B>());", "assert!(f::<Vec<A>, C>());"),
    ];
    for (before, after) in changed {
        needs_label(&format!("{before} changed"), &test_with(before), &test_with(after));
    }
}

// Goal: a moved assertion takes its float literals with it: moving `assert!(err < 1e-12, ..)` to
// another test passes, also as an assertion nested in another, while deleting it, or moving it
// and changing another copy of the float in the test it left, fails, each float counted once,
// and so does an assertion replaced in place while a copy of the old one stands in another test
// (ADR-20261217-1031).
#[test]
fn moved_tolerance_assertions_pass() {
    let tolerance = "assert!(err() < 1e-12, \"error {}\", err());";
    let base =
        tests(&format!("#[test]\nfn a() {{ {tolerance} assert!(x()); }}\n#[test]\nfn b() {{}}"));
    let moved =
        tests(&format!("#[test]\nfn a() {{ assert!(x()); }}\n#[test]\nfn b() {{ {tolerance} }}"));
    passes_alone("moved to a kept test", &base, &moved);
    let new = tests(&format!(
        "#[test]\nfn a() {{ assert!(x()); }}\n#[test]\nfn b() {{}}\n\
         #[test]\nfn c() {{ {tolerance} }}"
    ));
    passes_alone("moved to a new test", &base, &new);
    let deleted = tests("#[test]\nfn a() { assert!(x()); }\n#[test]\nfn b() {}");
    needs_label("deleted", &base, &deleted);
    let twice = |kept: &str| {
        tests(&format!(
            "#[test]\nfn a() {{ let t = {kept}; assert!(x(t)); }}\n\
             #[test]\nfn b() {{ {tolerance} }}"
        ))
    };
    let both = tests(&format!(
        "#[test]\nfn a() {{ let t = 1e-12; assert!(x(t)); {tolerance} }}\n#[test]\nfn b() {{}}"
    ));
    passes_alone("moved, the other copy kept", &both, &twice("1e-12"));
    needs_label("moved, the other copy changed", &both, &twice("1e-10"));
    let replaced = tests(&format!(
        "#[test]\nfn a() {{ assert!(err() < 1e-6, \"error\"); assert!(x()); }}\n\
         #[test]\nfn b() {{ {tolerance} }}"
    ));
    needs_label("replaced in place, a copy of the old one in another test", &base, &replaced);
    let nested = "assert!(all(|v| { assert!(v < 1.5); true }));";
    let outer = |kept: &str, there: &str, gone: &str| {
        tests(&format!(
            "#[test]\nfn a() {{ let t = {kept}; {there} }}\n#[test]\nfn b() {{ {gone} }}"
        ))
    };
    let before = outer("1.5", nested, "");
    passes_alone("a nested assertion moved", &before, &outer("1.5", "", nested));
    needs_label(
        "a nested assertion moved, the other copy changed",
        &before,
        &outer("1.0", "", nested),
    );
}

// Goal: a kept `should_panic` test keeps its assertions when its `expected` is added or grows
// to a string that contains the old one, as ADR-20261202-2046, point 2, allows, and a shorter
// `expected` still needs the label (ADR-20261217-1031).
#[test]
fn should_panic_expected_changes_keep_assertions() {
    let with = |attribute: &str| {
        tests(&format!("#[test]\n{attribute}\nfn a() {{ assert_eq!(count(), 0); run(); }}"))
    };
    let short = "#[should_panic(expected = \"allocated after init\")]";
    let long = "#[should_panic(expected = \"allocated after init: 1 block\")]";
    passes_alone("expected added", &with("#[should_panic]"), &with(short));
    passes_alone("expected lengthened", &with(short), &with(long));
    needs_label("expected shortened", &with(long), &with(short));
    needs_label("expected removed", &with(short), &with("#[should_panic]"));
}

/// The findings of the whole check for a base that holds `base` and a head that holds `head`,
/// each a path and a text; the head is written to a scratch tree named `name`.
fn found_in_trees(name: &str, base: &[(&str, &str)], head: &[(&str, &str)]) -> Vec<Finding> {
    let scratch = Scratch::new(name);
    for (path, text) in head {
        scratch.write(path, text);
    }
    let owned = |wanted: fn(&str) -> bool| -> Vec<(String, String)> {
        let kept = base.iter().filter(|(path, _)| wanted(path));
        kept.map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect()
    };
    let base_paths: Vec<String> = base.iter().map(|(path, _)| (*path).to_owned()).collect();
    findings(scratch.root(), &base_paths, &owned(is_rust), &owned(is_manifest))
        .expect("the scratch tree is readable")
}

/// The lifts of `found`, in order.
fn lifts(found: &[Finding]) -> Vec<Lift> {
    found.iter().map(|finding| finding.lift).collect()
}

/// A file with one test, of one assertion.
const ONE_TEST: &str = "#[test]\nfn a() { assert!(x()); }\n";

// Goal: a removed test, a removed assertion, a changed tolerance, an added `ignore` and a removed
// file under `tests/` are notes that pass without the label in each of the repository's tools,
// `agent-token` included, while the same change in `crates/`, in `apps/` and in every path that
// is in neither group, a `tests/` at the root and a directory whose name only resembles a tool's
// included, fails without the label and passes with a code owner's (ADR-20261222-1326).
#[test]
fn only_the_tools_changes_are_notes() {
    let tolerance = "const MASS_TOLERANCE: f64 = 1e-12;\n";
    let changes = [
        ("a removed test", ONE_TEST, Some("")),
        ("a removed assertion", ONE_TEST, Some("#[test]\nfn a() {}\n")),
        ("a loosened tolerance", tolerance, Some("const MASS_TOLERANCE: f64 = 1e-6;\n")),
        ("an ignore", ONE_TEST, Some("#[test]\n#[ignore = \"slow\"]\nfn a() { assert!(x()); }\n")),
        ("a removed file", "", None),
    ];
    let tools = ["xtask/tests/a.rs", "xtask/agent-token/tests/a.rs", "task-model/tests/a.rs"];
    let guarded = ["crates/a/tests/a.rs", "apps/a/tests/a.rs", "tools/tests/a.rs", "tests/a.rs"];
    let look_alikes = ["xtask2/tests/a.rs", "docs/xtask/tests/a.rs", "crates/xtask/tests/a.rs"];
    for (case, before, after) in changes {
        let found_at = |path: &str| {
            let head: Vec<(&str, &str)> = after.map(|text| (path, text)).into_iter().collect();
            found_in_trees("test-integrity-scope", &[(path, before)], &head)
        };
        for path in tools.iter().chain(&["lints/tests/a.rs"]) {
            let found = found_at(path);
            assert!(!found.is_empty(), "{case} in {path} is still reported");
            assert!(lifts(&found).iter().all(|lift| *lift == Lift::Note), "{case}: {found:#?}");
            assert!(passes(&found, &absent()), "{case} in {path} passes without the label");
        }
        for path in guarded.iter().chain(&look_alikes) {
            let found = found_at(path);
            assert!(!passes(&found, &absent()), "{case} in {path} fails without the label");
            assert!(passes(&found, &Label::ByOwner), "{case} in {path} passes with a code owner's");
        }
    }
}

// Goal: a test that moves from `crates/` or `apps/` into a tool needs the label for its removal,
// and one that moves out of a tool leaves only a note, as the new test in `crates/` is guarded
// from then on (ADR-20261222-1326).
#[test]
fn a_test_moved_into_a_tool_needs_the_label() {
    let moved = |old: &str, new: &str| {
        found_in_trees("test-integrity-scope-move", &[(old, ONE_TEST)], &[(new, ONE_TEST)])
    };
    for old in ["crates/a/tests/a.rs", "apps/a/tests/a.rs", "crates/a/src/lib.rs"] {
        let found = moved(old, "xtask/tests/a.rs");
        assert!(!passes(&found, &absent()), "moved from {old}: {found:#?}");
        assert!(found.iter().all(|finding| finding.path == old), "at its old path: {found:#?}");
        assert!(passes(&found, &Label::ByOwner), "moved from {old}, with a code owner's label");
    }
    let out = moved("xtask/tests/a.rs", "crates/a/tests/a.rs");
    assert!(!out.is_empty(), "a test that leaves a tool is reported");
    assert!(lifts(&out).iter().all(|lift| *lift == Lift::Note), "as notes only: {out:#?}");
}

// Goal: the forms that no label lifts fail in a tool as anywhere else, even with a code owner's
// label: a mention of Miri outside the allowed skip, `include!`, a `path` attribute, a file that
// does not lex, a Cargo path that leaves the tree and a symbolic link. A Rust file of a tool that
// lexes but that the check cannot parse is a note (ADR-20261222-1326).
#[test]
fn the_forms_no_label_lifts_fail_in_the_tools_too() {
    let source = "xtask/src/a.rs";
    let outside = "[package]\nname = \"a\"\n[dependencies]\nb = { path = \"../../b\" }\n";
    let forms = [
        ("a gate on Miri", source, "#[cfg(miri)]\nfn a() {}\n"),
        ("an include", source, "include!(\"b.rs\");\n"),
        ("a path attribute", source, "#[path = \"b.rs\"]\nmod b;\n"),
        ("a file that does not lex", source, "fn a() { \"\n"),
        ("a Cargo path out of the tree", "xtask/Cargo.toml", outside),
    ];
    for (case, path, text) in forms {
        let found = found_in_trees("test-integrity-scope-never", &[], &[(path, text)]);
        assert_eq!(lifts(&found), [Lift::Never], "{case} is no note: {found:#?}");
        assert!(!passes(&found, &Label::ByOwner), "{case} fails even with a code owner's label");
    }
    let linked = Scratch::new("test-integrity-scope-link");
    linked.write(source, "");
    symlink("a.rs", linked.root().join("xtask/src/b.rs")).expect("a link can be made");
    let link = findings(linked.root(), &[], &[], &[]).expect("the scratch tree is readable");
    assert_eq!(lifts(&link), [Lift::Never], "a symbolic link is no note: {link:#?}");
    let deep = too_deep_after("");
    let unparsed = found_in_trees("test-integrity-scope-deep", &[], &[(source, &deep)]);
    assert_eq!(lifts(&unparsed), [Lift::Note], "a file that does not parse: {unparsed:#?}");
}

// Goal: the check prints its notes both when it passes and when it fails, under a line that says
// they need no label, apart from the findings that do, and a failed report still ends with the
// way out (ADR-20261222-1326).
#[test]
fn reports_show_the_notes_apart() {
    let note = Finding::new("xtask/src/a.rs", 3, "tool".to_owned(), Lift::Note);
    let guarded = Finding::new("crates/a/src/a.rs", 4, "product".to_owned(), Lift::Label);
    let noted = super::passed(slice::from_ref(&note), "main");
    let first = "test-integrity: no finding against `main` that fails the check\n";
    assert!(noted.starts_with(first), "only notes: {noted}");
    assert!(noted.contains("1 note(s) on the repository's own tools"), "counted: {noted}");
    assert!(noted.ends_with("\nxtask/src/a.rs:3: tool"), "the note comes last: {noted}");
    let both = [note, guarded];
    let lifted = super::passed(&both, "main");
    let (above, below) = lifted.split_once("1 note(s)").expect("the notes have a line");
    assert!(above.contains("crates/a/src/a.rs:4: product"), "what the label lifts: {lifted}");
    assert!(below.contains("xtask/src/a.rs:3: tool"), "then the note: {lifted}");
    let failed = super::report(&both, &absent());
    assert!(failed.contains("1 finding(s) that need the"), "one needs the label: {failed}");
    assert!(failed.contains("1 note(s)"), "and one is a note: {failed}");
    assert!(failed.ends_with(crate::WAY_OUT), "the way out is last: {failed}");
}
