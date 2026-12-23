//! The two canonical additive diffs that ADR-0022 exists for: a new line rule dispatched from
//! `text::check`, and a new lint with its registration and a UI case.
//!
//! Each diff anchors its edits on text that both the frozen copies of the files it edits
//! ([`super::frozen`]) and the live files hold once: the places by name where a new rule or
//! lint goes, which other rules added beside them leave whole. The unit tests here run both
//! diffs through the classifier on the frozen copies, so that a change to the ratchet that would
//! stop them from passing fails in CI. The end-to-end tests in
//! `xtask/tests/ratchet.rs` apply the same diffs to the live files in a copy of the tree and
//! run the whole ratchet with the real tools, nightly in `post-merge.yml`; an anchor that the
//! live file no longer holds once stops them, and is named. The other unit tests anchor on the
//! frozen copies' text, so a frozen copy changes only where the live file changes text that every
//! anchor must name, such as the name of the registry rows' identifier field, which no anchor of
//! a row can leave out.

use std::collections::BTreeMap;

/// One replacement in a file: `from`, which must occur in it exactly once, becomes `replacement`.
#[derive(Clone, Copy, Debug)]
pub struct Edit {
    /// The file, relative to the root.
    pub path: &'static str,
    /// The anchor: text that occurs exactly once in the file and is replaced.
    pub from: &'static str,
    /// What replaces it; it keeps the anchor where the diff only inserts.
    pub replacement: &'static str,
}

/// A canonical diff: edits to existing files, applied in order, and new files.
#[derive(Clone, Copy, Debug)]
pub struct Diff {
    /// Its name, for scratch directories and messages.
    pub name: &'static str,
    /// The edits to files that the base already has, applied in order.
    pub edits: &'static [Edit],
    /// The new files: path relative to the root, and text.
    pub files: &'static [(&'static str, &'static str)],
}

/// The end of the loop over lines in `text::check`, after which the new rule's dispatch call
/// goes. It lies within `check` and ends at the loop, so that neither a rule dispatched after
/// the loop nor an item added after `check` touches it. A check added inside the loop after
/// `test-goal` would move it, but the classifier calls that change to `check` an edit, not a
/// new rule.
const CHECK_LOOP_END: &str = "\"test-goal\", message));\n        }\n    }\n";

/// The registry row that `trailing-space` sorts just before, by id.
const NEXT_ROW: &str = "    Rule {\n        identifier: \"unasserted-function\",\n";

/// A new line rule, `trailing-space`, with its registry row and two fixtures.
///
/// The rule is a function dispatched after the loop in `text::check` with a shared parameter
/// passed as it is; one fixture makes it fire and one does not.
pub const TEXT_RULE: Diff = Diff {
    name: "text-rule",
    edits: &[
        Edit {
            path: "xtask/src/tidy/text.rs",
            from: CHECK_LOOP_END,
            replacement: "\"test-goal\", message));\n        }\n    }\n    \
                 violations.extend(trailing_space(path, &lines));\n",
        },
        Edit {
            path: "xtask/src/tidy/text.rs",
            from: "fn to_line_number(",
            replacement: "/// Reports every line that ends in a space or a tab.
fn trailing_space(path: &Path, lines: &[&str]) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        if line.ends_with([' ', '\\t']) {
            let message = \"line ends in white space; remove it (TIGER_STYLE.md)\";
            let line_number = to_line_number(line_index);
            violations.push(Violation::new(path, line_number, \"trailing-space\", message));
        }
    }
    assert!(violations.len() <= lines.len(), \"a line is reported at most once\");
    violations
}

fn to_line_number(",
        },
        Edit {
            path: "xtask/src/tidy/registry.rs",
            from: NEXT_ROW,
            replacement: "    Rule {
        identifier: \"trailing-space\",
        kind: RuleKind::Source,
        summary: \"No line ends in white space.\",
        detail: \"\",
        reference: \"TIGER_STYLE.md, Style by the numbers\",
    },
    Rule {
        identifier: \"unasserted-function\",
",
        },
    ],
    files: &[
        (
            "xtask/fixtures/tidy/trailing-space.fires.fixture",
            "// path: crates/solver/src/example.rs\n//! A space at the end. \n",
        ),
        (
            "xtask/fixtures/tidy/trailing-space.passes.fixture",
            "// path: crates/solver/src/example.rs\n//! No space at the end.\n",
        ),
    ],
};

/// The lint library, which the new lint's edits change.
const LIB: &str = "lints/src/lib.rs";

/// The frozen copy's first lint registration, before which the new lint's two statements go, since
/// `nami_empty_loop` sorts before it by name (tidy's `lint-library-order`).
const FIRST_REGISTRATION: &str = "    lint_store.register_lints(&[NAMI_FLOAT_REDUCTION]);\n";

/// A new lint, `nami_empty_loop`, at `Deny`, with a UI case and the output it expects.
///
/// It reports what no crate of the workspace holds: clippy's `empty_loop` denies it, in tests
/// too, everywhere but in a panic handler, and no crate has one. A lint that fires on a crate's
/// library stops it from compiling, and then no case planted in the crate is reported. Tidy's
/// `unbounded-loop` reports the UI case's loops too. The verdict does not depend on that: the
/// end-to-end check compares what tidy reports at the paths of the planted cases only.
///
/// On the frozen copy, it is in the layout that tidy's `lint-library-order` keeps, each line at
/// its place by name: its module, its line in the docs' lint list, its declaration, pass and
/// `impl` as one block before the base's first, and its own
/// `register_lints(&[NAMI_EMPTY_LOOP]);` and its pass's registration between two of the base's
/// statements.
pub const LINT: Diff = Diff {
    name: "lint",
    edits: &[
        Edit {
            path: LIB,
            from: "//! - `nami_float_reduction`",
            replacement: "//! - `nami_empty_loop`: no `loop` with an empty body.\n\
                          //! - `nami_float_reduction`",
        },
        Edit {
            path: LIB,
            from: "mod float_reduction;\n",
            replacement: "mod empty_loop;\nmod float_reduction;\n",
        },
        Edit {
            path: LIB,
            from: "dylint_linting::dylint_library!();\n",
            replacement: "dylint_linting::dylint_library!();

dylint_linting::declare_lint! {
    /// Reports a `loop` with an empty body.
    pub NAMI_EMPTY_LOOP,
    Deny,
    \"loop with an empty body\"
}

dylint_linting::declare_lint_pass!(NamiEmptyLoop => [NAMI_EMPTY_LOOP]);

impl<'tcx> LateLintPass<'tcx> for NamiEmptyLoop {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expression: &'tcx Expr<'tcx>) {
        empty_loop::check_expr(cx, NAMI_EMPTY_LOOP, expression);
    }
}
",
        },
        Edit {
            path: LIB,
            from: FIRST_REGISTRATION,
            replacement: "    lint_store.register_lints(&[NAMI_EMPTY_LOOP]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(NamiEmptyLoop)));
    lint_store.register_lints(&[NAMI_FLOAT_REDUCTION]);
",
        },
    ],
    files: &[
        (
            "lints/src/empty_loop.rs",
            "//! `nami_empty_loop`: no `loop` with an empty body.

use clippy_utils::diagnostics::span_lint;
use rustc_hir::{Expr, ExprKind, LoopSource};
use rustc_lint::{LateContext, Lint};

/// Reports `expression` if it is a `loop` with an empty body, written outside a macro.
pub fn check_expr(cx: &LateContext<'_>, lint: &'static Lint, expression: &Expr<'_>) {
    if let ExprKind::Loop(block, _, LoopSource::Loop, _) = expression.kind
        && block.stmts.is_empty()
        && block.expr.is_none()
        && !expression.span.from_expansion()
    {
        span_lint(cx, lint, expression.span, \"`loop` with an empty body; bound it\");
    }
}
",
        ),
        (
            "lints/ui/empty_loop.rs",
            "//! `nami_empty_loop` fires on a `loop` with an empty body only.

fn hang() -> u32 {
    loop {}
}

fn next_even(mut number: u32) -> u32 {
    loop {
        if number % 2 == 0 {
            return number;
        }
        number += 1;
    }
}

fn main() {
    let _unused = (hang as fn() -> u32, next_even(1));
}
",
        ),
        (
            "lints/ui/empty_loop.stderr",
            "error: `loop` with an empty body; bound it
  --> $DIR/empty_loop.rs:4:5
   |
LL |     loop {}
   |     ^^^^^^^
   |
   = note: `#[deny(nami_empty_loop)]` on by default

error: aborting due to 1 previous error

",
        ),
    ],
};

/// Both canonical diffs.
pub const DIFFS: [Diff; 2] = [TEXT_RULE, LINT];

impl Diff {
    /// Every file the diff changes, relative to the root, with its base text, `None` for a new
    /// file, and its head text: the edits applied to the frozen copies, in order.
    ///
    /// # Errors
    ///
    /// Names the anchor that does not occur exactly once in its frozen copy.
    pub fn changes(&self) -> Result<Vec<(String, Option<String>, String)>, String> {
        self.changes_on("its frozen copy", super::frozen)
    }

    /// Every file the diff changes, as [`Self::changes`] gives them, with the base text of an
    /// edited file read by `read` from its path relative to the root. `origin` names that text
    /// in the error, such as "the live file".
    ///
    /// # Errors
    ///
    /// Names the anchor that does not occur exactly once in the base text, and where to fix it.
    pub fn changes_on<Read: Fn(&str) -> String>(
        &self,
        origin: &str,
        read: Read,
    ) -> Result<Vec<(String, Option<String>, String)>, String> {
        assert!(!origin.is_empty(), "the error names where the base text comes from");
        let mut heads: BTreeMap<&str, (String, String)> = BTreeMap::new();
        for edit in self.edits {
            let (_, head) = heads.entry(edit.path).or_insert_with(|| {
                let base = read(edit.path);
                (base.clone(), base)
            });
            let found = head.matches(edit.from).count();
            if found != 1 {
                return Err(format!(
                    "the canonical diff `{}` anchors on `{}` in {}, which {origin} holds \
                     {found} times; fix the anchor in xtask/src/ratchet/canonical.rs",
                    self.name, edit.from, edit.path
                ));
            }
            *head = head.replacen(edit.from, edit.replacement, 1);
        }
        let edited = heads.len();
        let mut changed: Vec<(String, Option<String>, String)> = heads
            .into_iter()
            .map(|(path, (base, head))| (path.to_owned(), Some(base), head))
            .collect();
        for (path, text) in self.files {
            changed.push(((*path).to_owned(), None, (*text).to_owned()));
        }
        assert_eq!(changed.len(), edited + self.files.len(), "each new file once");
        assert!(changed.iter().all(|(_, base, head)| base.as_ref() != Some(head)), "all change");
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::{DIFFS, Diff};
    use crate::tidy::scratch::Scratch;

    // Goal: both canonical diffs stay additive as the ratchet changes: on the frozen copies, the
    // classifier calls each additive with no edit, and each dispatches its rule. A diff that
    // broke that fails here in CI, not only in the ignored end-to-end runs.
    #[test]
    fn the_canonical_diffs_are_additive() {
        for diff in DIFFS {
            assert_additive(diff);
        }
    }

    /// Asserts that `diff`, on the frozen copies, is additive and dispatches its rule.
    fn assert_additive(diff: Diff) {
        let scratch = Scratch::new(&format!("canonical-{}", diff.name));
        let changes = diff.changes().unwrap();
        for (path, base, head) in &changes {
            if let Some(text) = base {
                scratch.write(&format!("base/{path}"), text);
            }
            scratch.write(&format!("head/{path}"), head);
        }
        let (base, head) = (scratch.root().join("base"), scratch.root().join("head"));
        let paths: Vec<String> = changes.iter().map(|(path, _, _)| path.clone()).collect();
        let class = super::super::class::classify(&base, &head, &paths).unwrap();
        assert_eq!(class.edits, Vec::<String>::new(), "{} is additive", diff.name);
        assert!(!class.dispatch.is_empty(), "{} dispatches its rule", diff.name);
    }

    // Goal: an anchor that its frozen copy does not hold exactly once is named, with what to
    // fix, rather than applied somewhere else.
    #[test]
    fn a_drifted_anchor_is_named() {
        let diff = Diff {
            name: "drifted",
            edits: &[super::Edit {
                path: "xtask/src/tidy/text.rs",
                from: "no such text",
                replacement: "",
            }],
            files: &[],
        };
        let error = diff.changes().unwrap_err();
        assert!(error.contains("anchors on `no such text`"), "{error}");
        assert!(error.contains("0 times; fix the anchor in xtask/src/ratchet/canonical.rs"));
        let live = diff.changes_on("the live file", |_| "other text".to_owned()).unwrap_err();
        assert!(live.contains("which the live file holds 0 times"), "{live}");
    }

    // Goal: the anchors survive what a rule pull request adds beside them, so that the nightly
    // end-to-end runs on the live files stop only when an anchor itself changed. On frozen
    // copies grown by another text rule and another lint, made the way the canonical diffs
    // make theirs, and by an item after `text::check`, both diffs still apply, and add every
    // line they add on the frozen copies.
    #[test]
    fn the_anchors_survive_a_neighbouring_rule() {
        for diff in DIFFS {
            let on_frozen = diff.changes().unwrap();
            let on_grown = diff.changes_on("the live file", grown).unwrap();
            assert_eq!(on_grown.len(), on_frozen.len(), "{}: the same files", diff.name);
            for (frozen, grown) in on_frozen.iter().zip(&on_grown) {
                let (path, frozen_base, frozen_head) = frozen;
                assert_eq!(*path, grown.0, "{}: the same order", diff.name);
                let base_lines: Vec<&str> =
                    frozen_base.iter().flat_map(|text| text.lines()).collect();
                let mut added = frozen_head.lines().filter(|line| !base_lines.contains(line));
                let grown_lines: Vec<&str> = grown.2.lines().collect();
                let missing = added.find(|line| !grown_lines.contains(line));
                assert_eq!(missing, None, "{}: {path} gets every added line", diff.name);
            }
        }
    }

    /// How the neighbouring rule and lint of [`grown`] rename the canonical ones: to names that
    /// sort before theirs, so that each lands where a rule pull request would put it.
    const RENAMES: [(&str, &str); 6] = [
        ("trailing_space", "tab_space"),
        ("trailing-space", "tab-space"),
        ("white space", "a tab"),
        ("empty_loop", "dead_loop"),
        ("EMPTY_LOOP", "DEAD_LOOP"),
        ("EmptyLoop", "DeadLoop"),
    ];

    /// The frozen copy of `path`, grown by the canonical diffs' edits with their names renamed:
    /// another text rule with its dispatch call, function and registry row, and another lint
    /// with its line in the docs, module, declaration and registration. `text.rs` also grows an
    /// item right after `check`.
    fn grown(path: &str) -> String {
        let frozen = super::super::frozen(path);
        let edits = DIFFS.iter().flat_map(|diff| diff.edits).filter(|edit| edit.path == path);
        let text = edits.fold(frozen.clone(), |text, edit| {
            let renamed = RENAMES
                .iter()
                .fold(edit.replacement.to_owned(), |renamed, (old, new)| renamed.replace(old, new));
            assert_eq!(text.matches(edit.from).count(), 1, "{path} holds `{}` once", edit.from);
            text.replacen(edit.from, &renamed, 1)
        });
        assert_ne!(text, frozen, "{path} grows a neighbour");
        if path != "xtask/src/tidy/text.rs" {
            return text;
        }
        let check_end = "    violations\n}\n\n/// True if the first line above";
        assert_eq!(text.matches(check_end).count(), 1, "{path} holds the end of `check` once");
        let item = "    violations\n}\n\n/// An item after `check`.\nconst NEIGHBOUR: u32 = 1;\n\n\
                    /// True if the first line above";
        text.replacen(check_end, item, 1)
    }
}
