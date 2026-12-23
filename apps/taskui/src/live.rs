//! Where a board comes from, and reading it again while the app shows it.
//!
//! A refresh reads the plans on disk and the remote's `task/*` branches, as the first read does,
//! and only reads: a fetch updates this checkout's own copies of the claims (`task_model::claims`).

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};
use task_model::claims::Checkout;

use crate::app::{Action, State};
use crate::model::{self, Board};

/// How long a window waits between two refreshes.
pub const PERIOD: Duration = Duration::from_secs(30);

/// Where a board is read, once and at each refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The plans in a checkout, and the claims on its remote.
    Checkout {
        /// The git program: a name that `PATH` finds, or a path.
        git: PathBuf,
        /// The checkout's root.
        root: PathBuf,
        /// The remote's name, or its path or URL.
        remote: String,
    },
    /// A file that holds a board or a state as JSON. Only its board is read.
    File(PathBuf),
}

impl Source {
    /// The board as it is now.
    ///
    /// # Errors
    ///
    /// As [`Board::read`], or when the file cannot be read or as [`model::from_json`].
    pub fn read(&self) -> Result<Board> {
        match self {
            Self::Checkout { git, root, remote } => Board::read(Checkout { git, root }, remote),
            Self::File(path) => {
                let name = path.display();
                let text =
                    fs::read_to_string(path).with_context(|| format!("cannot read {name}"))?;
                model::from_json(&text).with_context(|| name.to_string())
            }
        }
    }
}

/// The state after `action` on `state`, whose board comes from `source`: a refresh reads it again,
/// and any other action is the state's own.
///
/// # Errors
///
/// As [`Source::read`] and [`State::refreshed`] for a refresh, and as [`State::after`] otherwise.
pub fn step(state: &State, action: &Action, source: &Source) -> Result<State> {
    match action {
        Action::Refresh => state.refreshed(source.read()?),
        Action::Select(_)
        | Action::Deselect
        | Action::Pan(_)
        | Action::Zoom(_)
        | Action::ZoomAt { .. }
        | Action::ScrollDetails(_)
        | Action::SetTheme(_)
        | Action::ToggleLane(_)
        | Action::Show(_)
        | Action::Search(_)
        | Action::ToggleCriticalPath => state.after(action),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::{Source, step};
    use crate::app::{Action, State, View, WINDOW, testing};
    use crate::model::TaskState;
    use crate::snapshot;

    /// A stand-in for git, written with the shell's builtins only, since these tests run with an
    /// empty `PATH` under Bazel (`bazel/crate_test.sh`). Its remote is a directory laid out as a
    /// bare repository: it lists the branches in `refs/heads`, each a file that holds the
    /// branch's tip, and prints as the log of a commit the file `log/<commit>` there, which it
    /// finds beside itself in `remote.git`.
    const GIT: &str = r#"#!/bin/sh
remote="${0%/*}/remote.git"
case "$1" in
ls-remote)
    [ -f "$2/HEAD" ] || { printf 'fatal: %s is no repository\n' "$2" >&2; exit 128; }
    for branch in "$2"/refs/heads/main "$2"/refs/heads/task/*; do
        [ -f "$branch" ] || continue
        read -r tip < "$branch"
        printf '%s\trefs/heads/%s\n' "$tip" "${branch#"$2"/refs/heads/}"
    done ;;
fetch) ;;
log)
    while IFS= read -r line; do printf '%b\n' "$line"; done < "$remote/log/$4" ;;
*) printf 'fatal: unknown command %s\n' "$1" >&2; exit 1 ;;
esac
"#;

    /// Two tasks of one plan, of which the second waits for the first.
    const TASKS: &str = r#"{"tasks": [
        {"id": "one", "title": "One", "depends_on": [],
         "owner_paths": ["x/a"], "acceptance": ["x::a"], "passes": false},
        {"id": "two", "title": "Two", "depends_on": ["one"],
         "owner_paths": ["x/b"], "acceptance": ["x::b"], "passes": false}]}"#;

    /// Writes `text` to `file` and makes the directories above it.
    fn write(file: &Path, text: &str) {
        let directory = file.parent().expect("a file lies in a directory");
        fs::create_dir_all(directory).expect("the temporary directory is writable");
        fs::write(file, text).expect("writable");
    }

    /// Claims `task` on the bare repository `remote` for `holder`, as another session's push does:
    /// a branch `task/<task>` at a claim commit.
    fn claim(remote: &Path, task: &str, holder: &str) {
        let tip = format!("{task:0<40}");
        let log = format!(
            "\\00362026-12-23T09:00:00Z\\00372 minutes ago\\0037Claim {task}\n\n{holder}\n"
        );
        write(&remote.join("log").join(&tip), &log);
        write(&remote.join("refs/heads/task").join(task), &format!("{tip}\n"));
    }

    // Goal: a claim that another session pushes to the remote appears after a refresh, with its
    // holder, and the tasks it changes show as changed; a task that passes on disk appears so too;
    // a refresh without news changes nothing; and a remote that is gone fails the refresh.
    // Method: the refresh action on a checkout's plans and a directory laid out as a bare
    // repository, which a shell script reads in git's place, as these tests run without git.
    #[test]
    fn a_new_claim_appears_after_a_refresh() {
        let scratch = env::temp_dir().join(format!("taskui-refresh-{}", process::id()));
        let (git, root) = (scratch.join("git"), scratch.join("checkout"));
        let remote = scratch.join("remote.git");
        let plan = root.join("docs/exec-plans/active/alpha");
        write(&git, GIT);
        fs::set_permissions(&git, Permissions::from_mode(0o755)).expect("its owner may");
        write(&remote.join("HEAD"), "ref: refs/heads/main\n");
        write(&plan.join("tasks.json"), TASKS);
        write(&plan.join("plan.md"), "### one\nOne.\n### two\nTwo.\n");
        let source = Source::Checkout { git, root, remote: remote.to_string_lossy().into_owned() };
        let refresh = |state: &State| step(state, &Action::Refresh, &source);
        let first = source.read().expect("the plans are valid");
        let start = State::new(first, View::initial()).expect("a small board");
        let still = refresh(&start).expect("nothing new");
        claim(&remote, "one", "agent: ada\nsession: s-1");
        let claimed = refresh(&still).expect("a claim");
        write(&plan.join("tasks.json"), &TASKS.replacen("false", "true", 1));
        let passed = refresh(&claimed).expect("a task that passes");
        fs::remove_dir_all(&remote).expect("the remote goes away");
        let gone = refresh(&passed).map_err(|error| format!("{error:#}"));
        fs::remove_dir_all(&scratch).expect("the test's directory is removed");

        assert_eq!(still, start, "a refresh without news");
        let text = |state: &State| snapshot::text(&state.scene(WINDOW));
        assert!(text(&start).contains("card one \"ready\" at 16,52 260x48\n"), "{}", text(&start));
        let expected = "card one \"claimed 2 minutes ago\" at 16,52 260x48 changed\n\
                        card two \"blocked\" at 16,108 260x48 changed\n\
                        status status \"2 changed\" at 0,772 1280x28\n";
        assert!(text(&claimed).ends_with(expected), "{}", text(&claimed));
        let TaskState::Claimed(holding) = &claimed.board().plans()[0].tasks[0].state else {
            unreachable!("`one` is claimed: {:?}", claimed.board());
        };
        let held = (holding.holder.as_str(), holding.session.as_deref());
        assert_eq!(held, ("ada", Some("s-1")), "who holds it");
        assert_eq!(passed.board().plans()[0].tasks[0].state, TaskState::Done, "it passes");
        assert_eq!(passed.board().plans()[0].tasks[1].state, TaskState::Ready, "so `two` is ready");
        let reason = gone.expect_err("no remote");
        assert!(reason.contains("is no repository"), "{reason}");
    }

    // Goal: a board from a file is read again too, and an action other than a refresh reads
    // nothing.
    #[test]
    fn a_file_is_read_again() {
        let missing = Source::File(PathBuf::from("/nonexistent/board.json"));
        let start = testing::state();
        let zoomed = step(&start, &Action::Zoom(50), &missing).expect("it reads nothing");
        assert_eq!(zoomed.view().zoom, 50, "the state's own action");
        let error = step(&start, &Action::Refresh, &missing).expect_err("there is no file");
        assert_eq!(error.to_string(), "cannot read /nonexistent/board.json");
        let file = env::temp_dir().join(format!("taskui-file-{}.json", process::id()));
        fs::write(&file, snapshot::to_json(&zoomed)).expect("writable");
        let again = step(&start, &Action::Refresh, &Source::File(file.clone()));
        fs::remove_file(&file).expect("the test's file is removed");
        assert_eq!(again.expect("a state"), start, "its board, not its view");
    }
}
