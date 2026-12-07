//! The task model of nami's plans and claims (ADR-0011, ADR-20261129-1827): what
//! `cargo xtask task status` computes, for xtask and for the apps that show it, such as taskui.
//!
//! - [`plan`]: the plans' `tasks.json` files, loaded into [`plan::Task`]s.
//! - [`claims`]: the claims, branches `task/<id>` on the remote, listed as [`claims::Claim`]s.
//! - [`State`] and [`states`]: each task's state, from its `passes`, the claims and its
//!   dependencies.
//! - [`json`]: the JSON parser that reads `tasks.json` and the other files the tooling reads.
//!
//! It has no dependencies, so that an app that reads plans does not link xtask. The rules that
//! tidy checks on the plans (ADR-0011) stay in xtask (`xtask/src/task/plan.rs`): the loader
//! here reports only what keeps it from loading a plan, as [`plan::Problem`]s.

use std::collections::{BTreeMap, BTreeSet};

pub mod claims;
pub mod json;
pub mod plan;

use claims::Claim;
use plan::Task;

/// A plan task's state, from its `passes` flag, the claims and its dependencies, which
/// `task ready` lists and `task claim` checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// It passes: its own PR set `passes` (ADR-20261129-1827).
    Done,
    /// Someone holds it.
    Claimed(Claim),
    /// Its dependencies pass and nobody holds it.
    Ready,
    /// Waiting for these dependencies.
    Blocked(Vec<String>),
}

/// The state of every task, in order.
#[must_use]
pub fn states(tasks: &[Task], claims: &[Claim]) -> Vec<State> {
    let passing: BTreeSet<&str> =
        tasks.iter().filter(|task| task.passes).map(|task| task.identifier.as_str()).collect();
    let claimed: BTreeMap<&str, &Claim> =
        claims.iter().map(|claim| (claim.task.as_str(), claim)).collect();
    let result: Vec<State> = tasks
        .iter()
        .map(|task| {
            if task.passes {
                return State::Done;
            }
            if let Some(&claim) = claimed.get(task.identifier.as_str()) {
                return State::Claimed(claim.clone());
            }
            let waiting: Vec<String> = task
                .depends_on
                .iter()
                .filter(|dependency| !passing.contains(dependency.as_str()))
                .cloned()
                .collect();
            if waiting.is_empty() { State::Ready } else { State::Blocked(waiting) }
        })
        .collect();
    assert_eq!(result.len(), tasks.len(), "one state per task");
    result
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::slice;

    use super::{State, states};
    use crate::claims::Claim;
    use crate::plan::Task;

    /// Task `task_id`, which does not pass yet.
    fn task(task_id: &str, depends_on: &[&str]) -> Task {
        Task {
            identifier: task_id.to_owned(),
            title: task_id.to_uppercase(),
            depends_on: depends_on.iter().map(|&dependency| dependency.to_owned()).collect(),
            owner_paths: vec![format!("crates/{task_id}")],
            acceptance: vec![format!("{task_id}::works")],
            passes: false,
            file: PathBuf::from("docs/exec-plans/active/p/tasks.json"),
            active: true,
        }
    }

    /// Task `task_id`, which passes.
    fn passing(task_id: &str, depends_on: &[&str]) -> Task {
        Task { passes: true, ..task(task_id, depends_on) }
    }

    // Goal: done, claimed, ready and blocked are told apart; a claim outranks readiness and
    // only passing dependencies unblock a task.
    #[test]
    fn states_follow_dependencies_and_claims() {
        let tasks = [passing("a", &[]), task("b", &["a"]), task("c", &["a", "b"]), task("d", &[])];
        let claim = Claim {
            task: "d".to_owned(),
            holder: "agent: x".to_owned(),
            claimed_at: "2026-11-25T00:00:00Z".to_owned(),
            age: "now".to_owned(),
            tip: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        };
        let result = states(&tasks, slice::from_ref(&claim));
        assert_eq!(
            result,
            [
                State::Done,
                State::Ready,
                State::Blocked(vec!["b".to_owned()]),
                State::Claimed(claim)
            ]
        );
    }
}
