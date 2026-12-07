//! Plans and their `tasks.json` files (ADR-0011): the tidy rules on them.
//!
//! Layout: `docs/exec-plans/{active,completed}/<plan>/plan.md` and `tasks.json`. Each task has
//! a `### <task-id>` section in its `plan.md` with the details a worker needs; the JSON holds
//! only the fields that tools read, so that agents have little reason to edit it.
//!
//! Loading is `task_model`'s, which taskui shares ([`task_model::plan`]): this module turns the
//! loader's problems into tidy violations, and adds the rules that need more than one file or
//! name xtask's other parts: a task's ID does not name an issue (ADR-0021), every task has its
//! section, a completed plan has no open task, and the dependency graph.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::{fs, io};

// The loader, `task_model`'s module of this name.
use task_model::plan;
pub use task_model::plan::{PLANS_DIRECTORY, Stage, Task, is_valid_id};

use crate::issue::ID_PREFIX;
use crate::tidy::Violation;

/// Upper bound on tasks across all plans, so the graph checks stay bounded.
const TASKS_MAX: usize = 10_000;

/// Loads every plan under `root`. Returns the tasks that parsed and pass the rules on a single
/// task, and every violation found while loading and validating them.
///
/// # Errors
///
/// Returns an error if a plan directory or file cannot be read.
pub fn load(root: &Path) -> io::Result<(Vec<Task>, Vec<Violation>)> {
    let (loaded, problems) = plan::load(root)?;
    let mut violations: Vec<Violation> = problems.iter().map(violation).collect();
    let (tasks, issue_ids) = without_issue_ids(loaded);
    violations.extend(issue_ids);
    // The loader returns each plan's tasks together, in plan order.
    for plan_tasks in tasks.chunk_by(|first, second| first.file == second.file) {
        violations.extend(check_plan(root, plan_tasks)?);
    }
    violations.extend(check_graph(&tasks));
    Ok((tasks, violations))
}

/// Validates every plan: the tidy entry point.
///
/// # Errors
///
/// Returns an error if a plan directory or file cannot be read.
pub fn check(root: &Path) -> io::Result<Vec<Violation>> {
    load(root).map(|(_, violations)| violations)
}

/// Parses one `tasks.json` of a plan at `stage`, as [`load`] does. Tasks with schema errors,
/// and tasks whose ID names an issue, are reported and left out.
#[must_use]
pub fn parse_tasks(relative: &Path, text: &str, stage: Stage) -> (Vec<Task>, Vec<Violation>) {
    let (parsed, problems) = plan::parse_tasks(relative, text, stage);
    let mut violations: Vec<Violation> = problems.iter().map(violation).collect();
    let (tasks, issue_ids) = without_issue_ids(parsed);
    violations.extend(issue_ids);
    (tasks, violations)
}

/// The tidy violation of the loader's `problem`, under the rule the loader names.
fn violation(problem: &plan::Problem) -> Violation {
    assert!(!problem.message.is_empty(), "a problem says what is wrong");
    Violation::new(&problem.file, problem.line, problem.rule, problem.message.as_str())
}

/// `tasks` without those whose ID starts with `issue-`, which names GitHub issues (ADR-0021),
/// and a `tasks-json` violation for each of those.
fn without_issue_ids(tasks: Vec<Task>) -> (Vec<Task>, Vec<Violation>) {
    let count = tasks.len();
    let (named_issues, kept): (Vec<Task>, Vec<Task>) =
        tasks.into_iter().partition(|task| task.identifier.starts_with(ID_PREFIX));
    let violations: Vec<Violation> = named_issues
        .iter()
        .map(|task| {
            let message = format!(
                "task `{0}`: id `{0}` starts with `{ID_PREFIX}`, which names GitHub issues \
                 (ADR-0021); rename the task (ADR-0011)",
                task.identifier
            );
            Violation::new(&task.file, 0, "tasks-json", message)
        })
        .collect();
    assert_eq!(kept.len() + violations.len(), count, "each task is kept or reported");
    (kept, violations)
}

/// The rules on one plan, whose tasks `tasks` all come from one `tasks.json`: every task has
/// its section in the plan's `plan.md`, and a completed plan has no open task.
fn check_plan(root: &Path, tasks: &[Task]) -> io::Result<Vec<Violation>> {
    let tasks_file = &tasks.first().expect("a plan's tasks are never an empty chunk").file;
    assert!(tasks.iter().all(|task| task.file == *tasks_file), "the tasks of one plan");
    let plan_file = tasks_file.with_file_name("plan.md");
    let plan = fs::read_to_string(root.join(&plan_file))?;
    let mut violations = check_sections(&plan_file, &plan, tasks);
    if let Some(open) = tasks.iter().find(|task| !task.active && !task.passes) {
        let message = format!(
            "completed plan has the unfinished task `{}`; move the plan back to active/",
            open.identifier
        );
        violations.push(Violation::new(tasks_file, 0, "plan-stage", message));
    }
    Ok(violations)
}

/// Every task needs a `### <id>` section in its `plan.md`.
fn check_sections(plan_file: &Path, plan: &str, tasks: &[Task]) -> Vec<Violation> {
    let headings: BTreeSet<&str> =
        plan.lines().filter_map(|line| line.strip_prefix("### ")).map(str::trim).collect();
    let missing = tasks.iter().filter(|task| !headings.contains(task.identifier.as_str()));
    missing
        .map(|task| {
            let message = format!(
                "task `{}` has no `### {}` section describing it (ADR-0011)",
                task.identifier, task.identifier
            );
            Violation::new(plan_file, 0, "plan-section", message)
        })
        .collect()
}

/// Checks the dependency graph across all plans.
#[must_use]
pub fn check_graph(tasks: &[Task]) -> Vec<Violation> {
    assert!(tasks.len() <= TASKS_MAX, "more tasks than the graph checks are bounded for");
    let mut violations = Vec::new();
    let mut index: BTreeMap<&str, usize> = BTreeMap::new();
    for (position, task) in tasks.iter().enumerate() {
        if index.insert(task.identifier.as_str(), position).is_some() {
            let message =
                format!("task id `{}` is used more than once (ADR-0011)", task.identifier);
            violations.push(Violation::new(&task.file, 0, "task-graph", message));
        }
    }
    for task in tasks {
        for dependency in &task.depends_on {
            let found = match index.get(dependency.as_str()) {
                None => Some(format!("depends on `{dependency}`, which does not exist")),
                Some(_) if *dependency == task.identifier => Some("depends on itself".to_owned()),
                Some(&other)
                    if task.passes
                        && !tasks.get(other).is_some_and(|other_task| other_task.passes) =>
                {
                    Some(format!("passes, but its dependency `{dependency}` does not"))
                }
                Some(_) => None,
            };
            if let Some(problem) = found {
                let message = format!("task `{}` {problem} (ADR-0011)", task.identifier);
                violations.push(Violation::new(&task.file, 0, "task-graph", message));
            }
        }
    }
    if violations.is_empty() {
        let ancestors = ancestors(tasks, &index);
        violations.extend(check_cycles(tasks, &ancestors));
        if violations.is_empty() {
            violations.extend(check_disjoint(tasks, &ancestors));
        }
    }
    violations
}

/// For each task, the set of tasks it depends on, directly or not. Breadth-first, bounded by the
/// number of tasks.
fn ancestors(tasks: &[Task], index: &BTreeMap<&str, usize>) -> Vec<BTreeSet<usize>> {
    let direct: Vec<Vec<usize>> = tasks
        .iter()
        .map(|task| {
            task.depends_on
                .iter()
                .filter_map(|dependency| index.get(dependency.as_str()).copied())
                .collect()
        })
        .collect();
    let all: Vec<BTreeSet<usize>> =
        (0..tasks.len()).map(|start| reachable(&direct, start)).collect();
    assert_eq!(all.len(), tasks.len(), "one ancestor set per task");
    all
}

/// The nodes reachable from `start` along `edges`, not counting `start` unless it lies on a
/// cycle. Breadth-first; each round adds at least one node, so it ends within `edges.len()`.
fn reachable(edges: &[Vec<usize>], start: usize) -> BTreeSet<usize> {
    let mut seen = BTreeSet::new();
    let mut frontier = edges.get(start).cloned().unwrap_or_default();
    let mut exhausted = frontier.is_empty();
    for _ in 0..=edges.len() {
        if exhausted {
            break;
        }
        let next: Vec<usize> = frontier
            .into_iter()
            .filter(|&node| seen.insert(node))
            .flat_map(|node| edges.get(node).into_iter().flatten().copied())
            .collect();
        exhausted = next.is_empty();
        frontier = next;
    }
    assert!(exhausted, "the search ends within one round per node");
    assert!(seen.len() <= edges.len(), "only known nodes are reachable");
    seen
}

/// One violation per task that is among its own `ancestors`: it depends on itself.
fn check_cycles(tasks: &[Task], ancestors: &[BTreeSet<usize>]) -> Vec<Violation> {
    let cyclic = tasks
        .iter()
        .zip(ancestors)
        .enumerate()
        .filter(|(position, (_, set))| set.contains(position));
    cyclic
        .map(|(_, (task, _))| {
            let message =
                format!("task `{}` depends on itself through a cycle (ADR-0011)", task.identifier);
            Violation::new(&task.file, 0, "task-graph", message)
        })
        .collect()
}

/// Two unfinished tasks that may run at the same time must not share owner paths, or their PRs
/// would conflict (ADR-0011).
fn check_disjoint(tasks: &[Task], ancestors: &[BTreeSet<usize>]) -> Vec<Violation> {
    let mut violations = Vec::new();
    let open: Vec<usize> = (0..tasks.len())
        .filter(|&index| tasks.get(index).is_some_and(|task| !task.passes))
        .collect();
    for (offset, &first) in open.iter().enumerate() {
        for &second in open.iter().skip(offset + 1) {
            let ordered = ancestors.get(first).is_some_and(|set| set.contains(&second))
                || ancestors.get(second).is_some_and(|set| set.contains(&first));
            let (Some(task_first), Some(task_second)) = (tasks.get(first), tasks.get(second))
            else {
                unreachable!("positions come from the task list");
            };
            let shared = task_first
                .owner_paths
                .iter()
                .find(|path| task_second.owner_paths.iter().any(|other| overlaps(path, other)));
            if let (false, Some(path)) = (ordered, shared) {
                let message = format!(
                    "tasks `{}` and `{}` can run at the same time but both own `{path}`; make one \
                     depend on the other, or split the path (ADR-0011)",
                    task_first.identifier, task_second.identifier
                );
                violations.push(Violation::new(&task_second.file, 0, "task-owner-paths", message));
            }
        }
    }
    violations
}

/// True if one path is the other or lies inside it.
#[must_use]
pub fn overlaps(first: &str, second: &str) -> bool {
    let inside = |path: &str, directory: &str| {
        path.strip_prefix(directory).is_some_and(|rest| rest.starts_with('/'))
    };
    first == second || inside(first, second) || inside(second, first)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::{Stage, Task, check_graph, check_sections, overlaps, parse_tasks};
    use crate::tidy::Violation;

    /// Task `task_id`, which does not pass yet.
    fn task(task_id: &str, depends_on: &[&str], owner_paths: &[&str]) -> Task {
        Task {
            identifier: task_id.to_owned(),
            title: format!("Task {task_id}"),
            depends_on: depends_on.iter().map(|&dependency| dependency.to_owned()).collect(),
            owner_paths: owner_paths.iter().map(|&p| p.to_owned()).collect(),
            acceptance: vec![format!("tests::{task_id}")],
            passes: false,
            file: PathBuf::from("tasks.json"),
            active: true,
        }
    }

    /// Task `task_id`, which passes.
    fn passing(task_id: &str, depends_on: &[&str], owner_paths: &[&str]) -> Task {
        Task { passes: true, ..task(task_id, depends_on, owner_paths) }
    }

    fn rules(violations: &[Violation]) -> Vec<&'static str> {
        violations.iter().map(|violation| violation.rule).collect()
    }

    // Goal: a well-formed tasks.json parses into tasks, keeping every field.
    #[test]
    fn valid_tasks_parse() {
        let text = r#"{"tasks": [{"id": "a-1", "title": "First", "depends_on": [],
            "owner_paths": ["crates/x/src/a.rs"], "acceptance": ["x::a"], "passes": false}]}"#;
        let (tasks, violations) = parse_tasks(Path::new("p/tasks.json"), text, Stage::Active);
        assert_eq!(violations, Vec::new());
        let expected = Task {
            title: "First".to_owned(),
            acceptance: vec!["x::a".to_owned()],
            file: PathBuf::from("p/tasks.json"),
            ..task("a-1", &[], &["crates/x/src/a.rs"])
        };
        assert_eq!(tasks, [expected]);
    }

    // Goal: every schema rule rejects a task that breaks it, and says which rule.
    #[test]
    fn schema_errors_are_reported() {
        let good = concat!(
            r#""title": "T", "depends_on": [], "owner_paths": ["a"], "#,
            r#""acceptance": ["t"], "passes": false"#
        );
        let cases = [
            ("[]".to_owned(), "exactly one key"),
            ("{\"tasks\": [], \"x\": 1}".to_owned(), "exactly one key"),
            ("{\"other\": []}".to_owned(), "exactly one key"),
            ("{\"tasks\": [1]}".to_owned(), "not an object"),
            (format!("{{\"tasks\": [{{\"id\": \"A\", {good}}}]}}"), "lowercase"),
            (format!("{{\"tasks\": [{{\"id\": \"-a\", {good}}}]}}"), "lowercase"),
            (format!("{{\"tasks\": [{{\"id\": \"issue-1\", {good}}}]}}"), "names GitHub issues"),
            (format!("{{\"tasks\": [{{\"id\": \"issue-x\", {good}}}]}}"), "names GitHub issues"),
            (format!("{{\"tasks\": [{{{good}, \"id\": \"a\"}}]}}"), "expected exactly"),
            (format!("{{\"tasks\": [{{\"id\": 1, {good}}}]}}"), "`id` must be a string"),
            (
                format!("{{\"tasks\": [{{\"id\": \"a\", {}}}]}}", good.replace("\"T\"", "\" \"")),
                "empty title",
            ),
            (
                format!("{{\"tasks\": [{{\"id\": \"a\", {}}}]}}", good.replace("[\"a\"]", "[]")),
                "at least one",
            ),
            (
                format!(
                    "{{\"tasks\": [{{\"id\": \"a\", {}}}]}}",
                    good.replace("[\"t\"]", "[\"\"]")
                ),
                "non-empty strings",
            ),
            (
                format!(
                    "{{\"tasks\": [{{\"id\": \"a\", {}}}]}}",
                    good.replace("[\"a\"]", "[\"../a\"]")
                ),
                "clean relative",
            ),
            (
                format!("{{\"tasks\": [{{\"id\": \"a\", {}}}]}}", good.replace("false", "\"no\"")),
                "boolean",
            ),
            ("{\"tasks\": [}".to_owned(), "invalid JSON"),
        ];
        for (text, expected) in cases {
            let (tasks, violations) = parse_tasks(Path::new("tasks.json"), &text, Stage::Active);
            assert!(tasks.is_empty(), "{text}: the task is left out");
            assert_eq!(violations.len(), 1, "{text}");
            assert!(violations[0].message.contains(expected), "{text}: {}", violations[0].message);
        }
    }

    // Goal: a task without a `### id` section in plan.md is reported.
    #[test]
    fn plan_sections_are_required() {
        let tasks = [task("a", &[], &["x"]), task("b", &[], &["y"])];
        let violations =
            check_sections(Path::new("plan.md"), "# Plan\n### a\ntext\n## b\n", &tasks);
        assert_eq!(rules(&violations), ["plan-section"]);
        assert!(violations[0].message.contains("`b`"), "the missing task is named");
    }

    // Goal: duplicates, unknown or self dependencies, cycles and inconsistent `passes` are
    // reported; a valid graph is not.
    #[test]
    fn graph_errors_are_reported() {
        let valid = [passing("a", &[], &["x"]), task("b", &["a"], &["x"])];
        assert_eq!(check_graph(&valid), Vec::new());
        let cases: [(Vec<Task>, &str); 5] = [
            (vec![task("a", &[], &["x"]), task("a", &[], &["y"])], "more than once"),
            (vec![task("a", &["z"], &["x"])], "does not exist"),
            (vec![task("a", &["a"], &["x"])], "depends on itself"),
            (vec![task("a", &["b"], &["x"]), task("b", &["a"], &["y"])], "cycle"),
            (vec![task("a", &[], &["x"]), passing("b", &["a"], &["y"])], "does not"),
        ];
        for (tasks, expected) in cases {
            let violations = check_graph(&tasks);
            assert!(!violations.is_empty(), "{expected}: reported");
            assert!(
                violations.iter().all(|violation| violation.message.contains(expected)),
                "{expected}: {violations:?}"
            );
        }
    }

    // Goal: tasks that can run concurrently must own disjoint paths; ordered or finished tasks
    // may share them.
    #[test]
    fn concurrent_tasks_own_disjoint_paths() {
        let concurrent =
            [task("a", &[], &["crates/x/src"]), task("b", &[], &["crates/x/src/b.rs"])];
        assert_eq!(rules(&check_graph(&concurrent)), ["task-owner-paths"]);
        let ordered = [
            task("a", &[], &["crates/x"]),
            task("b", &[], &["y"]),
            task("c", &["b", "a"], &["crates/x"]),
        ];
        assert_eq!(check_graph(&ordered), Vec::new());
        let finished = [passing("a", &[], &["crates/x"]), task("b", &[], &["crates/x"])];
        assert_eq!(check_graph(&finished), Vec::new());
    }

    // Goal: plans load from disk, and incomplete plan directories and unfinished completed
    // plans are reported. Method: a fixture tree with one good plan and two broken ones.
    #[test]
    fn plans_load_from_disk() {
        let root = env::temp_dir().join(format!("nami-plans-{}", process::id()));
        let plans = root.join(super::PLANS_DIRECTORY);
        let good = r#"{"tasks": [{"id": "a", "title": "A", "depends_on": [],
            "owner_paths": ["x"], "acceptance": ["t"], "passes": false}]}"#;
        for (name, tasks_json, plan_md) in [
            ("active/good", Some(good), Some("### a\n")),
            ("active/no-tasks", None, Some("# Plan\n")),
            (
                "completed/open",
                Some(&good.replace("\"a\"", "\"b\"").replace("\"x\"", "\"y\"")),
                Some("### b\n"),
            ),
        ] {
            let directory = plans.join(name);
            fs::create_dir_all(&directory).unwrap();
            if let Some(tasks) = tasks_json {
                fs::write(directory.join("tasks.json"), tasks).unwrap();
            }
            if let Some(plan) = plan_md {
                fs::write(directory.join("plan.md"), plan).unwrap();
            }
        }
        let (tasks, violations) = super::load(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
        let ids: Vec<(&str, bool)> =
            tasks.iter().map(|task| (task.identifier.as_str(), task.active)).collect();
        assert_eq!(ids, [("a", true), ("b", false)]);
        assert_eq!(rules(&violations), ["plan-files", "plan-stage"]);
        assert_eq!(
            super::check(Path::new("/nonexistent")).unwrap(),
            Vec::new(),
            "no plans is fine"
        );
    }

    // Goal: path overlap means equality or containment by whole components.
    #[test]
    fn overlap_is_by_whole_components() {
        assert!(overlaps("a/b", "a/b"), "equal");
        assert!(overlaps("a", "a/b"), "directory contains file");
        assert!(overlaps("a/b/c", "a"), "file inside directory");
        assert!(!overlaps("a/bc", "a/b"), "a shared prefix is not containment");
        assert!(!overlaps("a", "b"), "unrelated");
    }
}
