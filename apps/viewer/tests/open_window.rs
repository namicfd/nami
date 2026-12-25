//! `viewer open` from outside, where no Wayland display is: the binary refuses to start. Linux
//! only: macOS has a display of its own, on which the command would open a window.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::Command;
use std::{env, process};

/// The `viewer` binary built for these tests: cargo names it in `CARGO_BIN_EXE_viewer`, nextest
/// and Bazel in `NEXTEST_BIN_EXE_viewer`.
fn binary() -> PathBuf {
    env::var_os("CARGO_BIN_EXE_viewer")
        .or_else(|| env::var_os("NEXTEST_BIN_EXE_viewer"))
        .expect("cargo, nextest and Bazel name the binary when they run a test")
        .into()
}

// Goal: `viewer open` without a Wayland display fails with the reason, and neither goes on
// headlessly, with a window that nobody sees, nor takes the X11 display that the environment
// names. Method: run the binary with `DISPLAY` set and `WAYLAND_DISPLAY` unset.
#[test]
fn open_without_a_wayland_display_exits_with_the_error() {
    let mut command = Command::new(binary());
    let _: &mut Command = command.arg("open").env("DISPLAY", ":0").env_remove("WAYLAND_DISPLAY");
    let output = command.output().expect("the binary starts");
    let messages = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "the command fails: {messages}");
    assert!(messages.starts_with("viewer: WAYLAND_DISPLAY is not set"), "{messages}");
}

// Goal: a script that `viewer open` cannot read ends it with the reason and exit code 1, not with
// a panic, before it looks for a display. Method: name a script that does not exist, without a
// Wayland display, whose refusal would come next.
#[test]
fn open_with_a_missing_script_exits_with_the_error() {
    let script = env::temp_dir().join(format!("viewer-open-missing-{}", process::id()));
    let mut command = Command::new(binary());
    let _: &mut Command = command.arg("open").arg(&script).env_remove("WAYLAND_DISPLAY");
    let output = command.output().expect("the binary starts");
    let messages = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "the command fails: {messages}");
    let expected = format!("viewer: read {}: ", script.display());
    assert!(messages.starts_with(&expected), "{messages}");
}
