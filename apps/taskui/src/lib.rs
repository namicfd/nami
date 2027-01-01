//! The `taskui` app: a gpui board of nami's plans and claims (ADR-20261201-2115).
//!
//! The plans and claims are read into the [`model`], and the state ([`app`]) says how the window
//! shows them. It is plain Rust, as are its actions, what the mouse and the keys mean
//! ([`input`]) and the visible elements ([`scene`]); gpui only draws those and hands over the input
//! ([`view`]). Every state also renders headlessly to an image ([`headless`]), runs a script of
//! actions ([`script`]), and is written as JSON and text ([`snapshot`]), so that agents, who cannot
//! see a window, can test it.
//!
//! The cards ([`board`]) stand in a lane per plan, in rows by their dependencies ([`layout`]), with
//! an edge for each dependency ([`chart`]), and a panel shows the selected task ([`details`]).
//! [`window`] opens the board on the desktop, and [`live`] reads it again while it is open.

pub mod app;
pub mod board;
pub mod chart;
pub mod details;
pub mod headless;
pub mod input;
pub mod layout;
pub mod live;
pub mod model;
pub mod scene;
pub mod script;
pub mod snapshot;
pub mod view;
pub mod window;

/// The usage of the commands other than `taskui <png>`.
const USAGE: &str = "usage: taskui open [--board <state.json>]: opens a window on that state, or \
                     on the board of the plans and claims, and reads it again every 30 seconds. \
                     Keys: / searches and escape ends the search, r reads the board again, a shows \
                     every task or the now view, c highlights the critical path\n\
                     usage: taskui state: prints the board of the plans and claims as JSON\n\
                     usage: taskui shot [--board <state.json>] --out <file.png>: renders that \
                     state, or the board of the plans and claims, to that PNG file\n\
                     usage: taskui script <steps.json> [--board <state.json>] --out <dir>: runs a \
                     script of actions on that state, or on the board of the plans and claims, and \
                     writes each step's PNG, state and text to that directory";

/// What a run of the binary does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `taskui open`: open a window on the state in this file, or on the board of the checkout.
    Open(Option<String>),
    /// `taskui state`: print the board of the plans and claims as JSON.
    State,
    /// `taskui <png>`: render the fixed board to this path.
    Render(String),
    /// `taskui shot`: render a state to the PNG file `options.output`.
    Shot(Options),
    /// `taskui script`: run a script, and write its steps to the directory `options.output`.
    Script {
        /// The script's path.
        steps: String,
        /// The options after it.
        options: Options,
    },
}

/// The options of `taskui shot` and `taskui script`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The path of the state to show, `--board`; without it, the board of the checkout.
    pub board: Option<String>,
    /// The path to write to, `--out`.
    pub output: String,
}

/// The command that the binary's arguments give, the program's path first. A PNG file named
/// `open`, `state`, `shot` or `script` needs a path such as `./state`.
///
/// # Errors
///
/// The usage message to print, unless the arguments are one of the commands.
pub fn command<Arguments>(arguments: Arguments) -> Result<Command, String>
where
    Arguments: Iterator<Item = String>,
{
    let given: Vec<String> = arguments.collect();
    let words: Vec<&str> = given.iter().skip(1).map(String::as_str).collect();
    let found = match words.as_slice() {
        ["open"] => Some(Command::Open(None)),
        ["open", "--board", path] if !path.is_empty() && !path.starts_with("--") => {
            Some(Command::Open(Some((*path).to_owned())))
        }
        ["state"] => Some(Command::State),
        ["shot", rest @ ..] => options(rest).map(Command::Shot),
        // A first word like an option is a forgotten script, not one of that name.
        ["script", steps, rest @ ..] if !steps.is_empty() && !steps.starts_with("--") => {
            options(rest).map(|options| Command::Script { steps: (*steps).to_owned(), options })
        }
        ["open" | "script", ..] => None,
        _ => return output_path(given.into_iter()).map(Command::Render).map_err(with_usage),
    };
    found.ok_or_else(|| USAGE.to_owned())
}

/// `usage` with the usage of the other commands below it.
fn with_usage(usage: String) -> String {
    usage + "\n" + USAGE
}

/// The options that `words` give, each at most once and in any order; `None` for any other words,
/// an empty path, one that starts with `--`, which is an option whose path was forgotten, or no
/// `--out`.
fn options(words: &[&str]) -> Option<Options> {
    let (mut board, mut output) = (None, None);
    for pair in words.chunks(2) {
        let (place, path) = match pair {
            ["--board", path] => (&mut board, path),
            ["--out", path] => (&mut output, path),
            _ => return None,
        };
        if path.is_empty() || path.starts_with("--") || place.is_some() {
            return None;
        }
        *place = Some((*path).to_owned());
    }
    Some(Options { board, output: output? })
}

/// The PNG path that the binary writes to, read from its arguments, the program's path first.
///
/// # Errors
///
/// The usage message to print, unless exactly one argument follows the program's path and it
/// is not empty.
pub fn output_path<Arguments>(arguments: Arguments) -> Result<String, String>
where
    Arguments: Iterator<Item = String>,
{
    let mut given = arguments.skip(1);
    let (Some(output), None) = (given.next(), given.next()) else {
        return Err("usage: taskui <png>: renders the fixed board to that PNG file".to_owned());
    };
    if output.is_empty() {
        return Err("usage: taskui <png>: the PNG path is empty".to_owned());
    }
    assert!(!output.is_empty(), "the PNG path is not empty");
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::{Command, Options, USAGE, command, output_path};

    /// What `output_path` returns for the arguments of a run, the program's path first.
    fn run(arguments: &[&str]) -> Result<String, String> {
        assert!(!arguments.is_empty(), "a run's arguments start with the program's path");
        output_path(arguments.iter().map(|&argument| argument.to_owned()))
    }

    // Goal: the binary writes to the one path given after its own, and refuses no path, an
    // empty one and two, so that it never takes its own path for the PNG's and writes over
    // itself.
    #[test]
    fn the_one_argument_is_the_png_path() {
        assert_eq!(run(&["taskui", "out.png"]), Ok("out.png".to_owned()), "one path");
        let usage = "usage: taskui <png>: renders the fixed board to that PNG file";
        assert_eq!(run(&["taskui"]), Err(usage.to_owned()), "no path");
        assert_eq!(run(&["taskui", "a", "b"]), Err(usage.to_owned()), "two paths");
        let empty = "usage: taskui <png>: the PNG path is empty";
        assert_eq!(run(&["taskui", ""]), Err(empty.to_owned()), "an empty path");
    }

    // Goal: `state` alone is the state command, any other single argument a PNG path unless it is
    // empty, `open`, `shot` or `script`, and no argument, or one too many after `state`, gives an
    // error that names `taskui <png>` and `taskui state`.
    #[test]
    fn the_command_is_state_or_a_png_path() {
        let given =
            |arguments: &[&str]| command(arguments.iter().map(|&argument| argument.to_owned()));
        assert_eq!(given(&["taskui", "state"]), Ok(Command::State), "the state command");
        let render = |path: &str| Ok(Command::Render(path.to_owned()));
        assert_eq!(given(&["taskui", "out.png"]), render("out.png"), "a PNG path");
        assert_eq!(given(&["taskui", "./state"]), render("./state"), "a file named state");
        for arguments in [&["taskui"][..], &["taskui", "state", "more"]] {
            let usage = given(arguments).expect_err("no command");
            assert!(usage.contains("usage: taskui <png>"), "{usage}");
            assert!(usage.contains("usage: taskui state"), "{usage}");
        }
    }

    // Goal: `shot` and `script` take their paths from their options in any order, the board's
    // being optional, and every other form is refused with the usage, so that a mistyped command
    // writes nowhere.
    #[test]
    fn the_shot_and_script_commands_take_options() {
        let given =
            |arguments: &[&str]| command(arguments.iter().map(|&argument| argument.to_owned()));
        let options = |board: Option<&str>| Options {
            board: board.map(str::to_owned),
            output: "out".to_owned(),
        };
        let script = |board: Option<&str>| Command::Script {
            steps: "s".to_owned(),
            options: options(board),
        };
        for (arguments, expected) in [
            (&["taskui", "shot", "--out", "out"][..], Command::Shot(options(None))),
            (
                &["taskui", "shot", "--board", "b", "--out", "out"],
                Command::Shot(options(Some("b"))),
            ),
            (
                &["taskui", "shot", "--out", "out", "--board", "b"],
                Command::Shot(options(Some("b"))),
            ),
            (&["taskui", "script", "s", "--out", "out"], script(None)),
            (&["taskui", "script", "s", "--board", "b", "--out", "out"], script(Some("b"))),
        ] {
            assert_eq!(given(arguments), Ok(expected), "{arguments:?}");
        }
        for refused in [
            &["taskui", "shot"][..],
            &["taskui", "shot", "out"],
            &["taskui", "shot", "--out"],
            &["taskui", "shot", "--out", ""],
            &["taskui", "shot", "--out", "--board"],
            &["taskui", "shot", "--board", "--out", "--out", "a"],
            &["taskui", "shot", "--board", "b"],
            &["taskui", "shot", "--out", "a", "--out", "b"],
            &["taskui", "shot", "--out", "a", "--size", "b"],
            &["taskui", "script"],
            &["taskui", "script", "s"],
            &["taskui", "script", "", "--out", "out"],
            &["taskui", "script", "--out", "out"],
            &["taskui", "script", "s", "--out", "--board"],
        ] {
            assert_eq!(given(refused), Err(USAGE.to_owned()), "{refused:?}");
        }
    }

    // Goal: `open` takes a state's file or none, and every other form is refused with the usage,
    // so that it is never taken for a PNG path.
    #[test]
    fn the_open_command_takes_a_board() {
        let given =
            |arguments: &[&str]| command(arguments.iter().map(|&argument| argument.to_owned()));
        assert_eq!(given(&["taskui", "open"]), Ok(Command::Open(None)), "the checkout's board");
        let file = Ok(Command::Open(Some("b".to_owned())));
        assert_eq!(given(&["taskui", "open", "--board", "b"]), file, "a state's file");
        for refused in [
            &["taskui", "open", "b"][..],
            &["taskui", "open", "--board"],
            &["taskui", "open", "--board", ""],
            &["taskui", "open", "--board", "--out"],
            &["taskui", "open", "--out", "b"],
            &["taskui", "open", "--board", "b", "more"],
        ] {
            assert_eq!(given(refused), Err(USAGE.to_owned()), "{refused:?}");
        }
    }

    // Goal: an option in the place of the script is refused, whatever its name, since the script
    // was forgotten, and not run as a file of that name.
    #[test]
    fn an_option_is_no_script() {
        let words = ["taskui", "script", "--steps", "--out", "out"];
        assert_eq!(command(words.map(str::to_owned).into_iter()), Err(USAGE.to_owned()));
    }

    // Goal: a run without arguments prints the usage of every command, `taskui <png>` first, each
    // on a line of its own.
    #[test]
    fn no_argument_gives_every_usage() {
        let usage = command(["taskui".to_owned()].into_iter()).expect_err("no command");
        let first = "usage: taskui <png>: renders the fixed board to that PNG file";
        assert_eq!(usage, format!("{first}\n{USAGE}"), "a line, then the others");
    }
}
