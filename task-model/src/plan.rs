//! Plans and their `tasks.json` files (ADR-0011): loading.
//!
//! Layout: `docs/exec-plans/{active,completed}/<plan>/plan.md` and `tasks.json`. Each task has
//! a `### <task-id>` section in its `plan.md` with the details a worker needs; the JSON holds
//! only the fields that tools read, so that agents have little reason to edit it.
//!
//! The loader reports what keeps it from loading a task as a [`Problem`], with the tidy rule
//! that names it. The other plan rules, and the rule that a task's ID does not name an issue
//! (ADR-0021), are xtask's (`xtask/src/task/plan.rs`), which turns these problems into tidy
//! violations: tidy runs them on every plan before it reaches `main`.

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::json::{self, Value};

/// Where plans live, relative to the workspace root.
pub const PLANS_DIRECTORY: &str = "docs/exec-plans";

/// The fields of a task, in the order the schema lists them (ADR-0011).
const TASK_FIELDS: [&str; 6] = ["id", "title", "depends_on", "owner_paths", "acceptance", "passes"];

/// One entry of a plan's `tasks.json`: work that one session claims and whose own PR sets
/// `passes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Unique identifier: lowercase letters, digits and dashes.
    pub identifier: String,
    /// A one-line summary, never blank, which `task ready` and `task status` print beside the
    /// ID.
    pub title: String,
    /// Tasks that must pass first.
    pub depends_on: Vec<String>,
    /// Files and directories the task may touch.
    pub owner_paths: Vec<String>,
    /// Test names that must pass before the task's own PR may set `passes`.
    pub acceptance: Vec<String>,
    /// Set to true only by the task's own PR, with its tests passing (ADR-20261129-1827).
    pub passes: bool,
    /// The `tasks.json` holding the task, relative to the workspace root.
    pub file: PathBuf,
    /// True for plans under `active/`.
    pub active: bool,
}

/// What kept the loader from loading a plan or a task, as tidy reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The file or plan directory, relative to the workspace root.
    pub file: PathBuf,
    /// One-based line number, or 0 for the whole file.
    pub line: u32,
    /// The tidy rule that reports it: `plan-files` or `tasks-json`.
    pub rule: &'static str,
    /// What is wrong and how to fix it.
    pub message: String,
}

impl Problem {
    /// A problem of `rule` at `line` of `file`.
    fn new(file: &Path, line: u32, rule: &'static str, message: impl Into<String>) -> Self {
        assert!(["plan-files", "tasks-json"].contains(&rule), "a loader rule: {rule}");
        let problem = Self { file: file.to_path_buf(), line, rule, message: message.into() };
        assert!(!problem.message.is_empty(), "a problem says what is wrong");
        problem
    }
}

/// Where a plan lies: under `active/` or under `completed/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Under `active/`: its tasks are being worked on.
    Active,
    /// Under `completed/`: every task passes.
    Completed,
}

/// Loads every plan under `root`, active plans first, each stage's plans in name order. Returns
/// the tasks that parsed, and the problems that kept others from loading.
///
/// # Errors
///
/// Returns an error if a plan directory or file cannot be read.
pub fn load(root: &Path) -> io::Result<(Vec<Task>, Vec<Problem>)> {
    let mut tasks = Vec::new();
    let mut problems = Vec::new();
    for (directory, stage) in [("active", Stage::Active), ("completed", Stage::Completed)] {
        let stage_directory = root.join(PLANS_DIRECTORY).join(directory);
        if !stage_directory.is_dir() {
            continue;
        }
        let mut plans: Vec<PathBuf> = fs::read_dir(&stage_directory)?
            .map(|entry| entry.map(|found| found.path()))
            .collect::<io::Result<_>>()?;
        plans.sort();
        for plan in plans.iter().filter(|path| path.is_dir()) {
            let relative = plan.strip_prefix(root).expect("plans lie below the root");
            let (plan_tasks, plan_problems) = load_plan(root, relative, stage)?;
            tasks.extend(plan_tasks);
            problems.extend(plan_problems);
        }
    }
    assert!(tasks.iter().all(|task| task.file.is_relative()), "task files are relative");
    Ok((tasks, problems))
}

/// Loads the plan directory `relative` under `root`, which lies under `stage`'s directory: its
/// tasks, and the problems found.
fn load_plan(root: &Path, relative: &Path, stage: Stage) -> io::Result<(Vec<Task>, Vec<Problem>)> {
    let tasks_file = relative.join("tasks.json");
    let plan_file = relative.join("plan.md");
    if !root.join(&tasks_file).is_file() || !root.join(&plan_file).is_file() {
        let message = "a plan directory needs both plan.md and tasks.json (ADR-0011)";
        return Ok((Vec::new(), vec![Problem::new(relative, 0, "plan-files", message)]));
    }
    let text = fs::read_to_string(root.join(&tasks_file))?;
    Ok(parse_tasks(&tasks_file, &text, stage))
}

/// Parses one `tasks.json` of a plan at `stage`. Tasks with schema errors are reported and
/// left out.
#[must_use]
pub fn parse_tasks(relative: &Path, text: &str, stage: Stage) -> (Vec<Task>, Vec<Problem>) {
    let active = stage == Stage::Active;
    let document = match json::parse(text) {
        Ok(document) => document,
        Err(error) => {
            let message = format!("invalid JSON: {}", error.message);
            return (Vec::new(), vec![Problem::new(relative, error.line, "tasks-json", message)]);
        }
    };
    let entries = match document.as_object() {
        Some([(key, Value::Array(entries))]) if key == "tasks" => entries,
        _ => {
            let message = "tasks.json must be an object with exactly one key, `tasks`, holding \
                           an array (ADR-0011)";
            return (Vec::new(), vec![Problem::new(relative, 1, "tasks-json", message)]);
        }
    };
    let mut tasks = Vec::new();
    let mut problems = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        match task_from_json(entry) {
            Ok(fields) => tasks.push(Task { file: relative.to_path_buf(), active, ..fields }),
            Err(problem) => {
                let message = format!("task #{}: {problem} (ADR-0011)", position + 1);
                problems.push(Problem::new(relative, 0, "tasks-json", message));
            }
        }
    }
    assert_eq!(tasks.len() + problems.len(), entries.len(), "each entry loads or is reported");
    (tasks, problems)
}

/// Parses one entry of the `tasks` array, or says what is wrong with it.
///
/// The entry needs exactly the fields of a task, a valid ID, a title that is not blank, at
/// least one owner path and one acceptance test, and only clean relative owner paths.
fn task_from_json(entry: &Value) -> Result<Task, String> {
    let members = entry.as_object().ok_or_else(|| format!("is {}, not an object", entry.kind()))?;
    let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
    if names != TASK_FIELDS {
        return Err(format!("has the fields {names:?}; expected exactly {TASK_FIELDS:?}"));
    }
    let task_id = string_field(entry, "id")?;
    if !is_valid_id(&task_id) {
        return Err(format!("id `{task_id}` must be lowercase letters, digits and dashes"));
    }
    let task = Task {
        title: string_field(entry, "title")?,
        depends_on: string_list(entry, "depends_on")?,
        owner_paths: string_list(entry, "owner_paths")?,
        acceptance: string_list(entry, "acceptance")?,
        passes: entry.get("passes").and_then(Value::as_bool).ok_or("`passes` must be a boolean")?,
        file: PathBuf::new(),
        active: true,
        identifier: task_id,
    };
    if task.title.trim().is_empty() {
        return Err(format!("`{}` has an empty title", task.identifier));
    }
    if task.owner_paths.is_empty() || task.acceptance.is_empty() {
        return Err(format!(
            "`{}` needs at least one owner path and one acceptance test",
            task.identifier
        ));
    }
    if let Some(path) = task.owner_paths.iter().find(|path| !is_clean_relative(path)) {
        return Err(format!(
            "`{}` has owner path `{path}`, which is not a clean relative path",
            task.identifier
        ));
    }
    Ok(task)
}

/// A task ID: lowercase letters, digits and dashes, not starting with a dash.
#[must_use]
pub fn is_valid_id(task_id: &str) -> bool {
    let allowed = task_id
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    !task_id.is_empty() && allowed && !task_id.starts_with('-')
}

/// The field `name` of a task entry, which must be a string; the field list is checked first.
fn string_field(entry: &Value, name: &str) -> Result<String, String> {
    let value = entry.get(name).expect("the field list was checked");
    value.as_str().map(str::to_owned).ok_or_else(|| format!("`{name}` must be a string"))
}

/// The field `name` of a task entry, which must be an array of non-empty strings.
fn string_list(entry: &Value, name: &str) -> Result<Vec<String>, String> {
    let array = entry.get(name).and_then(Value::as_array);
    let items = array.ok_or_else(|| format!("`{name}` must be an array of strings"))?;
    let strings: Option<Vec<String>> = items
        .iter()
        .map(|item| item.as_str().filter(|text| !text.is_empty()).map(str::to_owned))
        .collect();
    strings.ok_or_else(|| format!("`{name}` must hold only non-empty strings"))
}

/// A relative path without `.`, `..`, empty components or a trailing slash.
fn is_clean_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::{Problem, Stage, Task, is_valid_id, parse_tasks};

    fn rules(problems: &[Problem]) -> Vec<&'static str> {
        problems.iter().map(|problem| problem.rule).collect()
    }

    // Goal: a well-formed tasks.json parses into tasks, keeping every field, and its stage.
    #[test]
    fn valid_tasks_parse() {
        let text = r#"{"tasks": [{"id": "a-1", "title": "First", "depends_on": ["b"],
            "owner_paths": ["crates/x/src/a.rs"], "acceptance": ["x::a"], "passes": true}]}"#;
        let (tasks, problems) = parse_tasks(Path::new("p/tasks.json"), text, Stage::Completed);
        assert_eq!(problems, Vec::new());
        let expected = Task {
            identifier: "a-1".to_owned(),
            title: "First".to_owned(),
            depends_on: vec!["b".to_owned()],
            owner_paths: vec!["crates/x/src/a.rs".to_owned()],
            acceptance: vec!["x::a".to_owned()],
            passes: true,
            file: PathBuf::from("p/tasks.json"),
            active: false,
        };
        assert_eq!(tasks, [expected]);
    }

    // Goal: every schema rule rejects a task that breaks it, says which rule, and leaves the
    // task out; an ID that names an issue loads here, since that rule is xtask's.
    #[test]
    fn schema_errors_are_reported() {
        let good = concat!(
            r#""title": "T", "depends_on": [], "owner_paths": ["a"], "#,
            r#""acceptance": ["t"], "passes": false"#
        );
        let entry = |fields: &str| format!("{{\"tasks\": [{{{fields}}}]}}");
        let cases = [
            ("[]".to_owned(), "exactly one key", 1),
            ("{\"tasks\": [1]}".to_owned(), "not an object", 0),
            (entry(&format!("\"id\": \"A\", {good}")), "lowercase", 0),
            (entry(&format!("\"id\": \"-a\", {good}")), "lowercase", 0),
            (entry(&format!("{good}, \"id\": \"a\"")), "expected exactly", 0),
            (entry(&format!("\"id\": 1, {good}")), "`id` must be a string", 0),
            (entry(&format!("\"id\": \"a\", {}", good.replace("\"T\"", "\" \""))), "empty", 0),
            (entry(&format!("\"id\": \"a\", {}", good.replace("[\"a\"]", "[]"))), "at least", 0),
            (
                entry(&format!("\"id\": \"a\", {}", good.replace("[\"t\"]", "[\"\"]"))),
                "non-empty",
                0,
            ),
            (
                entry(&format!("\"id\": \"a\", {}", good.replace("[\"a\"]", "[\"../a\"]"))),
                "clean",
                0,
            ),
            (entry(&format!("\"id\": \"a\", {}", good.replace("false", "\"no\""))), "boolean", 0),
            ("{\"tasks\": [\n}".to_owned(), "invalid JSON", 2),
        ];
        for (text, expected, line) in cases {
            let (tasks, problems) = parse_tasks(Path::new("tasks.json"), &text, Stage::Active);
            assert!(tasks.is_empty(), "{text}: the task is left out");
            assert_eq!(rules(&problems), ["tasks-json"], "{text}");
            assert!(problems[0].message.contains(expected), "{text}: {}", problems[0].message);
            assert_eq!(problems[0].line, line, "{text}");
        }
        let issue = entry(&format!("\"id\": \"issue-1\", {good}"));
        let (tasks, problems) = parse_tasks(Path::new("tasks.json"), &issue, Stage::Active);
        assert_eq!((tasks.len(), problems), (1, Vec::new()), "xtask checks the issue prefix");
    }

    // Goal: a task ID is lowercase letters, digits and dashes, and does not start with a dash.
    #[test]
    fn ids_are_lowercase_words() {
        for valid in ["a", "a-1", "m0-scaffold", "1"] {
            assert!(is_valid_id(valid), "{valid}");
        }
        for invalid in ["", "-a", "A", "a_b", "a/b", "a b", "é"] {
            assert!(!is_valid_id(invalid), "{invalid}");
        }
    }

    // Goal: plans load from disk in stage and name order, with no plan-stage or graph rule, and
    // an incomplete plan directory is reported. Method: a fixture tree with two good plans, one
    // of them a completed plan with an open task, and a broken one.
    #[test]
    fn plans_load_from_disk() {
        let root = env::temp_dir().join(format!("nami-task-model-plans-{}", process::id()));
        let plans = root.join(super::PLANS_DIRECTORY);
        let good = r#"{"tasks": [{"id": "a", "title": "A", "depends_on": ["z"],
            "owner_paths": ["x"], "acceptance": ["t"], "passes": false}]}"#;
        for (name, tasks_json, plan_md) in [
            ("completed/open", Some(&good.replace("\"a\"", "\"b\"")), Some("### b\n")),
            ("active/no-plan", Some(&good.replace("\"a\"", "\"c\"")), None),
            ("active/good", Some(&good.to_owned()), Some("# Plan\n")),
        ] {
            let directory = plans.join(name);
            fs::create_dir_all(&directory).expect("the temporary directory is writable");
            if let Some(tasks) = tasks_json {
                fs::write(directory.join("tasks.json"), tasks).expect("writable");
            }
            if let Some(plan) = plan_md {
                fs::write(directory.join("plan.md"), plan).expect("writable");
            }
        }
        let loaded = super::load(&root);
        fs::remove_dir_all(&root).expect("cleanup");
        let (tasks, problems) = loaded.expect("the plans are readable");
        let ids: Vec<(&str, bool)> =
            tasks.iter().map(|task| (task.identifier.as_str(), task.active)).collect();
        assert_eq!(ids, [("a", true), ("b", false)]);
        assert_eq!(rules(&problems), ["plan-files"]);
        assert_eq!(problems[0].file, Path::new("docs/exec-plans/active/no-plan"));
        let none = super::load(Path::new("/nonexistent")).expect("no plans is no error");
        assert_eq!(none, (Vec::new(), Vec::new()), "no plans is fine");
    }
}
