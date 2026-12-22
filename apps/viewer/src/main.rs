//! The app's headless commands (ADR-20261217-0004, point 7):
//!
//! - `viewer render <png>` renders the state that the app starts in to that PNG file;
//! - `viewer run <script> <directory>` runs a script of actions ([`viewer::script`]). Once all of
//!   it has run, it writes the state after each action as JSON, its text snapshot and its render to
//!   the directory, as `<n>.json`, `<n>.txt` and `<n>.png`, where `<n>` is the action's place in
//!   the script, from `001`. An export with a relative path lands there too.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included, so a run is judged by its exit code.

use std::path::Path;
use std::process::ExitCode;
use std::{env, fs};

use anyhow::{Context as _, Result, anyhow};
use viewer::app::State;
use viewer::headless::{measurer, refuse_blank, render_state};
use viewer::{script, snapshot};

/// The usage message for arguments that are no command, an empty PNG path aside.
const USAGE: &str = "usage: viewer render <png>: renders the app's first state to that PNG file\n\
                     usage: viewer run <script> <directory>: runs a script of actions, and \
                     writes each step's state, text and PNG to that directory";

/// The usage message for an empty PNG path.
const EMPTY_PATH: &str = "usage: viewer render <png>: the PNG path is empty";

fn main() -> ExitCode {
    let done = match run_paths(env::args()) {
        Some((script, directory)) => run(Path::new(&script), Path::new(&directory)),
        None => match render_path(env::args()) {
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

/// Runs the script in the file `script`, and writes each step's files to `directory`, which it
/// creates if it is missing.
///
/// # Errors
///
/// A file that cannot be read or written, a script that is refused or fails, or a state that
/// does not render.
fn run(script: &Path, directory: &Path) -> Result<()> {
    let text = fs::read_to_string(script).with_context(|| format!("read {}", script.display()))?;
    let actions = script::parse(&text)?;
    fs::create_dir_all(directory).with_context(|| format!("create {}", directory.display()))?;
    let steps = script::run(State::initial(), &actions, directory, &measurer())?;
    assert_eq!(steps.len(), actions.len(), "a step for each action");
    for (step, place) in steps.iter().zip(1_u32..) {
        let base = directory.join(format!("{place:03}"));
        for (extension, content) in
            [("json", snapshot::to_json(step.state)), ("txt", step.text.clone())]
        {
            let file = base.with_extension(extension);
            fs::write(&file, content).with_context(|| format!("write {}", file.display()))?;
        }
        write_render(step.state, &base.with_extension("png"))?;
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

/// The script's path and the output directory of `viewer run <script> <directory>`, read from
/// the binary's arguments, the program's path first; `None` for any other arguments, or if
/// either path is empty.
fn run_paths<Arguments>(arguments: Arguments) -> Option<(String, String)>
where
    Arguments: Iterator<Item = String>,
{
    let given: Vec<String> = arguments.skip(1).take(4).collect();
    let [command, script, directory] = given.as_slice() else {
        return None;
    };
    if command != "run" || script.is_empty() || directory.is_empty() {
        return None;
    }
    assert!(!script.is_empty(), "the script's path is not empty");
    assert!(!directory.is_empty(), "the directory's path is not empty");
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
    match arguments.skip(1).take(3).collect::<Vec<String>>().as_slice() {
        [command, output] if command == "render" && !output.is_empty() => Ok(output.clone()),
        [command, _] if command == "render" => Err(EMPTY_PATH),
        _ => Err(USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::{EMPTY_PATH, USAGE, render_path, run_paths};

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
}
