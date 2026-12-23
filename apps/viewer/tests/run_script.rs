//! `viewer run` from outside: the binary runs a script and leaves each step's files. The binary
//! renders on its main thread, so these tests run on macOS too.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs, process};

use viewer::app::{State, ViewKind};
use viewer::headless::WindowSize;
use viewer::snapshot;

/// The `viewer` binary built for these tests: cargo names it in `CARGO_BIN_EXE_viewer`, nextest
/// and Bazel in `NEXTEST_BIN_EXE_viewer`.
fn binary() -> PathBuf {
    env::var_os("CARGO_BIN_EXE_viewer")
        .or_else(|| env::var_os("NEXTEST_BIN_EXE_viewer"))
        .expect("cargo, nextest and Bazel name the binary when they run a test")
        .into()
}

/// A new directory for the test `name`, which removes it at its end.
fn directory(name: &str) -> PathBuf {
    let made = env::temp_dir().join(format!("viewer-run-{name}-{}", process::id()));
    fs::create_dir_all(&made).expect("a directory for the test");
    assert!(made.is_dir(), "{} is a directory", made.display());
    made
}

/// What `viewer run` gave for `script`, written into `scratch`, with `out` below it as the
/// output directory.
fn run(scratch: &Path, script: &str) -> Output {
    let file = scratch.join("script.txt");
    fs::write(&file, script).expect("the script is written");
    let mut command = Command::new(binary());
    let output = command.arg("run").arg(&file).arg(scratch.join("out")).output();
    output.expect("the binary starts")
}

// Goal: an agent drives the app with no window: after each action of a script there is the
// state as JSON, the text and a PNG of the window's size, and an export lands beside them.
// Method: run a resize and an export, and read every file back.
#[test]
fn each_step_leaves_its_state_text_and_png() {
    let scratch = directory("steps");
    let output = run(&scratch, "resize 400 300\nexport plot.svg\n");
    let read = |name: &str| fs::read_to_string(scratch.join("out").join(name));
    let states = ["001.json", "002.json"].map(read);
    let texts = ["001.txt", "002.txt"].map(read);
    let images = ["001.png", "002.png"].map(|name| image::open(scratch.join("out").join(name)));
    let svg = read("plot.svg");
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");

    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "it runs: {messages}");
    let window = WindowSize { width: 400, height: 300 };
    for state in states {
        let json = state.expect("each step's state");
        let expected = State { view: ViewKind::Test, window, ..State::initial() };
        assert_eq!(snapshot::from_json(&json).expect("a state"), expected, "{json}");
    }
    for text in texts {
        let shown = text.expect("each step's text");
        assert!(shown.starts_with("view test in a window 400x300\n"), "{shown}");
    }
    for image in images {
        let render = image.expect("each step's PNG");
        let mut scales = 1_u32..=4;
        let scale = scales.find(|scale| scale * 400 == render.width()).expect("whole");
        assert_eq!((render.width(), render.height()), (scale * 400, scale * 300), "its size");
    }
    assert!(svg.expect("the export").starts_with("<svg "), "the export is SVG");
}

// Goal: a script that is refused fails the run with the reason, before any of it runs, so an
// agent sees its mistake in the exit code and on stderr.
#[test]
fn a_refused_script_fails_the_run() {
    let scratch = directory("refused");
    let output = run(&scratch, "resize 400 300\nzoom 2\n");
    let ran = scratch.join("out").exists();
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    let messages = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the run fails");
    assert!(messages.contains("line 2 of the script: unknown action"), "{messages}");
    assert!(!ran, "no step ran");
}
