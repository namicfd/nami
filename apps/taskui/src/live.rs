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
    use std::process::{self, Command};
    use std::{env, fs};

    use super::{Source, step};
    use crate::app::{Action, State, View, WINDOW, testing};
    use crate::model::TaskState;
    use crate::snapshot;

    /// The start of the shell script that these tests run as git: no configuration of the host's,
    /// an identity and a time of its own, by which a commit is two minutes old. git reads the
    /// time from `GIT_TEST_DATE_NOW`, as its own tests set it.
    const GIT: &str = r"#!/bin/sh
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_CONFIG_COUNT GIT_CONFIG_PARAMETERS
export LC_ALL=C GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
export GIT_COMMITTER_DATE='1798016400 +0000' GIT_TEST_DATE_NOW=1798016520
";

    /// The script's end where `$tree` holds the pinned git: Ubuntu's packages, or conda-forge's on
    /// macOS, each with its own paths, as `bazel/hermetic.sh` names them.
    const PINNED: &str = r#"
if [ -d "$tree/usr" ]; then
    export LD_LIBRARY_PATH="$tree/usr/lib/x86_64-linux-gnu"
    export GIT_EXEC_PATH="$tree/usr/lib/git-core"
    export GIT_TEMPLATE_DIR="$tree/usr/share/git-core/templates"
    exec "$tree/usr/bin/git" "$@"
fi
export GIT_EXEC_PATH="$tree/libexec/git-core"
export GIT_TEMPLATE_DIR="$tree/share/git-core/templates"
exec "$tree/bin/git" "$@"
"#;

    /// The script that these tests run as git. Under Bazel, `NAMI_TEST_GIT` names the file beside
    /// the pinned git's tree (`bazel/cargo_package.bzl`), and `PATH` is empty, so that no other git
    /// can run; under cargo it is unset, and git is the one that `PATH` finds.
    fn git_script() -> String {
        let Some(marker) = env::var_os("NAMI_TEST_GIT") else {
            return format!("{GIT}exec git \"$@\"\n");
        };
        let beside = env::current_dir().expect("a directory").join(marker);
        let tree = beside.with_file_name("root");
        assert!(tree.is_dir(), "the pinned git's tree: {}", tree.display());
        format!("{GIT}tree='{}'{PINNED}", tree.display())
    }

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

    /// Another session: its own repository, from which it pushes to the remote.
    struct Session<'paths> {
        /// The git program.
        git: &'paths Path,
        /// The session's repository.
        root: &'paths Path,
        /// The bare repository that it pushes to.
        remote: &'paths Path,
    }

    impl Session<'_> {
        /// Runs git with `arguments` in the session's repository.
        fn run(&self, arguments: &[&str]) {
            let ran = Command::new(self.git).args(arguments).current_dir(self.root).output();
            let output = ran.expect("git starts");
            let messages = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "git {arguments:?}: {messages}");
        }

        /// Pushes an empty commit with `message`, whose paragraphs are separate, to `branch`.
        fn push(&self, message: [&str; 2], branch: &str) {
            let [subject, body] = message;
            self.run(&["commit", "--quiet", "--allow-empty", "-m", subject, "-m", body]);
            let target = format!("HEAD:refs/heads/{branch}");
            self.run(&["push", "--quiet", &self.remote.to_string_lossy(), &target]);
        }
    }

    // Goal: a claim that another session pushes to the remote appears after a refresh, with its
    // holder, and the tasks it changes show as changed; a task that passes on disk appears so too;
    // a refresh without news changes nothing; and a remote that is gone fails the refresh.
    // Method: the refresh action on a checkout whose remote is a local bare repository, to which
    // another repository pushes, all with real git.
    #[test]
    fn a_new_claim_appears_after_a_refresh() {
        let scratch = env::temp_dir().join(format!("taskui-refresh-{}", process::id()));
        let (git, root) = (scratch.join("git"), scratch.join("checkout"));
        let (remote, other) = (scratch.join("remote.git"), scratch.join("session"));
        let plan = root.join("docs/exec-plans/active/alpha");
        write(&git, &git_script());
        fs::set_permissions(&git, Permissions::from_mode(0o755)).expect("its owner may");
        write(&plan.join("tasks.json"), TASKS);
        write(&plan.join("plan.md"), "### one\nOne.\n### two\nTwo.\n");
        fs::create_dir_all(&other).expect("writable");
        let session = Session { git: &git, root: &other, remote: &remote };
        session.run(&["init", "--quiet", "--bare", &remote.to_string_lossy()]);
        session.run(&["init", "--quiet", &root.to_string_lossy()]);
        session.run(&["init", "--quiet"]);
        session.push(["The first commit", "It is on main."], "main");
        let path = remote.to_string_lossy().into_owned();
        let source = Source::Checkout { git: git.clone(), root, remote: path };
        let refresh = |state: &State| step(state, &Action::Refresh, &source);
        let first = source.read().expect("the plans are valid");
        let start = State::new(first, View::initial()).expect("a small board");
        let still = refresh(&start).expect("nothing new");
        session.push(["Claim one", "agent: ada\nsession: s-1"], "task/one");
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
        assert!(reason.contains("does not appear to be a git repository"), "{reason}");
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
