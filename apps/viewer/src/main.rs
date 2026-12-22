//! `viewer render <png>`: renders the fixed label headlessly and writes it to the PNG path given
//! (ADR-20261217-0004, point 7), until the app has states to render.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included, so a run is judged by its exit code.

use std::env;
use std::process::ExitCode;

use viewer::headless::{FIXED_LABEL, Label, WINDOW, refuse_blank, render};

/// The usage message for arguments that name no command the binary has.
const USAGE: &str = "usage: viewer render <png>: renders the fixed label to that PNG file";

/// The usage message for an empty PNG path.
const EMPTY_PATH: &str = "usage: viewer render <png>: the PNG path is empty";

fn main() -> ExitCode {
    let output = match render_path(env::args()) {
        Ok(output) => output,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::FAILURE;
        }
    };
    let rendered = match render(Label::new(FIXED_LABEL), WINDOW) {
        Ok(shot) => shot,
        Err(error) => {
            eprintln!("viewer: cannot render the label: {error:#}");
            return ExitCode::FAILURE;
        }
    };
    let shot = match refuse_blank(rendered) {
        Ok(shot) => shot,
        Err(reason) => {
            eprintln!("viewer: {reason}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = shot.image.save(&output) {
        eprintln!("viewer: cannot write {output}: {error}");
        return ExitCode::FAILURE;
    }
    println!("wrote {output} ({}x{})", shot.image.width(), shot.image.height());
    ExitCode::SUCCESS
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
    let given: Vec<String> = arguments.skip(1).take(3).collect();
    let [command, output] = given.as_slice() else {
        return Err(USAGE);
    };
    if command != "render" {
        return Err(USAGE);
    }
    if output.is_empty() {
        return Err(EMPTY_PATH);
    }
    assert!(!output.is_empty(), "the PNG path is not empty");
    Ok(output.clone())
}

#[cfg(test)]
mod tests {
    use super::{EMPTY_PATH, USAGE, render_path};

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
}
