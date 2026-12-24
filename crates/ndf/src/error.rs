//! The errors of writing, reading and listing `.ndf` outputs. Each is one line that names the
//! file, what is wrong and the fix (ADR-0041; ADR-20261217-0003, point 7).

use core::{error, fmt};
use std::io;
use std::path::Path;

use crate::toml::echo;

/// The fix for an output that a reader's check refuses (ADR-20261217-0003, point 7).
pub const FIX_DAMAGED: &str = "write the output again";

/// The fix for an operating system's refusal to create, write, rename or remove.
pub const FIX_WRITE: &str = "check that the directory exists, is writable and has space";

/// The fix for an operating system's refusal to read.
pub const FIX_READ: &str = "check that the path names an output that you may read";

/// The fix for an output of another major version, or with a feature this build does not know.
pub const FIX_NEWER: &str = "read it with a build of nami that reads it";

/// The fix for a directory that the writer would remove, which holds a file it does not name.
pub const FIX_FOREIGN: &str = "move the file out of the directory, or remove it";

/// An output that could not be written, read or listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// What went wrong, for code that reacts to it.
    pub reason: Reason,
    /// One line: the file's path, and its line when one holds the problem, what went wrong,
    /// and the fix.
    pub message: Box<str>,
}

/// What went wrong with an output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The operating system refused to create, write, read, rename or remove a file or a
    /// directory.
    System,
    /// The output is damaged, cut short, or not an output: it fails a check of
    /// ADR-20261217-0003, point 7, its index lacks a key or holds one of the wrong type or out of
    /// range, it holds a value that is not finite (ADR-0005), or a directory to list holds more
    /// entries than the listing's bound.
    Damaged,
    /// The output is of another major version than this build reads.
    Version,
    /// The output's `[requires]` names a feature that this build does not know.
    Feature,
    /// A directory that the writer removes holds a file that the writer does not name.
    Foreign,
}

/// Where an error lies: a file, and the line of it that holds the problem, if one does.
#[derive(Clone, Copy, Debug)]
pub struct Place<'path> {
    /// The file or the directory.
    pub path: &'path Path,
    /// The line, counted from one, of a text file.
    pub line: Option<u32>,
}

/// What is wrong, with no place yet: the reason and the problem in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Why the output is refused.
    pub reason: Reason,
    /// The line of the text that holds the problem, if one does.
    pub line: Option<u32>,
    /// What is wrong, on one line, without the place or the fix.
    pub text: String,
}

impl Error {
    /// An error at `place`: `path:line: problem: fix` on one line, or `path: problem: fix` when
    /// `place` has no line.
    #[must_use]
    pub fn new(reason: Reason, place: Place<'_>, problem: &str, fix: &str) -> Self {
        assert!(!problem.is_empty(), "an error says what went wrong");
        assert!(!fix.is_empty(), "an error names the fix (ADR-0041)");
        let shown = echo(&place.path.to_string_lossy());
        let message = match place.line {
            Some(line) => format!("{shown}:{line}: {problem}: {fix}"),
            None => format!("{shown}: {problem}: {fix}"),
        };
        assert!(!message.contains('\n'), "an output error is one line (ADR-0041): {message}");
        Self { reason, message: message.into_boxed_str() }
    }

    /// The operating system's `refusal` at `path`, with the fix `fix`.
    #[must_use]
    pub fn system(path: &Path, refusal: &io::Error, fix: &str) -> Self {
        let place = Place { path, line: None };
        let error = Self::new(Reason::System, place, &refusal.to_string(), fix);
        assert_eq!(error.reason, Reason::System, "the system refused");
        assert!(error.message.ends_with(fix), "the message ends with the fix");
        error
    }

    /// The problem `problem` of the file at `path`, with the fix its reason calls for.
    #[must_use]
    pub fn from_problem(path: &Path, problem: &Problem) -> Self {
        let fix = match problem.reason {
            Reason::Damaged => FIX_DAMAGED,
            Reason::Version | Reason::Feature => FIX_NEWER,
            Reason::Foreign => FIX_FOREIGN,
            Reason::System => FIX_READ,
        };
        let place = Place { path, line: problem.line };
        let error = Self::new(problem.reason, place, &problem.text, fix);
        assert_eq!(error.reason, problem.reason, "the error keeps the problem's reason");
        assert!(error.message.ends_with(fix), "the message ends with the fix");
        error
    }
}

impl Problem {
    /// A damaged output's problem, on no particular line.
    #[must_use]
    pub fn damaged(text: String) -> Self {
        assert!(!text.is_empty(), "a problem says what is wrong");
        assert!(!text.contains('\n'), "a problem is one line");
        Self { reason: Reason::Damaged, line: None, text }
    }
}

impl fmt::Display for Error {
    /// Writes the message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: an error prints as its message, and a problem on no particular line names the file
    // without one.
    #[test]
    fn an_error_prints_its_file_its_problem_and_its_fix() {
        let problem = Problem::damaged("the table is cut short".to_owned());
        let error = Error::from_problem(Path::new("restart/000000.ndf/blocks"), &problem);
        let expected = "restart/000000.ndf/blocks: the table is cut short: write the output again";
        assert_eq!(error.to_string(), expected);
    }
}
