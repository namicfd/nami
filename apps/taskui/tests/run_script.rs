//! `taskui shot` and `taskui script` from outside: the binary renders a state from a file and runs
//! a script on it, with no window on a screen. The binary renders on its main thread, so these
//! tests run on macOS too.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs, process};

use image::RgbaImage;
use taskui::snapshot;

/// A board of one plan with two tasks, as `taskui state` prints one.
const BOARD: &str = r#"{"plans": [{"name": "alpha", "active": true, "tasks": [
    {"id": "a-one", "title": "One", "depends_on": [], "state": {"kind": "ready"},
     "owner_paths": [], "acceptance": [], "section": ""},
    {"id": "a-two", "title": "Two", "depends_on": ["a-one"],
     "state": {"kind": "blocked", "waiting": ["a-one"], "can_stack_on": []},
     "owner_paths": [], "acceptance": [], "section": ""}]}]}"#;

/// The `taskui` binary built for these tests: cargo names it in `CARGO_BIN_EXE_taskui`, nextest
/// and Bazel in `NEXTEST_BIN_EXE_taskui`.
fn binary() -> PathBuf {
    env::var_os("CARGO_BIN_EXE_taskui")
        .or_else(|| env::var_os("NEXTEST_BIN_EXE_taskui"))
        .expect("cargo, nextest and Bazel name the binary when they run a test")
        .into()
}

/// What a test's directory is made from.
#[derive(Clone, Copy)]
struct Fixture<'text> {
    /// The test's own part of the directory's name.
    name: &'text str,
    /// The script.
    steps: &'text str,
}

/// A new directory for a test, which removes it at its end. It holds [`BOARD`] as `board.json` and
/// the script as `steps.json`.
fn directory(Fixture { name, steps }: Fixture<'_>) -> PathBuf {
    let made = env::temp_dir().join(format!("taskui-{name}-{}", process::id()));
    fs::create_dir_all(&made).expect("a directory for the test");
    fs::write(made.join("board.json"), BOARD).expect("the board is written");
    fs::write(made.join("steps.json"), steps).expect("the script is written");
    made
}

/// What `taskui` gave for `arguments`, of which each that is no command or option names a file in
/// `scratch`. It runs in the test's own directory, from which Bazel names the pinned Vulkan driver.
fn run(scratch: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new(binary());
    for argument in arguments {
        let word = argument.starts_with("--") || ["shot", "script"].contains(argument);
        let given = if word { PathBuf::from(argument) } else { scratch.join(argument) };
        let _: &mut Command = command.arg(given);
    }
    command.output().expect("the binary starts")
}

/// The PNG file `path`.
fn picture(path: &Path) -> RgbaImage {
    image::open(path).expect("a PNG file").into_rgba8()
}

/// How many pixels differ between two pictures of one size.
fn differing(first: &RgbaImage, second: &RgbaImage) -> usize {
    assert_eq!(first.dimensions(), second.dimensions(), "the same window");
    first.pixels().zip(second.pixels()).filter(|(one, other)| one != other).count()
}

// Goal: an agent drives the app with no window: after each action of a script there is the state
// as JSON, the text snapshot and a PNG, all of the state after that action, and `taskui shot`
// renders such a state again to the same picture. A view moved off the board is empty and no
// error. Method: select a card, fold the lane, deselect, pan the board away, and read every file
// back.
#[test]
fn each_step_leaves_its_png_state_and_snapshot() {
    let steps = r#"[{"action": "select", "task": "a-two"},
                    {"action": "toggle-lane", "plan": "alpha"},
                    {"action": "deselect"},
                    {"action": "pan", "left": -5000, "top": 0}]"#;
    let scratch = directory(Fixture { name: "steps", steps });
    let ran = run(&scratch, &["script", "steps.json", "--board", "board.json", "--out", "out"]);
    let messages = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "the script runs: {messages}");
    let read = |name: &str| fs::read_to_string(scratch.join("out").join(name)).expect("a file");
    let texts = ["01", "02", "03", "04"].map(|step| read(&format!("{step}.snapshot.txt")));
    let pictures =
        ["01", "02", "03", "04"].map(|step| picture(&scratch.join(format!("out/{step}.png"))));
    let state = snapshot::from_json(&read("02.state.json")).expect("a state");
    let shot = run(&scratch, &["shot", "--board", "out/02.state.json", "--out", "again.png"]);
    let complaint = String::from_utf8_lossy(&shot.stderr);
    assert!(shot.status.success(), "the state renders: {complaint}");
    let again = picture(&scratch.join("again.png"));
    let files = fs::read_dir(scratch.join("out")).expect("the output directory").count();
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");

    let details = "details a-two \"a-two\\nTwo\\nblocked\\nwaits for a-one\\nin plan alpha\\n\
                   Depends on\\na-one\" at 900,0 380x800\n";
    let selected = format!(
        "edge a-one->a-two \"\" at 44,100 1x9\n\
         lane alpha \"alpha\" at 16,16 260x28\n\
         card a-one \"ready\" at 16,52 260x48\n\
         card a-two \"blocked\" at 16,108 260x48 selected\n{details}"
    );
    let heading = "lane alpha \"alpha: 2 folded\" at 16,16 260x28\n";
    let folded = format!("{heading}{details}");
    let expected = [selected.as_str(), &folded, heading, ""];
    assert_eq!(texts, expected, "the text after each step");
    assert_eq!(state.view().selected.as_deref(), Some("a-two"), "still selected");
    assert!(state.view().folded.contains("alpha"), "and folded");
    assert_eq!(
        differing(&pictures[1], &again),
        0,
        "the second step's state renders to its picture"
    );
    assert!(differing(&pictures[0], &pictures[1]) > 0, "folding the lane changes the picture");
    let mut pixels = pictures[3].pixels();
    let first = pixels.next().expect("a picture has a pixel");
    assert!(pixels.all(|pixel| pixel == first), "nothing is left in the window");
    assert_eq!(files, 12, "three files for each step");
}

// Goal: a run that fails says so in its exit code and its message: a script with an unknown action
// runs no step, one whose second action does not fit the board keeps the files of the first, and
// a state that cannot be read writes no picture.
#[test]
fn a_failure_shows_in_the_exit_code() {
    let steps = r#"[{"action": "zoom", "percent": 50}, {"action": "select", "task": "x"}]"#;
    let scratch = directory(Fixture { name: "failure", steps });
    fs::write(scratch.join("fly.json"), r#"[{"action": "fly"}]"#).expect("writable");
    let script = |file: &str, output: &str| {
        run(&scratch, &["script", file, "--board", "board.json", "--out", output])
    };
    let unknown = script("fly.json", "unknown");
    let refused = script("steps.json", "refused");
    let shot = run(&scratch, &["shot", "--board", "missing.json", "--out", "shot.png"]);
    let exists = |name: &str| scratch.join(name).exists();
    let (ran, first, second) =
        (exists("unknown"), exists("refused/01.png"), exists("refused/02.png"));
    let drawn = exists("shot.png");
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    for (output, expected) in [
        (&unknown, "step 1 of the script: unknown action \"fly\""),
        (&refused, "the board has no task `x`"),
        (&shot, "missing.json"),
    ] {
        let messages = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "the run fails: {messages}");
        assert!(messages.starts_with("taskui: "), "{messages}");
        assert!(messages.contains(expected), "{messages}");
    }
    assert!(!ran, "no step of the unknown action's script ran");
    assert!(first, "the first step's picture stays");
    assert!(!second, "the second step has none");
    assert!(!drawn, "no state, no picture");
}

// Goal: an agent sees the live board too: a search and a changed task show in the picture, and a
// script's refresh of an unchanged board changes nothing. Method: search and end the search,
// refresh from the unchanged file, and render the state after that once more with a task marked as
// changed; compare the pictures, and the snapshot's status line.
#[test]
fn a_script_searches_and_refreshes() {
    let steps = r#"[{"action": "search", "text": "TWO"},
                    {"action": "end-search"},
                    {"action": "refresh"}]"#;
    let scratch = directory(Fixture { name: "live", steps });
    let ran = run(&scratch, &["script", "steps.json", "--board", "board.json", "--out", "out"]);
    let messages = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "the script runs: {messages}");
    let read = |name: &str| fs::read_to_string(scratch.join("out").join(name)).expect("a file");
    let text = read("01.snapshot.txt");
    let (plain, state) = (read("02.state.json"), read("03.state.json"));
    let marked = state.replace("\"changed\": []", "\"changed\": [\"a-one\"]");
    fs::write(scratch.join("marked.json"), &marked).expect("the state is written");
    let shot = run(&scratch, &["shot", "--board", "marked.json", "--out", "marked.png"]);
    let complaint = String::from_utf8_lossy(&shot.stderr);
    assert!(shot.status.success(), "the state renders: {complaint}");
    let pictures = ["out/01.png", "out/02.png", "out/03.png", "marked.png"]
        .map(|name| picture(&scratch.join(name)));
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");

    assert!(text.contains("card a-one \"ready\" at 16,52 260x48 dimmed\n"), "{text}");
    let status = "status status \"search \\\"TWO\\\": 1 of 2 tasks\" at 0,772 1280x28\n";
    assert!(text.ends_with(status), "{text}");
    assert_eq!(state, plain, "a refresh without news changes nothing");
    assert_ne!(marked, state, "a task is marked");
    assert!(differing(&pictures[0], &pictures[1]) > 0, "the search shows");
    assert_eq!(differing(&pictures[1], &pictures[2]), 0, "the same board");
    let within = |column: u32, row: u32| (500..552).contains(&column) && (104..160).contains(&row);
    let pairs = pictures[2].enumerate_pixels().zip(pictures[3].pixels());
    let dots = pairs.filter(|((column, row, one), other)| within(*column, *row) && one != other);
    assert!(dots.count() > 0, "a dot in the upper right corner of its card, at twice the size");
}

// Goal: a script's refresh reads the file of its board again. Method: a board in the place where
// the first step's snapshot goes, which is no board, so that the refresh after that step fails.
#[test]
fn a_scripts_refresh_reads_the_file_again() {
    let steps = r#"[{"action": "end-search"}, {"action": "refresh"}]"#;
    let scratch = directory(Fixture { name: "again", steps });
    let out = scratch.join("out");
    fs::create_dir(&out).expect("the temporary directory is writable");
    fs::write(out.join("01.snapshot.txt"), BOARD).expect("writable");
    let board = "out/01.snapshot.txt";
    let ran = run(&scratch, &["script", "steps.json", "--board", board, "--out", "out"]);
    let (first, second) = (out.join("01.png").exists(), out.join("02.png").exists());
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");

    let messages = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "the refresh fails: {messages}");
    assert!(messages.contains(board), "it names the file: {messages}");
    assert!(first, "the step before it ran");
    assert!(!second, "the refresh leaves no picture");
}
