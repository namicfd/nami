//! The `taskui` app: a gpui board of nami's plans and claims (ADR-20261201-2115).
//!
//! The state is plain Rust ([`board`]); gpui only draws it ([`view`]). Every board also renders
//! headlessly to an image ([`headless`]), so that agents, who cannot see a window, can test it.
//!
//! The plans and claims are read into the [`model`], which `taskui state` prints as JSON, and
//! [`layout`] places its tasks by their dependencies. The drawing does not use them yet.

pub mod board;
pub mod headless;
pub mod layout;
pub mod model;
pub mod view;

/// What a run of the binary does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `taskui state`: print the board of the plans and claims as JSON.
    State,
    /// `taskui <png>`: render the fixed board to this path.
    Render(String),
}

/// The command that the binary's arguments give, the program's path first. A PNG file named
/// `state` needs a path such as `./state`.
///
/// # Errors
///
/// The usage message to print, unless the arguments are one of the commands.
pub fn command<Arguments>(arguments: Arguments) -> Result<Command, String>
where
    Arguments: Iterator<Item = String>,
{
    match output_path(arguments) {
        Ok(argument) if argument == "state" => Ok(Command::State),
        Ok(output) => Ok(Command::Render(output)),
        Err(usage) => Err(format!(
            "{usage}\nusage: taskui state: prints the board of the plans and claims as JSON"
        )),
    }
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
    use super::{Command, command, output_path};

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

    // Goal: `state` alone is the state command, any other single argument that is not empty a PNG
    // path, and an error names both commands.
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
}
