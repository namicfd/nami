//! The app's commands, the first two headless (ADR-20261217-0004, point 7):
//!
//! - `viewer render <png>` renders the state that the app starts in to that PNG file;
//! - `viewer run <script> <directory>` runs a script of actions ([`viewer::script`]). Once all of
//!   it has run, it writes the state after each action as JSON, its text snapshot and its render to
//!   the directory, as `<n>.json`, `<n>.txt` and `<n>.png`, where `<n>` is the action's place in
//!   the script, from `001`. An export with a relative path lands there too, and is overwritten if
//!   it has the name of one of those files;
//! - `viewer open [<script>]` opens the app in a window, on Linux on a Wayland desktop, and ends
//!   when the window is closed. With a script it runs that first, and opens the window on the state
//!   it leaves. It writes no files but the script's exports, whose relative paths are taken from
//!   the directory that the command was started in.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a headless render of one colour included, so a run is judged by its exit code.

use std::cell::Cell;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::{env, fs};

use anyhow::{Context as _, Result, anyhow, ensure};
use gpui::{QuitMode, WindowHandle};
use viewer::app::State;
#[cfg(target_os = "linux")]
use viewer::display;
use viewer::headless::{measurer, refuse_blank, render_state};
use viewer::window::AppView;
use viewer::{script, snapshot, window};

/// The usage message for arguments that are no command, an empty PNG path aside.
const USAGE: &str = "usage: viewer render <png>: renders the app's first state to that PNG file\n\
                     usage: viewer run <script> <directory>: runs a script of actions, and \
                     writes each step's state, text and PNG to that directory\n\
                     usage: viewer open [<script>]: opens a window, on the state that the script \
                     of actions leaves";

/// The usage message for an empty PNG path.
const EMPTY_PATH: &str = "usage: viewer render <png>: the PNG path is empty";

fn main() -> ExitCode {
    let done = match (open_arguments(env::args()), run_paths(env::args())) {
        (Some(given), _) => open(given.script.as_deref().map(Path::new)),
        (None, Some((script, directory))) => run(Path::new(&script), Path::new(&directory)),
        (None, None) => match render_path(env::args()) {
            Ok(output) => write_render(State::initial(), Path::new(&output)),
            Err(usage) => {
                eprintln!("{usage}");
                return ExitCode::FAILURE;
            }
        },
    };
    if let Err(error) = done {
        eprintln!("viewer: {error:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Opens the app in a window, on the state that the script in the file `script` leaves, or on the
/// first state without one, and returns once the window is closed. On macOS it does not return:
/// gpui ends the process itself then, with exit code 0.
///
/// If gpui cannot make the window, as without a graphics driver, it panics with the reason: gpui
/// is running by then, and passes no error on.
///
/// # Errors
///
/// A script that cannot be read, is refused or fails, no display to open a window on, or a window
/// that ends without being closed, as when the compositor goes away.
fn open(script: Option<&Path>) -> Result<()> {
    let actions = script.map_or_else(|| Ok(Vec::new()), script::read)?;
    #[cfg(target_os = "linux")]
    display::check(&gpui::GraphicalEnvironment::detect())?;
    let application = window::application().with_quit_mode(QuitMode::LastWindowClosed);
    let state = window::state_after(&actions, application.text_system())?;
    let closed = Rc::new(Cell::new(false));
    let closing = Rc::clone(&closed);
    application.run(move |app| {
        app.on_window_closed(move |_, _| closing.set(true)).detach();
        let _: WindowHandle<AppView> = window::open(state, app).expect("gpui opens the window");
        app.activate(true);
    });
    ensure!(closed.get(), "the connection to the compositor ended before the window was closed");
    Ok(())
}

/// Runs the script in the file `script`, and writes each step's files to `directory`, which it
/// creates if it is missing.
///
/// # Errors
///
/// A file that cannot be read or written, a script that is refused or fails, or a state that
/// does not render.
fn run(script: &Path, directory: &Path) -> Result<()> {
    let actions = script::read(script)?;
    fs::create_dir_all(directory).with_context(|| format!("create {}", directory.display()))?;
    let steps = script::run(State::initial(), &actions, directory, &measurer())?;
    assert_eq!(steps.len(), actions.len(), "a step for each action");
    for (step, place) in steps.iter().zip(1_u32..) {
        let base = directory.join(format!("{place:03}"));
        for (extension, content) in
            [("json", snapshot::to_json(&step.state)), ("txt", step.text.clone())]
        {
            let file = base.with_extension(extension);
            fs::write(&file, content).with_context(|| format!("write {}", file.display()))?;
        }
        write_render(step.state.clone(), &base.with_extension("png"))?;
    }
    Ok(())
}

/// Renders `state` and writes it to the PNG file `output`.
///
/// # Errors
///
/// The state does not render, renders as one colour, or the file cannot be written.
fn write_render(state: State, output: &Path) -> Result<()> {
    let rendered = render_state(state).context("render the state")?;
    let shot = refuse_blank(rendered).map_err(|reason| anyhow!(reason))?;
    shot.image.save(output).with_context(|| format!("write {}", output.display()))?;
    println!("wrote {} ({}x{})", output.display(), shot.image.width(), shot.image.height());
    Ok(())
}

/// The arguments of `viewer open [<script>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenArguments {
    /// The path of the script to run first, if one was given.
    script: Option<String>,
}

/// The arguments of `viewer open [<script>]`, read from the binary's arguments, the program's path
/// first; `None` for any other arguments, or if the script's path is empty.
fn open_arguments<Arguments>(arguments: Arguments) -> Option<OpenArguments>
where
    Arguments: Iterator<Item = String>,
{
    // One more than the longest form takes, so that an argument too many is seen and refused.
    // #[gamma::skip(literal.int_increment, reason = "any argument too many is refused")]
    let read_max = 3;
    match arguments.skip(1).take(read_max).collect::<Vec<String>>().as_slice() {
        [command] if command == "open" => Some(OpenArguments { script: None }),
        [command, script] if command == "open" && !script.is_empty() => {
            Some(OpenArguments { script: Some(script.clone()) })
        }
        _ => None,
    }
}

/// The script's path and the output directory of `viewer run <script> <directory>`, read from
/// the binary's arguments, the program's path first; `None` for any other arguments, or if
/// either path is empty.
fn run_paths<Arguments>(arguments: Arguments) -> Option<(String, String)>
where
    Arguments: Iterator<Item = String>,
{
    // One more than the longest form takes, so that an argument too many is seen and refused.
    // #[gamma::skip(literal.int_increment, reason = "any argument too many is refused")]
    let read_max = 4;
    let given: Vec<String> = arguments.skip(1).take(read_max).collect();
    let [command, script, directory] = given.as_slice() else {
        return None;
    };
    if command != "run" || script.is_empty() || directory.is_empty() {
        return None;
    }
    Some((script.clone(), directory.clone()))
}

/// The PNG path of `viewer render <png>`, read from the binary's arguments, the program's path
/// first.
///
/// # Errors
///
/// The usage message to print, unless the arguments after the program's path are exactly
/// `render` and one path that is not empty.
fn render_path<Arguments>(arguments: Arguments) -> Result<String, &'static str>
where
    Arguments: Iterator<Item = String>,
{
    // One more than the longest form takes, so that an argument too many is seen and refused.
    // #[gamma::skip(literal.int_increment, reason = "any argument too many is refused")]
    let read_max = 3;
    match arguments.skip(1).take(read_max).collect::<Vec<String>>().as_slice() {
        [command, output] if command == "render" && !output.is_empty() => Ok(output.clone()),
        [command, _] if command == "render" => Err(EMPTY_PATH),
        _ => Err(USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::{EMPTY_PATH, OpenArguments, USAGE, open_arguments, render_path, run_paths};

    /// What `render_path` returns for the arguments of a run, the program's path first.
    fn run(arguments: &[&str]) -> Result<String, &'static str> {
        assert!(!arguments.is_empty(), "a run's arguments start with the program's path");
        render_path(arguments.iter().map(|&argument| argument.to_owned()))
    }

    // Goal: `viewer render <png>` writes to the one path after `render`, and the binary refuses
    // every other form: no command, another command, no path, an empty path and two paths, so
    // that it never takes its own path or the command's name for the PNG's and writes over it.
    #[test]
    fn the_render_command_takes_one_png_path() {
        assert_eq!(run(&["viewer", "render", "out.png"]), Ok("out.png".to_owned()), "one path");
        assert_eq!(run(&["viewer"]), Err(USAGE), "no command");
        assert_eq!(run(&["viewer", "out.png"]), Err(USAGE), "no command before the path");
        assert_eq!(run(&["viewer", "draw", "out.png"]), Err(USAGE), "another command");
        assert_eq!(run(&["viewer", "render"]), Err(USAGE), "no path");
        assert_eq!(run(&["viewer", "render", "a", "b"]), Err(USAGE), "two paths");
        assert_eq!(run(&["viewer", "render", ""]), Err(EMPTY_PATH), "an empty path");
    }

    // Goal: `viewer run <script> <directory>` takes exactly those two paths, in that order, and
    // no other form is taken for it, so that `viewer render <png>` stays the other command.
    #[test]
    fn the_run_command_takes_a_script_and_a_directory() {
        let paths = |arguments: &[&str]| run_paths(arguments.iter().map(|&one| one.to_owned()));
        let taken = Some(("steps.txt".to_owned(), "out".to_owned()));
        assert_eq!(paths(&["viewer", "run", "steps.txt", "out"]), taken, "a script, a directory");
        for refused in [
            &["viewer"][..],
            &["viewer", "render", "out.png"],
            &["viewer", "render", "steps.txt", "out"],
            &["viewer", "run", "steps.txt"],
            &["viewer", "run", "steps.txt", "out", "more"],
            &["viewer", "run", "", "out"],
            &["viewer", "run", "steps.txt", ""],
        ] {
            assert_eq!(paths(refused), None, "{refused:?}");
        }
    }

    // Goal: `viewer open` takes no script or one, and no other form is taken for it, so that a
    // mistyped command prints the usage instead of opening a window.
    #[test]
    fn the_open_command_takes_at_most_one_script() {
        let given =
            |arguments: &[&str]| open_arguments(arguments.iter().map(|&one| one.to_owned()));
        let plain = Some(OpenArguments { script: None });
        assert_eq!(given(&["viewer", "open"]), plain, "no script");
        let scripted = Some(OpenArguments { script: Some("steps.txt".to_owned()) });
        assert_eq!(given(&["viewer", "open", "steps.txt"]), scripted, "a script");
        for refused in [
            &["viewer"][..],
            &["viewer", "render", "open"],
            &["viewer", "run", "open", "out"],
            &["viewer", "open", ""],
            &["viewer", "open", "steps.txt", "more"],
        ] {
            assert_eq!(given(refused), None, "{refused:?}");
        }
    }

    // Goal: a lone word that is not `open`, such as another command without its paths, opens no
    // window, so that the usage is printed. Method: read each such word as `viewer open`.
    #[test]
    fn a_lone_word_that_is_not_open_opens_no_window() {
        for word in ["render", "run", "opens", ""] {
            let given = ["viewer", word].map(str::to_owned);
            assert_eq!(open_arguments(given.into_iter()), None, "{word:?}");
        }
    }
}
