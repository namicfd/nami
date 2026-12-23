//! The rules document: the registry as a document, and the rules that keep the documents
//! honest.
//!
//! `cargo xtask rules` prints the document, generated from the registry. It is not committed
//! (ADR-20261201-1517): a committed copy made every two open rule pull requests invalidate each
//! other's evidence in the merge queue, because each changed it. The rule `rules-doc` fails
//! when the tree holds a copy at [`RULES_DOC`], so that none is committed to go stale. The
//! rule `planned-task` ties every planned mechanism to a task (ADR-0011), so the backlog cannot
//! be forgotten either.

use std::path::Path;
use std::{fs, io};

use super::registry::{self, BanScope, RuleKind};
use super::{Violation, lints, style_guide};

/// Where no copy of the document may be, relative to the root: `rules-doc` fails while the tree
/// holds one (ADR-20261201-1517).
pub(crate) const RULES_DOC: &str = "docs/RULES.md";

/// The command that prints the document.
const PRINT_COMMAND: &str = "cargo xtask rules";

/// Where the plans that are being worked on live (ADR-0011).
const ACTIVE_PLANS: &str = "docs/exec-plans/active";

/// The task list of one plan (ADR-0011).
const TASKS_FILE: &str = "tasks.json";

/// Renders the rules document for the tree at `root`: the tidy rules and bans from the registry,
/// the dylint lints declared in `lints/src/`, the built tests and CI jobs, the planned
/// mechanisms, and the number of rules that the style guide leaves to review.
pub(crate) fn render(root: &Path) -> io::Result<String> {
    let style_guide = fs::read_to_string(root.join(style_guide::STYLE_GUIDE))?;
    let review_count = style_guide::review_count(&style_guide);
    let mut lines: Vec<String> = Vec::new();
    lines.extend(header_section());
    lines.extend(rules_section());
    lines.extend(bans_section());
    lines.extend(lints_section(&lints::declared(root)?, &lints::documented(root)?));
    lines.extend(built_section());
    lines.extend(planned_section());
    lines.extend(review_section(review_count));
    lines.extend(foreign_gate_section());
    assert!(lines.iter().all(|line| !line.contains('\n')), "every element is one line");
    Ok(lines.join("\n") + "\n")
}

/// The rule `rules-doc`: the tree holds nothing at [`RULES_DOC`]: no file, directory or link.
///
/// # Errors
///
/// When the path cannot be inspected for another reason than its absence.
pub(crate) fn check(root: &Path) -> io::Result<Vec<Violation>> {
    let path = Path::new(RULES_DOC);
    if let Err(error) = root.join(path).symlink_metadata() {
        return if error.kind() == io::ErrorKind::NotFound { Ok(Vec::new()) } else { Err(error) };
    }
    let message = format!(
        "{RULES_DOC} is not committed: delete it, and run `{PRINT_COMMAND}` to read the rules \
         (ADR-20261201-1517)"
    );
    let violation = Violation::new(path, 0, "rules-doc", message);
    assert_eq!(violation.path, path, "a whole-file violation of the path");
    assert_eq!(violation.line, 0, "a whole-file violation of the path");
    Ok(vec![violation])
}

/// The rule `planned-task`: every planned mechanism has a task with the same id in some
/// `docs/exec-plans/active/<plan>/tasks.json`.
pub(crate) fn check_planned_tasks(root: &Path) -> io::Result<Vec<Violation>> {
    let mut tasks = String::new();
    if root.join(ACTIVE_PLANS).is_dir() {
        for plan in super::entries_of(root, ACTIVE_PLANS)? {
            let file = root.join(plan).join(TASKS_FILE);
            if file.is_file() {
                tasks.push_str(&fs::read_to_string(file)?);
            }
        }
    }
    // Without a JSON parser, compare without whitespace: `"id": "x"` and `"id":"x"` are equal.
    tasks.retain(|character| !character.is_whitespace());
    let mut violations = Vec::new();
    for planned in registry::PLANNED {
        if !tasks.contains(&format!("\"id\":\"{}\"", planned.identifier)) {
            let message = format!(
                "planned mechanism `{id}` has no task; add a task with `\"id\": \"{id}\"` to a \
                 `{TASKS_FILE}` under {ACTIVE_PLANS}/, or delete the row from PLANNED once it is \
                 built (ADR-0018)",
                id = planned.identifier
            );
            violations.push(Violation::new(Path::new(ACTIVE_PLANS), 0, "planned-task", message));
        }
    }
    Ok(violations)
}

/// The document's title, and where it comes from.
fn header_section() -> Vec<String> {
    vec![
        "# Rules that are checked mechanically".to_owned(),
        String::new(),
        format!(
            "Printed by `{PRINT_COMMAND}` from `xtask/src/tidy/registry.rs` and `lints/src/`. Not \
             committed (ADR-20261201-1517)."
        ),
        String::new(),
        "What each tool checks today, and what is only promised so far. `docs/TIGER_STYLE.md` \
         tags every rule with the mechanism that enforces it, and tidy checks those tags against \
         this registry (rule `doc-tag`)."
            .to_owned(),
    ]
}

/// The section that tables the tidy rules of [`registry::RULES`].
fn rules_section() -> Vec<String> {
    let mut lines = vec![
        String::new(),
        "## Tidy rules".to_owned(),
        String::new(),
        "`cargo xtask tidy`. A source rule is decided from one file, so the edit hook can run it \
         on the file that was just edited. A workspace rule needs the whole tree. Every source \
         rule has a firing and a passing example in `xtask/fixtures/tidy/`. What a rule sees and \
         misses is here, not in `docs/TIGER_STYLE.md`, which states the rule and its reason \
         (rule `doc-tool-name`)."
            .to_owned(),
        String::new(),
        row(&["Rule", "Kind", "What it requires", "What it sees and misses", "Reference"]),
        row(&["---"; 5]),
    ];
    for rule in registry::RULES {
        let kind = match rule.kind {
            RuleKind::Source => "source",
            RuleKind::Workspace => "workspace",
        };
        lines.push(row(&[&code(rule.identifier), kind, rule.summary, rule.detail, rule.reference]));
    }
    lines
}

/// The section that tables the bans of [`registry::PATH_BANS`], [`registry::MACRO_BANS`] and
/// [`registry::NAME_BANS`].
fn bans_section() -> Vec<String> {
    let mut lines = vec![
        String::new(),
        "## Tidy bans".to_owned(),
        String::new(),
        "Declarative source rules: a ban is one row in `PATH_BANS`, `MACRO_BANS` or `NAME_BANS` \
         plus two fixtures. Bans also apply inside macro invocations."
            .to_owned(),
        String::new(),
        row(&["Rule", "Bans", "Allowed in", "Applies to", "Message"]),
        row(&["---"; 5]),
    ];
    for ban in registry::PATH_BANS {
        let bans =
            format!("paths that start with `{}::`, as calls, types and imports", ban.segment);
        let scope = scope_text(ban.scope);
        lines.push(row(&[
            &code(ban.identifier),
            &bans,
            &code_list(ban.allowed),
            scope,
            ban.message,
        ]));
    }
    for ban in registry::MACRO_BANS {
        let invocations: Vec<String> = ban.names.iter().map(|name| format!("{name}!")).collect();
        let names: Vec<&str> = invocations.iter().map(String::as_str).collect();
        let bans = format!("the macros {}", code_list(&names));
        let allowed = code_list(ban.allowed);
        let scope = scope_text(ban.scope);
        lines.push(row(&[&code(ban.identifier), &bans, &allowed, scope, ban.message]));
    }
    for ban in registry::NAME_BANS {
        let bans =
            format!("the names {} anywhere in a path, a type or an import", code_list(ban.names));
        let allowed = code_list(ban.allowed);
        let scope = scope_text(ban.scope);
        lines.push(row(&[&code(ban.identifier), &bans, &allowed, scope, ban.message]));
    }
    assert!(lines.len() > 6, "the bans section lists at least one ban");
    lines
}

/// The files that a ban of `scope` applies to, in words.
fn scope_text(scope: BanScope) -> &'static str {
    match scope {
        BanScope::Everywhere => "every Rust file",
        BanScope::NamiCrates => "nami crates",
    }
}

/// The section that tables the `declared` dylint lints, each with its `documented` detail,
/// and then the section on the clippy and rustc lint tables.
fn lints_section(declared: &[lints::DylintLint], documented: &[(String, String)]) -> Vec<String> {
    let mut lines = vec![
        String::new(),
        "## Dylint lints".to_owned(),
        String::new(),
        format!(
            "`just dylint`, part of `just check-full`. Declared in `{}/`, on a pinned nightly. \
             A lint gates only at `Deny`, because the recipe does not deny warnings. What it sees \
             and misses is the `### What it does` section of its doc comment.",
            lints::LINT_SOURCES
        ),
        String::new(),
        row(&["Lint", "Level", "What it reports", "What it sees and misses"]),
        row(&["---"; 4]),
    ];
    for lint in declared {
        let documentation = documented.iter().find(|(name, _)| *name == lint.name);
        let detail = documentation.map_or("", |(_, text)| text.as_str());
        lines.push(row(&[&code(&lint.name), &lint.level, &lint.description, detail]));
    }
    lines.extend([
        String::new(),
        "## Clippy and rustc lints".to_owned(),
        String::new(),
        "The lint tables are `[workspace.lints.rust]` and `[workspace.lints.clippy]` in the root \
         `Cargo.toml`. The workspace lints are pedantic plus selected restriction lints, and \
         `-D warnings` applies in `just` and CI. The banned methods and types, each with a reason \
         that names the replacement, are in `clippy.toml`. `just clippy` denies warnings. A lint \
         that a tag in `docs/TIGER_STYLE.md` names cannot be removed or set to `allow` without \
         `doc-tag` failing."
            .to_owned(),
    ]);
    lines
}

/// The section that tables the built tests and CI jobs of [`registry::BUILT`].
fn built_section() -> Vec<String> {
    let mut lines = vec![
        String::new(),
        "## Tests and CI jobs".to_owned(),
        String::new(),
        "Built mechanisms that are neither tidy rules nor dylint lints. When a planned test or \
         CI job is built, its row moves here from the planned mechanisms."
            .to_owned(),
        String::new(),
        row(&["Id", "Mechanism", "What it checks", "What it sees and misses", "Reference"]),
        row(&["---"; 5]),
    ];
    for built in registry::BUILT {
        let identifier_code = code(built.identifier);
        lines.push(row(&[
            &identifier_code,
            built.mechanism,
            built.description,
            built.detail,
            built.reference,
        ]));
    }
    lines
}

/// The section that tables the planned mechanisms of [`registry::PLANNED`].
fn planned_section() -> Vec<String> {
    let mut lines = vec![
        String::new(),
        "## Planned mechanisms".to_owned(),
        String::new(),
        format!(
            "Promised in the documents and not built yet. The style guide tags the rules they \
             will enforce `[planned:<id>]`. Each has a task with the same id under \
             `{ACTIVE_PLANS}/` (rule `planned-task`)."
        ),
        String::new(),
        row(&["Id", "Intended mechanism", "What it will check", "Reference"]),
        row(&["---"; 4]),
    ];
    for planned in registry::PLANNED {
        let identifier_code = code(planned.identifier);
        lines.push(row(&[
            &identifier_code,
            planned.mechanism,
            planned.description,
            planned.reference,
        ]));
    }
    lines
}

/// The section that counts the style guide's `[review]` tags, `review_count` of them.
fn review_section(review_count: usize) -> Vec<String> {
    vec![
        String::new(),
        "## Rules left to review".to_owned(),
        String::new(),
        format!(
            "`{}` carries {review_count} `[review]` tags: rules, or parts of rules, that no tool \
             checks and that the AI reviewer and the human reviewer have to hold. A rule that \
             keeps getting broken in review is a candidate for a mechanism.",
            style_guide::STYLE_GUIDE
        ),
    ]
}

/// The section on `--root` and `--policy`, which names the rules that a foreign gate skips.
fn foreign_gate_section() -> Vec<String> {
    let skipped = code_list(&registry::REGISTRY_BOUND_RULES);
    vec![
        String::new(),
        "## Checking another revision's tree".to_owned(),
        String::new(),
        format!(
            "`cargo xtask tidy --root <dir>` checks another tree with this binary. With `--policy \
             <dir>` it acts as a foreign gate: `main`'s tidy, run by hand on a pull request's \
             tree, shows whether that tree passes only because it weakened its own gate. In that \
             mode the \
             `#[expect]` budget is read from the policy directory, a `gamma` row may rise only by \
             exactly the reasoned directives its file gains against the policy directory's tree \
             (ADR-20261217-1032), and the rules that compare the tree's documents with the \
             binary's own registry are skipped, because a tree with a different registry fails \
             them by construction: {skipped}, and the `[tidy:<name>]` and `[planned:<name>]` tags \
             of `doc-tag`. Every other rule runs, `doc-tool-name` on the style guide included, \
             because it reads only the guide's text. `doc-tag` still checks the other tags, \
             against the tree's own `Cargo.toml` lint tables and `lints/` declarations."
        ),
    ]
}

/// One row of a Markdown table. A `|` inside a cell is escaped.
fn row(cells: &[&str]) -> String {
    let escaped: Vec<String> = cells.iter().map(|cell| cell.replace('|', "\\|")).collect();
    format!("| {} |", escaped.join(" | "))
}

/// `text` as inline Markdown code, in backticks.
fn code(text: &str) -> String {
    format!("`{text}`")
}

/// `items` as inline Markdown code, joined by commas.
fn code_list(items: &[&str]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| code(item)).collect();
    quoted.join(", ")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{RULES_DOC, check, check_planned_tasks, code_list, render, row};
    use crate::tidy::scratch::Scratch;
    use crate::tidy::{Violation, lints, registry};

    /// A tree with a style guide of two reviewed rules and one lint.
    fn tree(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        let style_guide = "# Style\n\n## Rules\n\n- One. `[review]`\n- Two. `[review]` `[fmt]`\n";
        scratch.write("docs/TIGER_STYLE.md", style_guide);
        let lint = "declare_lint! {\n/// ### What it does\n/// Sees `x`.\n\
                    pub A_LINT, Deny, \"reports a | b\" }";
        scratch.write("lints/src/lib.rs", lint);
        scratch
    }

    fn rules(violations: &[Violation]) -> Vec<(&'static str, u32)> {
        violations.iter().map(|violation| (violation.rule, violation.line)).collect()
    }

    // Goal: the document lists every rule with its detail, every ban, built test and planned
    // mechanism of the registry, the declared lints with what they do, the review count and the
    // rules that a foreign gate skips.
    #[test]
    fn document_lists_the_registry() {
        let scratch = tree("rules-doc-render");
        let text = render(scratch.root()).unwrap();
        for rule_id in registry::rule_ids() {
            assert!(text.contains(&format!("| `{rule_id}` |")), "rule `{rule_id}` has a row");
        }
        for planned in registry::PLANNED {
            assert!(
                text.contains(&format!("| `{}` |", planned.identifier)),
                "`{}`",
                planned.identifier
            );
        }
        assert!(text.contains("| `a_lint` | Deny | reports a \\| b | Sees `x`. |"), "lints");
        for rule in registry::RULES {
            let cells = format!("| {} | {} |", rule.summary, rule.detail);
            assert!(text.contains(&cells), "`{}` and its detail", rule.identifier);
        }
        let built_at = text.find("\n## Tests and CI jobs\n").expect("the built section");
        let planned_at = text.find("\n## Planned mechanisms\n").expect("the planned section");
        for built in registry::BUILT {
            let cells = format!(
                "| `{}` | {} | {} | {} | {} |",
                built.identifier, built.mechanism, built.description, built.detail, built.reference
            );
            let position =
                text.find(&cells).unwrap_or_else(|| panic!("`{}` has a row", built.identifier));
            assert!(built_at < position, "`{}` is a test or CI job", built.identifier);
            assert!(position < planned_at, "`{}` is a test or CI job", built.identifier);
        }
        assert!(text.contains("carries 2 `[review]` tags"), "review tags are counted");
        assert!(
            text.contains(
                "are skipped, because a tree with a different registry fails them by \
             construction: `planned-task`, and the `[tidy:<name>]` and `[planned:<name>]` tags \
             of `doc-tag`."
            ),
            "skipped rules"
        );
        assert!(text.contains("`doc-tool-name` on the style guide included"), "it still runs");
        assert!(text.contains("| `direct-libm` | paths that start with `libm::`"), "path bans");
        assert!(text.contains("`debug_assert!`, `debug_assert_eq!`, `debug_assert_ne!`"));
        assert!(text.ends_with(".\n"), "the last line ends with a full stop");
        assert!(!text.ends_with("\n\n"), "one trailing newline");
    }

    // Goal: a tree without the document passes; a committed copy fails, even one that is
    // current, and so does a directory in its place. The message names the command that prints
    // the document. A path that cannot be inspected is an error, not a pass.
    #[test]
    fn committed_documents_are_reported() {
        let scratch = tree("rules-doc-committed");
        assert_eq!(check(scratch.root()).unwrap(), Vec::new(), "nothing is committed");
        scratch.write(RULES_DOC, &render(scratch.root()).unwrap());
        let committed = check(scratch.root()).unwrap();
        assert_eq!(rules(&committed), [("rules-doc", 0)], "even a current copy");
        assert!(committed[0].message.contains("run `cargo xtask rules`"), "names the command");
        fs::remove_file(scratch.root().join(RULES_DOC)).unwrap();
        assert_eq!(check(scratch.root()).unwrap(), Vec::new(), "deleting it is the fix");
        fs::create_dir(scratch.root().join(RULES_DOC)).unwrap();
        assert_eq!(rules(&check(scratch.root()).unwrap()), [("rules-doc", 0)], "a directory too");
        let other = Scratch::new("rules-doc-unreadable");
        other.write("docs", "a file where the directory belongs\n");
        assert!(check(other.root()).is_err(), "an error other than absence is reported");
    }

    // Goal: every planned mechanism needs a task with its id in an active plan; one violation
    // per id without a task, whatever the spacing of the JSON.
    #[test]
    fn planned_mechanisms_need_tasks() {
        let scratch = Scratch::new("planned-task");
        let count = registry::PLANNED.len();
        assert_eq!(check_planned_tasks(scratch.root()).unwrap().len(), count, "no plans at all");
        let mut ids = registry::PLANNED.iter().map(|planned| planned.identifier);
        let first = ids.next().expect("something is planned");
        let tasks: Vec<String> =
            ids.map(|task_id| format!("{{ \"id\" :\n\"{task_id}\" }}")).collect();
        scratch.write("docs/exec-plans/active/a/tasks.json", &tasks.join(",\n"));
        let missing = check_planned_tasks(scratch.root()).unwrap();
        assert_eq!(rules(&missing), [("planned-task", 0)]);
        assert!(missing[0].message.contains(&format!("`{first}`")), "names the missing id");
        scratch.write("docs/exec-plans/active/b/notes.json", &format!("\"id\": \"{first}\""));
        assert_eq!(check_planned_tasks(scratch.root()).unwrap().len(), 1, "only tasks.json");
        scratch.write("docs/exec-plans/completed/c/tasks.json", &format!("\"id\": \"{first}\""));
        assert_eq!(check_planned_tasks(scratch.root()).unwrap().len(), 1, "only active plans");
        scratch.write("docs/exec-plans/active/b/tasks.json", &format!("\"id\": \"{first}\""));
        assert_eq!(check_planned_tasks(scratch.root()).unwrap(), Vec::new());
    }

    // Goal: the repository's own document renders, with every lint that `lints/src/` declares,
    // and is not committed.
    #[test]
    fn the_repository_document_renders() {
        let root = crate::workspace_root();
        let text = render(&root).unwrap();
        let lints = lints::declared(&root).unwrap();
        assert!(!lints.is_empty(), "the repository declares dylint lints");
        for lint in lints {
            assert!(text.contains(&format!("| `{}` |", lint.name)), "lint `{}`", lint.name);
        }
        assert_eq!(check(&root).unwrap(), Vec::new(), "the repository commits no copy");
    }

    // Goal: table cells escape the column separator, and lists are comma-separated code.
    #[test]
    fn rows_and_lists_are_formatted() {
        assert_eq!(row(&["a", "b|c"]), "| a | b\\|c |");
        assert_eq!(code_list(&["a", "b"]), "`a`, `b`");
        assert_eq!(code_list(&[]), "");
    }
}
