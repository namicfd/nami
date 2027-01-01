//! The commands of the `taskui` binary from outside: what `taskui <png>` and `taskui state` give,
//! and failures of the commands, each of which ends its run with its reason and exit code 1.
//! `tests/run_script.rs` has the runs of `taskui shot` and `taskui script` that succeed.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::{env, fs};

use taskui::headless::is_one_colour;
use taskui::model::{self, TaskState};

/// A stand-in for git, written with the shell's builtins only, since the `PATH` that
/// [`in_checkout`] gives it holds no other program. It adds its arguments to `calls` beside itself,
/// and answers as a remote without claims, or for the remote `gone`, as one that is not there.
const GIT: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "${0%/*}/calls"
case "$1 $2" in "ls-remote gone") printf 'fatal: no such remote\n' >&2; exit 128 ;; esac
"#;

/// A board with no plan, as `taskui state` prints one.
const EMPTY: &str = r#"{"plans": []}"#;

/// The `taskui` binary built for these tests: cargo names it in `CARGO_BIN_EXE_taskui`, nextest
/// and Bazel in `NEXTEST_BIN_EXE_taskui`. Its path is absolute, for the tests that run it in
/// another directory.
fn binary() -> PathBuf {
    let named = env::var_os("CARGO_BIN_EXE_taskui")
        .or_else(|| env::var_os("NEXTEST_BIN_EXE_taskui"))
        .expect("cargo, nextest and Bazel name the binary when they run a test");
    env::current_dir().expect("the test's directory").join(named)
}

/// Has `command` run in `directory`. Bazel names the pinned libraries in `LD_LIBRARY_PATH` relative
/// to the test's own directory, and from another the loader would take the host's, so each entry is
/// made absolute.
fn run_in<'command>(command: &'command mut Command, directory: &Path) -> &'command mut Command {
    if let Some(named) = env::var_os("LD_LIBRARY_PATH") {
        let own = env::current_dir().expect("the test's directory");
        let entries = env::split_paths(&named).map(|entry| own.join(entry));
        let absolute = env::join_paths(entries).expect("no directory's name holds a colon");
        let _: &mut Command = command.env("LD_LIBRARY_PATH", absolute);
    }
    command.current_dir(directory)
}

/// Keeps a program from being written while another thread starts one: the child would hold the
/// file open for writing until it runs its own program, and the file could not start meanwhile
/// (`ETXTBSY`, "Text file busy").
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A new directory for the test `name`, which removes it at its end.
fn directory(name: &str) -> PathBuf {
    let made = env::temp_dir().join(format!("taskui-{name}-{}", process::id()));
    fs::create_dir_all(&made).expect("a directory for the test");
    made
}

/// What `command` gave.
fn output(command: &mut Command) -> Output {
    let turn = one_at_a_time();
    let started = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    drop(turn);
    started.expect("the program starts").wait_with_output().expect("it ends")
}

/// The reason that `command` gave for its failure, after the program's name. A panic has another
/// exit code.
fn failure(command: &mut Command) -> String {
    let ran = output(command);
    let messages = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert_eq!(ran.status.code(), Some(1), "the run fails: {messages}");
    messages.strip_prefix("taskui: ").expect("the program's name comes first").to_owned()
}

/// A checkout in `scratch` whose one plan, `alpha`, has `count` tasks that wait for nothing, and
/// beside it [`GIT`]. Returns a command that runs `taskui` in a directory of the checkout, with
/// that git alone on its `PATH`.
fn in_checkout(scratch: &Path, count: u16) -> Command {
    let plan = scratch.join("checkout/docs/exec-plans/active/alpha");
    let (programs, inside) = (scratch.join("programs"), scratch.join("checkout/crates"));
    for made in [&plan, &programs, &inside] {
        fs::create_dir_all(made).expect("the test's directory is writable");
    }
    let task = |place: u16| {
        format!(
            r#"{{"id": "t-{place}", "title": "T", "depends_on": [], "owner_paths": ["x"],
                "acceptance": ["x"], "passes": false}}"#
        )
    };
    let tasks: Vec<String> = (0..count).map(task).collect();
    let sections: Vec<String> = (0..count).map(|place| format!("### t-{place}\nText.\n")).collect();
    let listed = format!("{{\"tasks\": [{}]}}", tasks.join(", "));
    fs::write(plan.join("tasks.json"), listed).expect("the tasks are written");
    fs::write(plan.join("plan.md"), sections.concat()).expect("the plan is written");
    let git = programs.join("git");
    let turn = one_at_a_time();
    fs::write(&git, GIT).expect("the stand-in is written");
    drop(turn);
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("its owner may");
    let mut command = Command::new(binary());
    let _: &mut Command =
        run_in(&mut command, &inside).env("PATH", programs).env_remove("NAMI_TASK_REMOTE");
    command
}

// Goal: `taskui <png>` writes a picture of the fixed board, in which something is drawn, at two
// pixels for each of the window's 860 by 180, and says so.
#[test]
fn the_fixed_board_is_written() {
    let scratch = directory("fixed");
    let file = scratch.join("board.png");
    let ran = output(Command::new(binary()).arg(&file));
    let messages = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "the board renders: {messages}");
    let picture = image::open(&file).expect("a PNG file").into_rgba8();
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    assert_eq!(picture.dimensions(), (1720, 360), "the window at twice its size");
    assert!(!is_one_colour(&picture), "something is drawn");
    let said = format!("wrote {} (1720x360)\n", file.display());
    assert_eq!(String::from_utf8_lossy(&ran.stdout), said, "what it wrote");
}

// Goal: a file or a directory that cannot be read or written, or a file that holds no board, ends
// the run with its path and what is wrong.
#[test]
fn a_path_that_does_not_work_is_named() {
    let scratch = directory("paths");
    fs::write(scratch.join("board.json"), EMPTY).expect("the board is written");
    fs::write(scratch.join("steps.json"), r#"[{"action": "deselect"}]"#).expect("writable");
    let place = |name: &str| scratch.join(name).display().to_string();
    let (board, steps) = (place("board.json"), place("steps.json"));
    let (absent, out) = (place("absent"), place("out"));
    let (below, unwritable) = (place("board.json/out"), place("absent/out.png"));
    let messages = [
        (vec![unwritable.as_str()], format!("cannot write {unwritable}: ")),
        (vec!["script", &absent, "--out", &out], format!("cannot read {absent}: ")),
        (
            vec!["script", &steps, "--board", &absent, "--out", &out],
            format!("cannot read {absent}: "),
        ),
        (
            vec!["script", &steps, "--board", &board, "--out", &below],
            format!("cannot create {below}: "),
        ),
        (vec!["shot", "--board", &steps, "--out", &unwritable], format!("{steps}: ")),
    ]
    .map(|(arguments, expected)| (failure(Command::new(binary()).args(arguments)), expected));
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    for (message, expected) in messages {
        assert!(message.starts_with(&expected), "{message}");
    }
}

// Goal: a step's file that cannot be written ends the script there: no later file of the step and
// no later step is written. Method: two steps, and a directory in the place of the first file of
// the first, its state.
#[test]
fn a_file_that_cannot_be_written_ends_its_step() {
    let scratch = directory("step");
    let (board, steps) = (scratch.join("board.json"), scratch.join("steps.json"));
    let (out, taken) = (scratch.join("out"), scratch.join("out/01.state.json"));
    fs::write(&board, EMPTY).expect("the board is written");
    let two = r#"[{"action": "deselect"}, {"action": "deselect"}]"#;
    fs::write(&steps, two).expect("the script is written");
    fs::create_dir_all(&taken).expect("writable");
    let mut command = Command::new(binary());
    let _: &mut Command =
        command.arg("script").arg(steps).arg("--board").arg(board).arg("--out").arg(&out);
    let message = failure(&mut command);
    let files = fs::read_dir(&out).expect("the output directory").count();
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    let expected = format!("cannot write {}: ", taken.display());
    assert!(message.contains(&expected), "{message}");
    assert_eq!(files, 1, "only the directory that was there, and no file of either step");
}

// Goal: `taskui state`, run anywhere in a checkout, prints the board of its plans, with the claims
// of the remote `origin`, or of the one that `NAMI_TASK_REMOTE` names. Method: a stand-in for git,
// which records its arguments.
#[test]
fn the_state_is_that_of_the_checkout() {
    let scratch = directory("state");
    let mut command = in_checkout(&scratch, 2);
    let first = output(command.arg("state"));
    let second = output(command.env("NAMI_TASK_REMOTE", "elsewhere"));
    let calls = fs::read_to_string(scratch.join("programs/calls")).expect("git was called");
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    for ran in [&first, &second] {
        let messages = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "the board is read: {messages}");
        let board = model::from_json(&String::from_utf8_lossy(&ran.stdout)).expect("a board");
        let [plan] = board.plans() else { unreachable!("one plan: {board:?}") };
        assert_eq!(plan.name, "alpha");
        let tasks: Vec<_> =
            plan.tasks.iter().map(|task| (task.identifier.as_str(), &task.state)).collect();
        assert_eq!(tasks, [("t-0", &TaskState::Ready), ("t-1", &TaskState::Ready)]);
    }
    let asked: Vec<&str> = calls
        .lines()
        .filter_map(|line| line.strip_prefix("ls-remote ")?.split(' ').next())
        .collect();
    assert_eq!(asked, ["origin", "elsewhere"], "the remote of each run");
}

// Goal: a checkout whose board cannot be read or drawn ends the run with the reason: a directory
// outside any checkout, one that is gone, a remote that is not there, and a plan of more tasks than
// fit. Method: for the directory that is gone, a shell that removes its own before it runs the
// binary.
#[test]
fn a_checkout_that_cannot_be_shown_says_why() {
    let scratch = directory("unread");
    let (outside, out) = (scratch.join("outside"), scratch.join("out.png"));
    fs::create_dir(&outside).expect("writable");
    let mut above = outside.ancestors();
    let inside = above.any(|directory| directory.join("docs/exec-plans").is_dir());
    assert!(!inside, "TMPDIR lies in a checkout, whose plans the run outside one would find");
    let shot = |command: &mut Command| failure(command.arg("shot").arg("--out").arg(&out));
    let nowhere = shot(run_in(&mut Command::new(binary()), &outside));
    let mut shell = Command::new("/bin/sh");
    let _: &mut Command = shell.args(["-c", r#"/bin/rmdir "$1" && exec "$0" state"#]);
    let gone = failure(run_in(shell.arg(binary()).arg(&outside), &outside));
    let unlisted = shot(in_checkout(&scratch, 1).env("NAMI_TASK_REMOTE", "gone"));
    let large = shot(&mut in_checkout(&scratch, 257));
    let drawn = out.exists();
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    for (message, expected) in [
        (nowhere, "no docs/exec-plans at or above "),
        (gone, "cannot read the current directory: "),
        (unlisted, "cannot list the claims on `gone`: "),
        (large, "the 257 tasks of `alpha` are more than 256"),
    ] {
        assert!(message.starts_with(expected), "{message}");
    }
    assert!(!drawn, "no board, no picture");
}

// Goal: without a graphics driver, `taskui <png>`, `taskui shot` and `taskui script` end with the
// reason. Method: name drivers for Vulkan and EGL that do not exist. Linux only: macOS renders with
// Metal, which no variable takes away.
#[cfg(target_os = "linux")]
#[test]
fn a_render_without_a_driver_says_why() {
    let scratch = directory("driver");
    let (board, steps) = (scratch.join("board.json"), scratch.join("steps.json"));
    let out = scratch.join("out");
    fs::write(&board, EMPTY).expect("the board is written");
    fs::write(&steps, r#"[{"action": "deselect"}]"#).expect("the script is written");
    let without = || {
        let mut command = Command::new(binary());
        for name in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "__EGL_VENDOR_LIBRARY_FILENAMES"] {
            let _: &mut Command = command.env(name, "/nonexistent");
        }
        command
    };
    let fixed = failure(without().arg(&out));
    let on_board =
        |command: &mut Command| failure(command.arg("--board").arg(&board).arg("--out").arg(&out));
    let shot = on_board(without().arg("shot"));
    let script = on_board(without().arg("script").arg(&steps));
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    for (message, expected) in [
        (fixed, "cannot render the board: open a window: "),
        (shot, "open a window: "),
        (script, "open a window: "),
    ] {
        assert!(message.starts_with(expected), "{message}");
    }
}

// Goal: `taskui open` without a Wayland display fails with the reason, and opens no window that
// nobody sees. Linux only: macOS has a display of its own, on which it would open one.
#[cfg(target_os = "linux")]
#[test]
fn open_without_a_display_says_why() {
    let scratch = directory("open");
    let board = scratch.join("board.json");
    fs::write(&board, EMPTY).expect("the board is written");
    let mut command = Command::new(binary());
    let _: &mut Command =
        command.args(["open", "--board"]).arg(board).env_remove("WAYLAND_DISPLAY");
    let message = failure(&mut command);
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    assert!(message.starts_with("WAYLAND_DISPLAY is not set; "), "{message}");
}
