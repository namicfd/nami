//! The board model: every task, those of completed plans included, with the state that
//! `task_model` computes, as `cargo xtask task status` shows it for the active plans.
//!
//! [`Board::read`] lists the claims on the remote and loads the plans, both through `task_model`,
//! so that done, claimed, ready and blocked are what `status` computes. Which branches a blocked
//! task can stack on is worked out here, by the rule that `status` applies: every dependency it
//! waits for is claimed. A plan whose `tasks.json` lists no task is left out.
//!
//! [`to_json`] writes a board for `taskui state`, and [`from_json`] reads it back.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use task_model::claims::{self, Checkout, Claim};
use task_model::json::{self, Value};
use task_model::plan::{self, Task};
use task_model::{State, states};

/// Plans with their tasks.
///
/// The plans of one stage, active or completed, have different names, task IDs are unique, every
/// dependency is a task of the board, and the dependencies form no cycle: [`Board::new`] refuses
/// any other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    /// The plans, in the order given.
    plans: Vec<Plan>,
}

/// One plan and its tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The name of the plan's directory.
    pub name: String,
    /// True for a plan under `active/`, false for one under `completed/`.
    pub active: bool,
    /// The plan's tasks, in the order of its `tasks.json`.
    pub tasks: Vec<PlanTask>,
}

/// One task of a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTask {
    /// The task's ID, unique on the board.
    pub identifier: String,
    /// The one-line title.
    pub title: String,
    /// The IDs of the tasks that must pass first.
    pub depends_on: Vec<String>,
    /// Where the task stands.
    pub state: TaskState,
    /// The files and directories that the task may touch.
    pub owner_paths: Vec<String>,
    /// The names of its acceptance tests.
    pub acceptance: Vec<String>,
    /// The text below its `### <id>` heading in `plan.md`, up to the next heading of that level
    /// or a higher one.
    pub section: String,
}

/// Where a task stands: [`State`], with the holder's session and the branches to stack on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskState {
    /// It passes.
    Done,
    /// Someone holds it.
    Claimed(Holding),
    /// Its dependencies pass and nobody holds it.
    Ready,
    /// It waits for dependencies.
    Blocked {
        /// The IDs of the dependencies that do not pass yet.
        waiting: Vec<String>,
        /// The branches it can stack on, one per task in `waiting`; empty unless all of those
        /// are claimed.
        can_stack_on: Vec<String>,
    },
}

/// Who holds a claimed task, and since when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holding {
    /// The agent that the claim names, or the claim's whole text if it names none.
    pub holder: String,
    /// The session that the claim names, if any.
    pub session: Option<String>,
    /// When it was claimed, in strict ISO 8601.
    pub claimed_at: String,
    /// The same time relative to when the claims were listed, such as `2 hours ago`.
    pub age: String,
    /// The tip of the claim's branch on the remote.
    pub tip: String,
}

impl Board {
    /// The board of `plans`.
    ///
    /// # Errors
    ///
    /// When two plans of one stage share a name, two tasks share an ID, or a dependency is unknown
    /// or part of a cycle.
    pub fn new(plans: Vec<Plan>) -> Result<Self> {
        let mut named = BTreeSet::new();
        for plan in &plans {
            let name = plan.name.as_str();
            ensure!(named.insert((plan.active, name)), "two plans of one stage are named `{name}`");
        }
        let mut known = BTreeSet::new();
        for task in plans.iter().flat_map(|plan| &plan.tasks) {
            let task_id = task.identifier.as_str();
            ensure!(known.insert(task_id), "the task id `{task_id}` is used more than once");
        }
        for task in plans.iter().flat_map(|plan| &plan.tasks) {
            let unknown = task.depends_on.iter().find(|other| !known.contains(other.as_str()));
            if let Some(dependency) = unknown {
                bail!("`{}` depends on `{dependency}`, which does not exist", task.identifier);
            }
        }
        let _: BTreeMap<&str, u32> = depths_of(&plans)?;
        Ok(Self { plans })
    }

    /// The board of the plans in `checkout` and the claims on `remote`, which it fetches.
    ///
    /// # Errors
    ///
    /// When git cannot list the claims, or as [`Board::load`].
    pub fn read(checkout: Checkout<'_>, remote: &str) -> Result<Self> {
        let found = claims::list(checkout, remote)
            .map_err(|error| anyhow!("cannot list the claims on `{remote}`: {error}"))?;
        Self::load(checkout.root, &found.claims)
    }

    /// The board of the plans below `root` that have a task, with `claims`.
    ///
    /// # Errors
    ///
    /// When a plan cannot be read or does not load, a task has no section in its `plan.md`, or as
    /// [`Board::new`]. The other rules on plans, such as that a completed plan has no open task,
    /// are xtask's, and tidy checks them.
    pub fn load(root: &Path, claims: &[Claim]) -> Result<Self> {
        let (tasks, problems) = plan::load(root).context("cannot read the plans")?;
        if !problems.is_empty() {
            let lines: Vec<String> = problems
                .iter()
                .map(|problem| format!("{}: {}", problem.file.display(), problem.message))
                .collect();
            bail!("the plans have problems:\n{}", lines.join("\n"));
        }
        let task_states = states(&tasks, claims);
        let claimed: BTreeSet<&str> = claims.iter().map(|claim| claim.task.as_str()).collect();
        let mut plans = Vec::new();
        let mut rest = task_states.into_iter();
        // The loader returns the tasks of one plan together.
        for group in tasks.chunk_by(|left, right| left.file == right.file) {
            let plan_states = rest.by_ref().take(group.len());
            let named: Vec<TaskState> =
                plan_states.map(|state| TaskState::new(state, &claimed)).collect();
            plans.push(Plan::load(root, group, named)?);
        }
        assert!(rest.next().is_none(), "each state belongs to a task of one plan");
        Self::new(plans)
    }

    /// The plans, in the order they were given.
    #[must_use]
    pub fn plans(&self) -> &[Plan] {
        &self.plans
    }

    /// The IDs of the tasks in the chain of `task`: itself, every task that it depends on, directly
    /// or through others, and every task that depends on it so. Empty if the board has no such
    /// task.
    #[must_use]
    pub fn chain(&self, task: &str) -> BTreeSet<&str> {
        let depths = self.depths();
        let mut tasks: Vec<&PlanTask> = self.plans.iter().flat_map(|plan| &plan.tasks).collect();
        tasks.sort_by_key(|other| depths.get(other.identifier.as_str()));
        let start = depths.get_key_value(task).map(|(&name, _)| name);
        // By depth, a task comes after its dependencies, so one pass each way finds them all.
        let mut needed: BTreeSet<&str> = start.into_iter().collect();
        for other in tasks.iter().rev() {
            if needed.contains(other.identifier.as_str()) {
                needed.extend(other.depends_on.iter().map(String::as_str));
            }
        }
        let mut chain: BTreeSet<&str> = start.into_iter().collect();
        for other in &tasks {
            if other.depends_on.iter().any(|dependency| chain.contains(dependency.as_str())) {
                // #[gamma::skip(bool_expr.negate, reason = "the result is dropped")]
                let _: bool = chain.insert(&other.identifier);
            }
        }
        chain.append(&mut needed);
        assert_eq!(chain.contains(task), start.is_some(), "a task is in its own chain");
        chain
    }

    /// The IDs of the tasks to look at now: the claimed and the ready ones, and the next layer
    /// after them, which is each blocked task that waits only for such tasks.
    #[must_use]
    pub fn current(&self) -> BTreeSet<&str> {
        let tasks = || self.plans.iter().flat_map(|plan| &plan.tasks);
        let open: BTreeSet<&str> = tasks()
            .filter(|task| matches!(task.state, TaskState::Claimed(_) | TaskState::Ready))
            .map(|task| task.identifier.as_str())
            .collect();
        let next = tasks().filter(|task| match &task.state {
            TaskState::Blocked { waiting, .. } => {
                waiting.iter().all(|other| open.contains(other.as_str()))
            }
            TaskState::Done | TaskState::Claimed(_) | TaskState::Ready => false,
        });
        open.iter().copied().chain(next.map(|task| task.identifier.as_str())).collect()
    }

    /// The IDs along the longest chain of unfinished tasks, each a dependency of the next. Of
    /// chains of one length, it is the one whose last task has the first ID, and so on back along
    /// the chain. Empty if every task is done.
    #[must_use]
    pub fn critical_path(&self) -> Vec<&str> {
        let depths = self.depths();
        let every = self.plans.iter().flat_map(|plan| &plan.tasks);
        let mut tasks: Vec<&PlanTask> =
            every.filter(|task| !matches!(task.state, TaskState::Done)).collect();
        tasks.sort_by_key(|task| depths.get(task.identifier.as_str()));
        // Each task's place on the longest chain that ends with it, from one, and the task before
        // it there. By depth, a task comes after its dependencies.
        let mut places: BTreeMap<&str, (u32, Option<&str>)> = BTreeMap::new();
        for task in &tasks {
            let before = longest(&places, task.depends_on.iter().map(String::as_str));
            // #[gamma::skip(literal.int_increment, reason = "places are only compared")]
            let place = before.map_or(1, |(place, _)| place + 1);
            let _: Option<(u32, Option<&str>)> =
                places.insert(&task.identifier, (place, before.map(|(_, name)| name)));
        }
        let mut last = longest(&places, places.keys().copied()).map(|(_, name)| name);
        let mut path = Vec::new();
        // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "the path ended")]
        for _ in 0..places.len() {
            // #[gamma::skip(loop.break_to_continue, reason = "no later round finds a task")]
            let Some(name) = last else { break };
            path.push(name);
            last = places.get(name).and_then(|&(_, before)| before);
        }
        assert!(last.is_none(), "a chain has at most every task");
        path.reverse();
        path
    }

    /// The IDs of the tasks whose ID or title holds `text`, in upper or lower case.
    #[must_use]
    pub fn matching(&self, text: &str) -> BTreeSet<&str> {
        let wanted = text.to_lowercase();
        let holds = |field: &str| field.to_lowercase().contains(&wanted);
        let tasks = self.plans.iter().flat_map(|plan| &plan.tasks);
        tasks
            .filter(|task| holds(&task.identifier) || holds(&task.title))
            .map(|task| task.identifier.as_str())
            .collect()
    }

    /// The board of only the tasks in `shown`, with every plan and the dependencies between those
    /// tasks. A blocked task still names every task that it waits for.
    #[must_use]
    pub fn only(&self, shown: &BTreeSet<String>) -> Self {
        let mut plans = self.plans.clone();
        for plan in &mut plans {
            plan.tasks.retain(|task| shown.contains(&task.identifier));
            for task in &mut plan.tasks {
                task.depends_on.retain(|other| shown.contains(other));
            }
        }
        Self::new(plans).expect("a part of a board is a board")
    }

    /// The IDs of the tasks that are new since the board `before` or differ from what they were
    /// there. A claim's age, which grows by itself, and its time and its branch's tip, which a push
    /// of its holder can move, do not count.
    #[must_use]
    pub fn changed_since(&self, before: &Self) -> BTreeSet<&str> {
        let tasks = before.plans.iter().flat_map(|plan| &plan.tasks);
        let old: BTreeMap<&str, PlanTask> =
            tasks.map(|task| (task.identifier.as_str(), task.lasting())).collect();
        let now = self.plans.iter().flat_map(|plan| &plan.tasks);
        now.filter(|task| old.get(task.identifier.as_str()) != Some(&task.lasting()))
            .map(|task| task.identifier.as_str())
            .collect()
    }

    /// Each task's depth in the dependency graph, by ID: zero without dependencies, else one more
    /// than its deepest dependency.
    #[must_use]
    pub fn depths(&self) -> BTreeMap<&str, u32> {
        depths_of(&self.plans).expect("a board's dependencies form no cycle")
    }
}

/// Of `names`, the one with the largest place in `places`, after that place; of several, the first
/// by ID. Names without a place are passed over.
fn longest<'board, Names>(
    places: &BTreeMap<&'board str, (u32, Option<&'board str>)>,
    names: Names,
) -> Option<(u32, &'board str)>
where
    Names: Iterator<Item = &'board str>,
{
    let placed = names.filter_map(|name| places.get(name).map(|&(place, _)| (place, name)));
    let found = placed.max_by(|one, other| one.0.cmp(&other.0).then(other.1.cmp(one.1)));
    assert!(found.is_none_or(|(place, _)| place > 0), "places count from one");
    found
}

/// Each task's depth, as [`Board::depths`] gives it. Every dependency must be a task of `plans`.
///
/// # Errors
///
/// When the dependencies form a cycle.
fn depths_of(plans: &[Plan]) -> Result<BTreeMap<&str, u32>> {
    let mut waiting: Vec<&PlanTask> = plans.iter().flat_map(|plan| &plan.tasks).collect();
    let count = waiting.len();
    let mut depths: BTreeMap<&str, u32> = BTreeMap::new();
    // A round places the tasks whose dependencies are all placed, the deepest of them in the
    // round before, so the round is the depth. Without a cycle each round places a task.
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "it breaks by then")]
    for (depth, _) in (0_u32..).zip(0..count) {
        let (placed, rest): (Vec<&PlanTask>, Vec<&PlanTask>) =
            waiting.into_iter().partition(|task| {
                task.depends_on.iter().all(|dependency| depths.contains_key(dependency.as_str()))
            });
        depths.extend(placed.iter().map(|task| (task.identifier.as_str(), depth)));
        waiting = rest;
        // #[gamma::skip(logical, cond.always_false, loop, reason = "more rounds change nothing")]
        if placed.is_empty() || waiting.is_empty() {
            break;
        }
    }
    if !waiting.is_empty() {
        let stuck: Vec<&str> = waiting.iter().map(|task| task.identifier.as_str()).collect();
        bail!("a cycle of dependencies holds up {}", stuck.join(", "));
    }
    assert_eq!(depths.len(), count, "each task has a depth");
    Ok(depths)
}

impl Plan {
    /// The plan that holds `tasks`, which all come from one `tasks.json` below `root`, with
    /// `task_states` in the same order.
    ///
    /// # Errors
    ///
    /// When its `plan.md` cannot be read or lacks a task's section.
    fn load(root: &Path, tasks: &[Task], task_states: Vec<TaskState>) -> Result<Self> {
        assert_eq!(tasks.len(), task_states.len(), "one state per task");
        // #[gamma::skip(iter.first_to_last, reason = "they share their file and stage")]
        let origin = tasks.first().expect("a group of tasks is never empty");
        let directory = origin.file.parent().and_then(Path::file_name);
        let name = directory.expect("a tasks.json lies in its plan's directory");
        let document = origin.file.with_file_name("plan.md");
        let text = fs::read_to_string(root.join(&document))
            .with_context(|| format!("cannot read {}", document.display()))?;
        let entries = tasks.iter().zip(task_states).map(|(task, state)| {
            let task_id = &task.identifier;
            let section = section_of(&text, task_id).with_context(|| {
                format!("{} has no section `### {task_id}`", document.display())
            })?;
            Ok(PlanTask {
                identifier: task_id.clone(),
                title: task.title.clone(),
                depends_on: task.depends_on.clone(),
                state,
                owner_paths: task.owner_paths.clone(),
                acceptance: task.acceptance.clone(),
                section,
            })
        });
        Ok(Self {
            name: name.to_string_lossy().into_owned(),
            active: origin.active,
            tasks: entries.collect::<Result<_>>()?,
        })
    }
}

/// The text below the heading `### <id>` in `document`, up to the next heading of level one to
/// three, without blank lines around it. `None` without that heading.
///
/// Each line that starts with three backticks, indented or not, opens or closes a code block, in
/// which no line is a heading. Fences of tildes are not seen, nor is a fence's length: a line of
/// three backticks inside a block that four opened closes it.
fn section_of(document: &str, task_id: &str) -> Option<String> {
    assert!(!task_id.is_empty(), "a section is named after a task");
    let mut fenced = false;
    let mut lines: Option<Vec<&str>> = None;
    for line in document.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        // #[gamma::skip(collection.reverse_array, reason = "any mark will do")]
        let heading = !fenced && ["# ", "## ", "### "].iter().any(|mark| line.starts_with(mark));
        if heading && lines.is_some() {
            break;
        }
        if heading && line.strip_prefix("### ").is_some_and(|title| title.trim() == task_id) {
            lines = Some(Vec::new());
        } else if let Some(section) = &mut lines {
            section.push(line);
        } else {
            // The line lies above the section.
        }
    }
    lines.map(|section| section.join("\n").trim().to_owned())
}

impl PlanTask {
    /// The task without what changes though its state does not: its claim's age, time and tip.
    fn lasting(&self) -> Self {
        let mut task = self.clone();
        if let TaskState::Claimed(holding) = &mut task.state {
            holding.age.clear();
            holding.claimed_at.clear();
            holding.tip.clear();
        }
        task
    }
}

impl TaskState {
    /// `state`, with what the board adds to it, where the tasks in `claimed` are claimed.
    fn new(state: State, claimed: &BTreeSet<&str>) -> Self {
        match state {
            State::Done => Self::Done,
            State::Claimed(claim) => Self::Claimed(Holding::new(claim)),
            State::Ready => Self::Ready,
            State::Blocked(waiting) => {
                assert!(!waiting.is_empty(), "a blocked task waits for a dependency");
                let stackable = waiting.iter().all(|task_id| claimed.contains(task_id.as_str()));
                let branches = waiting.iter().filter(|_| stackable);
                let can_stack_on =
                    branches.map(|task_id| format!("{}{task_id}", claims::PREFIX)).collect();
                Self::Blocked { waiting, can_stack_on }
            }
        }
    }
}

impl Holding {
    /// What `claim` records: its holder is lines such as `agent: <name>` and `session: <id>`.
    fn new(claim: Claim) -> Self {
        let field = |name: &str| {
            claim.holder.lines().find_map(|line| line.strip_prefix(name)).map(str::to_owned)
        };
        let session = field("session: ");
        let holder = field("agent: ").unwrap_or_else(|| claim.holder.clone());
        Self { holder, session, claimed_at: claim.claimed_at, age: claim.age, tip: claim.tip }
    }
}

/// `board` as one line of JSON.
#[must_use]
pub fn to_json(board: &Board) -> String {
    let text = object_json(&[("plans", plans_json(board))]) + "\n";
    assert_eq!(text.lines().count(), 1, "the board is one line");
    text
}

/// The plans of `board` as a JSON array.
pub(crate) fn plans_json(board: &Board) -> String {
    let plans: Vec<String> = board.plans.iter().map(plan_json).collect();
    array_json(&plans)
}

/// `plan` as a JSON object.
fn plan_json(plan: &Plan) -> String {
    let tasks: Vec<String> = plan.tasks.iter().map(task_json).collect();
    object_json(&[
        ("name", json::quote(&plan.name)),
        ("active", plan.active.to_string()),
        ("tasks", array_json(&tasks)),
    ])
}

/// `task` as a JSON object.
fn task_json(task: &PlanTask) -> String {
    object_json(&[
        ("id", json::quote(&task.identifier)),
        ("title", json::quote(&task.title)),
        ("depends_on", list_json(&task.depends_on)),
        ("state", state_json(&task.state)),
        ("owner_paths", list_json(&task.owner_paths)),
        ("acceptance", list_json(&task.acceptance)),
        ("section", json::quote(&task.section)),
    ])
}

/// `state` as a JSON object, whose `kind` is the state's name.
fn state_json(state: &TaskState) -> String {
    match state {
        TaskState::Done => object_json(&[("kind", json::quote("done"))]),
        TaskState::Claimed(holding) => {
            let session = holding.session.as_deref();
            object_json(&[
                ("kind", json::quote("claimed")),
                ("holder", json::quote(&holding.holder)),
                ("session", session.map_or_else(|| "null".to_owned(), json::quote)),
                ("claimed_at", json::quote(&holding.claimed_at)),
                ("age", json::quote(&holding.age)),
                ("tip", json::quote(&holding.tip)),
            ])
        }
        TaskState::Ready => object_json(&[("kind", json::quote("ready"))]),
        TaskState::Blocked { waiting, can_stack_on } => object_json(&[
            ("kind", json::quote("blocked")),
            ("waiting", list_json(waiting)),
            ("can_stack_on", list_json(can_stack_on)),
        ]),
    }
}

/// The JSON object of `members`, whose values are JSON already.
pub(crate) fn object_json(members: &[(&str, String)]) -> String {
    let pairs: Vec<String> =
        members.iter().map(|(key, value)| format!("{}: {value}", json::quote(key))).collect();
    format!("{{{}}}", pairs.join(", "))
}

/// The JSON array of `values`, which are JSON already.
fn array_json(values: &[String]) -> String {
    format!("[{}]", values.join(", "))
}

/// `items` as a JSON array of strings.
pub(crate) fn list_json(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| json::quote(item)).collect();
    array_json(&quoted)
}

/// The board that `text`, as [`to_json`] writes it, holds.
///
/// # Errors
///
/// Text that is not JSON, a key that is missing or holds another kind of value, a state of no
/// known kind, or as [`Board::new`].
pub fn from_json(text: &str) -> Result<Board> {
    let document = json::parse(text)
        .map_err(|error| anyhow!("the board's line {}: {}", error.line, error.message))?;
    let plans = array(&document, "plans")?.iter().map(plan_from).collect::<Result<_>>()?;
    Board::new(plans)
}

/// The plan that `value` describes.
fn plan_from(value: &Value) -> Result<Plan> {
    let active = value.get("active").and_then(Value::as_bool);
    Ok(Plan {
        name: string(value, "name")?,
        active: active.context("`active` is not a boolean")?,
        tasks: array(value, "tasks")?.iter().map(task_from).collect::<Result<_>>()?,
    })
}

/// The task that `value` describes.
fn task_from(value: &Value) -> Result<PlanTask> {
    Ok(PlanTask {
        identifier: string(value, "id")?,
        title: string(value, "title")?,
        depends_on: strings(value, "depends_on")?,
        state: state_from(value.get("state").context("a task has no `state`")?)?,
        owner_paths: strings(value, "owner_paths")?,
        acceptance: strings(value, "acceptance")?,
        section: string(value, "section")?,
    })
}

/// The state that `value` describes.
fn state_from(value: &Value) -> Result<TaskState> {
    match string(value, "kind")?.as_str() {
        "done" => Ok(TaskState::Done),
        "claimed" => Ok(TaskState::Claimed(Holding {
            holder: string(value, "holder")?,
            session: match value.get("session") {
                Some(Value::Null) => None,
                _ => Some(string(value, "session")?),
            },
            claimed_at: string(value, "claimed_at")?,
            age: string(value, "age")?,
            tip: string(value, "tip")?,
        })),
        "ready" => Ok(TaskState::Ready),
        "blocked" => Ok(TaskState::Blocked {
            waiting: strings(value, "waiting")?,
            can_stack_on: strings(value, "can_stack_on")?,
        }),
        other => bail!("a task's state is done, claimed, ready or blocked, not `{other}`"),
    }
}

/// The string that `value` holds under `key`.
pub(crate) fn string(value: &Value, key: &str) -> Result<String> {
    let found = value.get(key).and_then(Value::as_str);
    found.map(str::to_owned).with_context(|| format!("`{key}` is not a string"))
}

/// The array that `value` holds under `key`.
fn array<'value>(value: &'value Value, key: &str) -> Result<&'value [Value]> {
    value.get(key).and_then(Value::as_array).with_context(|| format!("`{key}` is not an array"))
}

/// The array of strings that `value` holds under `key`.
pub(crate) fn strings(value: &Value, key: &str) -> Result<Vec<String>> {
    let items = array(value, key)?.iter().map(|item| item.as_str().map(str::to_owned));
    items.collect::<Option<_>>().with_context(|| format!("`{key}` holds more than strings"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::{env, fs, process};

    use task_model::claims::Claim;

    use super::{Board, Holding, Plan, PlanTask, TaskState, from_json, section_of, to_json};

    /// The fixture's `active/alpha/tasks.json`.
    const ALPHA: &str = r#"{"tasks": [
        {"id": "a-done", "title": "Done", "depends_on": ["z-old"],
         "owner_paths": ["x/a"], "acceptance": ["x::a"], "passes": true},
        {"id": "a-held", "title": "Held", "depends_on": ["a-done"],
         "owner_paths": ["x/b", "x/c"], "acceptance": ["x::b", "x::c"], "passes": false},
        {"id": "a-ready", "title": "Ready", "depends_on": ["a-done"],
         "owner_paths": ["x/d"], "acceptance": ["x::d"], "passes": false},
        {"id": "a-stack", "title": "Stack", "depends_on": ["a-done", "a-held"],
         "owner_paths": ["x/e"], "acceptance": ["x::e"], "passes": false}]}"#;

    /// The fixture's `active/beta/tasks.json`.
    const BETA: &str = r#"{"tasks": [
        {"id": "b-bare", "title": "Bare", "depends_on": [],
         "owner_paths": ["y/a"], "acceptance": ["y::a"], "passes": false},
        {"id": "b-both", "title": "Both", "depends_on": ["b-bare", "a-held"],
         "owner_paths": ["y/b"], "acceptance": ["y::b"], "passes": false},
        {"id": "b-mixed", "title": "Mixed", "depends_on": ["a-held", "a-ready"],
         "owner_paths": ["y/c"], "acceptance": ["y::c"], "passes": false}]}"#;

    /// The fixture's `completed/zeta/tasks.json`.
    const ZETA: &str = r#"{"tasks": [
        {"id": "z-old", "title": "Old", "depends_on": [],
         "owner_paths": ["z"], "acceptance": ["z::a"], "passes": true}]}"#;

    /// Strings owned.
    fn owned(items: &[&str]) -> Vec<String> {
        items.iter().map(|&item| item.to_owned()).collect()
    }

    /// A claim on `task` whose claim commit names `holder`.
    fn claim(task: &str, holder: &str) -> Claim {
        Claim {
            task: task.to_owned(),
            holder: holder.to_owned(),
            claimed_at: "2026-12-22T10:00:00Z".to_owned(),
            age: "2 hours ago".to_owned(),
            tip: "f".repeat(40),
        }
    }

    /// The fixture's claims: one with a session, one of a branch without a claim commit, and one
    /// on an issue, which is no task of a plan.
    fn fixture_claims() -> [Claim; 3] {
        [
            claim("a-held", "agent: ada\nsession: s-1"),
            claim("b-bare", "unknown: the branch has no claim commit"),
            claim("issue-7", "agent: eve\nsession: s-2"),
        ]
    }

    /// The board of a fixture tree of three plans, written to a temporary directory that `name`
    /// makes the caller's own, and [`fixture_claims`].
    fn fixture(name: &str) -> Board {
        let root = env::temp_dir().join(format!("nami-taskui-{name}-{}", process::id()));
        for (plan, tasks, document) in [
            (
                "active/alpha",
                ALPHA,
                "# Alpha\n\n### a-done\n\nOne.\n\n### a-held\nTwo \"quoted\".\n\n#### Part\n\n\
                 ```sh\n# no heading\n```\n\n### a-ready\n\n### a-stack\nFour.\n## Notes\nNo.\n",
            ),
            ("active/beta", BETA, "### b-bare\nBare.\n### b-both\nBoth.\n### b-mixed\nMixed.\n"),
            ("completed/zeta", ZETA, "### z-old\nOld.\n"),
        ] {
            let directory = root.join("docs/exec-plans").join(plan);
            fs::create_dir_all(&directory).expect("the temporary directory is writable");
            fs::write(directory.join("tasks.json"), tasks).expect("writable");
            fs::write(directory.join("plan.md"), document).expect("writable");
        }
        let board = Board::load(&root, &fixture_claims());
        fs::remove_dir_all(&root).expect("cleanup");
        board.expect("the fixture's plans are valid")
    }

    // Goal: a board built from plans on disk and claims gives each task the state that a person
    // reads from them: done, claimed with its holder, session and age, ready, and blocked on the
    // named tasks, with the branches to stack on only if all of those are claimed. Method: the
    // states of a fixture of three plans, written out by hand, and one task's other fields.
    #[test]
    fn states_match_a_hand_written_fixture() {
        let board = fixture("states");
        let plans: Vec<(&str, bool)> =
            board.plans().iter().map(|plan| (plan.name.as_str(), plan.active)).collect();
        assert_eq!(plans, [("alpha", true), ("beta", true), ("zeta", false)], "the plans");
        let held = |holder: &str, session: Option<&str>| {
            TaskState::Claimed(Holding {
                holder: holder.to_owned(),
                session: session.map(str::to_owned),
                claimed_at: "2026-12-22T10:00:00Z".to_owned(),
                age: "2 hours ago".to_owned(),
                tip: "f".repeat(40),
            })
        };
        let blocked = |waiting: &[&str], branches: &[&str]| TaskState::Blocked {
            waiting: owned(waiting),
            can_stack_on: owned(branches),
        };
        let expected = [
            ("a-done", TaskState::Done),
            ("a-held", held("ada", Some("s-1"))),
            ("a-ready", TaskState::Ready),
            ("a-stack", blocked(&["a-held"], &["task/a-held"])),
            ("b-bare", held("unknown: the branch has no claim commit", None)),
            ("b-both", blocked(&["b-bare", "a-held"], &["task/b-bare", "task/a-held"])),
            ("b-mixed", blocked(&["a-held", "a-ready"], &[])),
            ("z-old", TaskState::Done),
        ];
        let tasks: Vec<&PlanTask> = board.plans().iter().flat_map(|plan| &plan.tasks).collect();
        let found: Vec<(&str, TaskState)> =
            tasks.iter().map(|task| (task.identifier.as_str(), task.state.clone())).collect();
        assert_eq!(found, expected, "each task's state");
        let whole = PlanTask {
            identifier: "a-held".to_owned(),
            title: "Held".to_owned(),
            depends_on: owned(&["a-done"]),
            state: held("ada", Some("s-1")),
            owner_paths: owned(&["x/b", "x/c"]),
            acceptance: owned(&["x::b", "x::c"]),
            section: "Two \"quoted\".\n\n#### Part\n\n```sh\n# no heading\n```".to_owned(),
        };
        assert_eq!(tasks[1], &whole, "every field of one task");
    }

    // Goal: the JSON holds the whole board: reading it back gives an equal one, with a task in
    // every state, a claim with and one without a session, and text that needs escapes.
    #[test]
    fn the_state_round_trips_through_json() {
        let board = fixture("json");
        let text = to_json(&board);
        assert_eq!(from_json(&text).expect("the written board reads"), board, "{text}");
        let empty = Board::new(Vec::new()).expect("no plan is a board");
        assert_eq!(to_json(&empty), "{\"plans\": []}\n", "the empty board");
        assert_eq!(from_json("{\"plans\": []}").expect("it reads"), empty, "and back");
    }

    // Goal: a board is not read from JSON that lacks a key, holds another kind of value or names
    // an unknown state, and the error says which. Method: spoil the fixture's JSON.
    #[test]
    fn spoiled_json_is_refused() {
        let text = to_json(&fixture("spoiled"));
        for (from, into, expected) in [
            ("{\"plans\"", "{\"plan\"", "`plans` is not an array"),
            ("\"active\": true", "\"active\": 1", "`active` is not a boolean"),
            ("\"title\": \"Done\"", "\"title\": null", "`title` is not a string"),
            ("[\"x/a\"]", "[1]", "`owner_paths` holds more than strings"),
            ("\"kind\": \"ready\"", "\"kind\": \"late\"", "not `late`"),
            ("\"session\": null, ", "", "`session` is not a string"),
            ("{\"plans\"", "", "the board's line 1"),
        ] {
            assert!(text.contains(from), "the fixture's JSON holds {from}");
            let error = from_json(&text.replacen(from, into, 1)).expect_err("it is spoiled");
            assert!(error.to_string().contains(expected), "{from}: {error}");
        }
    }

    /// A plan of tasks, each given by its ID and dependencies.
    fn plan(entries: &[(&str, &[&str])]) -> Vec<Plan> {
        let task = |&(task_id, depends_on): &(&str, &[&str])| PlanTask {
            identifier: task_id.to_owned(),
            title: task_id.to_owned(),
            depends_on: owned(depends_on),
            state: TaskState::Ready,
            owner_paths: Vec::new(),
            acceptance: Vec::new(),
            section: String::new(),
        };
        let tasks = entries.iter().map(task).collect();
        vec![Plan { name: "p".to_owned(), active: true, tasks }]
    }

    // Goal: a board refuses two plans of one stage with one name, which a layout could not tell
    // apart, and takes an active and a completed one.
    #[test]
    fn repeated_plan_names_are_refused() {
        let twice = [plan(&[("a", &[])]), plan(&[("b", &[])])].concat();
        let mut stages = twice.clone();
        let error = Board::new(twice).expect_err("two active plans share a name");
        assert_eq!(error.to_string(), "two plans of one stage are named `p`");
        stages[1].active = false;
        assert_eq!(Board::new(stages).expect("one plan a stage").plans().len(), 2, "both plans");
    }

    // Goal: a board refuses the graphs that have no layers: a repeated ID, an unknown
    // dependency and a cycle, whose error names the tasks it holds up and no other.
    #[test]
    fn broken_graphs_are_refused() {
        for (tasks, expected) in [
            (plan(&[("a", &[]), ("a", &[])]), "the task id `a` is used more than once"),
            (plan(&[("a", &["b"])]), "`a` depends on `b`, which does not exist"),
            (plan(&[("a", &["a"])]), "a cycle of dependencies holds up a"),
            (
                plan(&[("a", &[]), ("b", &["a", "c"]), ("c", &["b"])]),
                "a cycle of dependencies holds up b, c",
            ),
        ] {
            let error = Board::new(tasks).expect_err("the graph is broken");
            assert_eq!(error.to_string(), expected);
        }
    }

    // Goal: plans that do not load, or that lack a task's section, are an error and not a
    // smaller board.
    #[test]
    fn invalid_plans_are_refused() {
        let root = env::temp_dir().join(format!("nami-taskui-invalid-{}", process::id()));
        let directory = root.join("docs/exec-plans/active/p");
        fs::create_dir_all(&directory).expect("the temporary directory is writable");
        fs::write(directory.join("tasks.json"), ZETA).expect("writable");
        let incomplete = Board::load(&root, &[]).map_err(|error| error.to_string());
        fs::write(directory.join("plan.md"), "### other\n").expect("writable");
        let sectionless = Board::load(&root, &[]).map_err(|error| error.to_string());
        fs::remove_dir_all(&root).expect("cleanup");
        let message = incomplete.expect_err("the plan has no plan.md");
        assert!(message.contains("needs both plan.md and tasks.json"), "{message}");
        let file = Path::new("docs/exec-plans/active/p/plan.md");
        let expected = format!("{} has no section `### z-old`", file.display());
        assert_eq!(sectionless, Err(expected), "the task has no section");
    }

    // Goal: a section is found by its exact ID, not a longer one, and a heading between ``` lines
    // does not count.
    #[test]
    fn sections_go_by_the_exact_heading() {
        let document = "### a-long\nLong.\n```\n### a\n```\n### a \nShort.\n";
        assert_eq!(section_of(document, "a"), Some("Short.".to_owned()), "the exact heading");
        assert_eq!(section_of(document, "b"), None, "no such heading");
    }

    // Goal: a task's chain holds what it depends on and what depends on it, through any number of
    // tasks, and neither a sibling nor an unknown task. Method: a diamond with a side branch.
    #[test]
    fn a_chain_goes_both_ways() {
        let task = |name: &str, needs: &[&str]| PlanTask {
            identifier: name.to_owned(),
            title: String::new(),
            depends_on: needs.iter().map(|&other| other.to_owned()).collect(),
            state: TaskState::Ready,
            owner_paths: Vec::new(),
            acceptance: Vec::new(),
            section: String::new(),
        };
        let tasks = vec![
            task("end", &["left", "right"]),
            task("left", &["mid"]),
            task("right", &["mid"]),
            task("mid", &["root"]),
            task("root", &[]),
            task("side", &["root"]),
        ];
        let plan = Plan { name: "p".to_owned(), active: true, tasks };
        let board = Board::new(vec![plan]).expect("a board");
        let chain = |name: &str| board.chain(name).into_iter().collect::<Vec<&str>>();
        assert_eq!(chain("left"), ["end", "left", "mid", "root"], "not `right` beside it");
        assert_eq!(chain("mid"), ["end", "left", "mid", "right", "root"], "not `side`");
        assert_eq!(chain("side"), ["root", "side"], "nothing waits for it");
        assert!(chain("x").is_empty(), "no such task");
    }

    /// A task as [`partly_done`] takes it: its ID, its dependencies, and whether it is done.
    type Entry = (&'static str, &'static [&'static str], bool);

    /// A board of one plan of `entries`. Those that are not done are ready.
    fn partly_done(entries: &[Entry]) -> Board {
        let graph: Vec<(&str, &[&str])> =
            entries.iter().map(|&(name, needs, _)| (name, needs)).collect();
        let mut plans = plan(&graph);
        for (task, &(_, _, done)) in plans[0].tasks.iter_mut().zip(entries) {
            if done {
                task.state = TaskState::Done;
            }
        }
        Board::new(plans).expect("a board")
    }

    // Goal: the critical path is the longest chain of tasks that are not done, in order: a longer
    // chain of done tasks does not count, a done task cuts a chain, and of two chains of one
    // length the one with the first IDs is taken, whatever the tasks' order. Method: boards whose
    // chains are worked out by hand.
    #[test]
    fn the_critical_path_is_the_longest_unfinished_chain() {
        let entries: [Entry; 9] = [
            ("old-1", &[], true),
            ("old-2", &["old-1"], true),
            ("old-3", &["old-2"], true),
            ("tail", &["old-3"], false),
            ("a", &["old-1"], false),
            ("b", &["a"], false),
            ("c", &["b", "a"], false),
            ("x", &[], false),
            ("y", &["x"], false),
        ];
        let board = partly_done(&entries);
        assert_eq!(board.critical_path(), ["a", "b", "c"], "not the longer one of done tasks");
        let mut cut = entries;
        cut[4].2 = true;
        cut[5].2 = true;
        assert_eq!(partly_done(&cut).critical_path(), ["x", "y"], "the longest that is left");
        let mut even: [Entry; 4] =
            [("q", &["p"], false), ("n", &["m"], false), ("p", &[], false), ("m", &[], false)];
        assert_eq!(partly_done(&even).critical_path(), ["m", "n"], "the first by ID");
        even.reverse();
        assert_eq!(partly_done(&even).critical_path(), ["m", "n"], "in any order");
        assert!(partly_done(&[("z", &[], true)]).critical_path().is_empty(), "all is done");
    }

    // Goal: the tasks to look at now are the claimed and ready ones and those that wait only for
    // them: not a done one, and not one that waits for a blocked task too. Method: the fixture,
    // with a task added that waits for a blocked and a claimed one.
    #[test]
    fn the_current_tasks_are_the_open_ones_and_the_next_layer() {
        let mut plans = fixture("current").plans().to_vec();
        let mut later = plans[0].tasks[3].clone();
        "a-later".clone_into(&mut later.identifier);
        later.depends_on = owned(&["a-stack", "a-held"]);
        let waiting = owned(&["a-stack", "a-held"]);
        later.state = TaskState::Blocked { waiting, can_stack_on: Vec::new() };
        plans[0].tasks.push(later);
        let board = Board::new(plans).expect("a board");
        let current: Vec<&str> = board.current().into_iter().collect();
        let expected = ["a-held", "a-ready", "a-stack", "b-bare", "b-both", "b-mixed"];
        assert_eq!(current, expected, "without the done and the later ones");
    }

    /// Who holds `task`, which is claimed.
    fn holding_of(task: &mut PlanTask) -> &mut Holding {
        let TaskState::Claimed(holding) = &mut task.state else {
            unreachable!("`{}` is claimed", task.identifier);
        };
        holding
    }

    // Goal: a task counts as changed if it is new or its state, claim or text differs, and not for
    // its claim's age or its branch's tip. Method: change one thing of the fixture at a time.
    #[test]
    fn a_change_is_more_than_a_claims_age() {
        let before = fixture("changed");
        let changed = |change: &dyn Fn(&mut Vec<PlanTask>)| {
            let mut plans = before.plans().to_vec();
            change(&mut plans[0].tasks);
            let after = Board::new(plans).expect("a board");
            after.changed_since(&before).into_iter().map(str::to_owned).collect::<Vec<String>>()
        };
        let held = |edit: &dyn Fn(&mut Holding)| changed(&|tasks| edit(holding_of(&mut tasks[1])));
        assert!(changed(&|_| ()).is_empty(), "the same board");
        assert!(held(&|holding| "3 hours ago".clone_into(&mut holding.age)).is_empty(), "older");
        assert!(held(&|holding| "0".clone_into(&mut holding.tip)).is_empty(), "a push");
        assert_eq!(held(&|holding| "bob".clone_into(&mut holding.holder)), ["a-held"], "a holder");
        assert_eq!(changed(&|tasks| tasks[2].state = TaskState::Done), ["a-ready"], "a state");
        assert_eq!(changed(&|tasks| tasks[0].section.push('.')), ["a-done"], "the plan's text");
        let grown = changed(&|tasks| {
            let mut new = tasks[2].clone();
            "a-new".clone_into(&mut new.identifier);
            tasks.push(new);
        });
        assert_eq!(grown, ["a-new"], "a new task");
    }

    // Goal: a plan's file that exists but is not text is an error that says what could not be read,
    // not a panic. Method: a byte that UTF-8 never has, first in `tasks.json`, then in `plan.md`.
    #[test]
    fn unreadable_plans_are_refused() {
        let root = env::temp_dir().join(format!("nami-taskui-unreadable-{}", process::id()));
        let directory = root.join("docs/exec-plans/active/p");
        fs::create_dir_all(&directory).expect("the temporary directory is writable");
        fs::write(directory.join("tasks.json"), [0xFF]).expect("writable");
        fs::write(directory.join("plan.md"), [0xFF]).expect("writable");
        let tasks = Board::load(&root, &[]).map_err(|error| error.to_string());
        fs::write(directory.join("tasks.json"), ZETA).expect("writable");
        let document = Board::load(&root, &[]).map_err(|error| error.to_string());
        fs::remove_dir_all(&root).expect("cleanup");
        assert_eq!(tasks, Err("cannot read the plans".to_owned()), "tasks.json");
        let file = Path::new("docs/exec-plans/active/p/plan.md");
        assert_eq!(document, Err(format!("cannot read {}", file.display())), "plan.md");
    }

    // Goal: a heading of level one, two or three ends a section, one of level four does not, and
    // an indented fence hides a heading as one at the line's start does.
    #[test]
    fn a_section_ends_at_the_next_heading() {
        for next in ["# Top", "## Notes", "### b"] {
            let document = format!("### a\nOne.\n#### Part\nTwo.\n{next}\nNo.\n");
            let expected = Some("One.\n#### Part\nTwo.".to_owned());
            assert_eq!(section_of(&document, "a"), expected, "up to `{next}`");
        }
        let fenced = "### a\n  ```\n# no heading\n  ```\nEnd.\n";
        let expected = Some("```\n# no heading\n  ```\nEnd.".to_owned());
        assert_eq!(section_of(fenced, "a"), expected, "an indented fence");
    }

    // Goal: a search finds a task by its ID alone and by its title alone, in any case.
    #[test]
    fn a_search_reads_ids_and_titles() {
        let mut plans = plan(&[("one-x", &[]), ("two", &[])]);
        "Second".clone_into(&mut plans[0].tasks[0].title);
        "Third".clone_into(&mut plans[0].tasks[1].title);
        let board = Board::new(plans).expect("a board");
        let found = |text: &str| board.matching(text).into_iter().collect::<Vec<&str>>();
        assert_eq!(found("E-X"), ["one-x"], "by its ID");
        assert_eq!(found("tHIRD"), ["two"], "by its title");
        assert!(found("fourth").is_empty(), "neither");
    }

    // Goal: the critical path may hold every task of the board.
    #[test]
    fn the_critical_path_can_be_the_whole_board() {
        let board = partly_done(&[("a", &[], false), ("b", &["a"], false), ("c", &["b"], false)]);
        assert_eq!(board.critical_path(), ["a", "b", "c"], "one chain of all three");
    }

    // Goal: the time of a claim does not count as a change of its task.
    #[test]
    fn a_later_claim_time_is_no_change() {
        let before = fixture("claim-time");
        let mut plans = before.plans().to_vec();
        "2026-12-22T11:00:00Z".clone_into(&mut holding_of(&mut plans[0].tasks[1]).claimed_at);
        let after = Board::new(plans).expect("a board");
        assert_ne!(after, before, "the time differs");
        assert!(after.changed_since(&before).is_empty(), "but no task changed");
    }

    // Goal: the JSON of a board is this text, with the keys in this order. Method: a claimed task
    // and one blocked on it, written out by hand.
    #[test]
    fn the_json_is_written_in_a_fixed_order() {
        let mut plans = plan(&[("a", &[]), ("b", &["a"])]);
        plans[0].tasks[0].state = TaskState::Claimed(Holding {
            holder: "ada".to_owned(),
            session: None,
            claimed_at: "2026-12-22T10:00:00Z".to_owned(),
            age: "2 hours ago".to_owned(),
            tip: "f0".to_owned(),
        });
        plans[0].tasks[1].state =
            TaskState::Blocked { waiting: owned(&["a"]), can_stack_on: owned(&["task/a"]) };
        let expected = concat!(
            r#"{"plans": [{"name": "p", "active": true, "tasks": ["#,
            r#"{"id": "a", "title": "a", "depends_on": [], "state": {"kind": "claimed", "#,
            r#""holder": "ada", "session": null, "claimed_at": "2026-12-22T10:00:00Z", "#,
            r#""age": "2 hours ago", "tip": "f0"}, "#,
            r#""owner_paths": [], "acceptance": [], "section": ""}, "#,
            r#"{"id": "b", "title": "b", "depends_on": ["a"], "state": {"kind": "blocked", "#,
            r#""waiting": ["a"], "can_stack_on": ["task/a"]}, "#,
            r#""owner_paths": [], "acceptance": [], "section": ""}]}]}"#,
            "\n"
        );
        assert_eq!(to_json(&Board::new(plans).expect("a board")), expected, "the whole text");
    }

    // Goal: JSON that lacks any one key of a plan, a task or a state is an error that names the
    // key, not a panic. Method: rename the first use of each key in the fixture's JSON.
    #[test]
    fn each_missing_key_is_named() {
        let text = to_json(&fixture("keys"));
        let refused = |key: &str| {
            let from = format!("\"{key}\": ");
            assert!(text.contains(&from), "the fixture's JSON holds {from}");
            let spoiled = text.replacen(&from, &format!("\"no-{key}\": "), 1);
            from_json(&spoiled).expect_err("a key is missing").to_string()
        };
        for key in [
            "name",
            "id",
            "title",
            "section",
            "kind",
            "holder",
            "session",
            "claimed_at",
            "age",
            "tip",
        ] {
            assert_eq!(refused(key), format!("`{key}` is not a string"));
        }
        for key in ["tasks", "depends_on", "owner_paths", "acceptance", "waiting", "can_stack_on"] {
            assert_eq!(refused(key), format!("`{key}` is not an array"));
        }
        assert_eq!(refused("active"), "`active` is not a boolean");
        assert_eq!(refused("state"), "a task has no `state`");
    }
}
