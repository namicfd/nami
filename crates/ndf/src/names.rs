//! The names of a run's outputs, of each output time's directory and of the files in it
//! (ADR-20261217-0001, points 2 and 7; ADR-20261217-0003, point 1).
//!
//! An output time is `<run>/<name>/NNNNNN.ndf/`, its number in exactly six digits. The writer
//! writes into `NNNNNN.ndf.partial/` and moves an existing `NNNNNN.ndf/` to `NNNNNN.ndf.old/`
//! while it renames the new one into place, so a reader lists only names that end in `.ndf`. A
//! directory holds `index.toml`, `configuration.toml`, `blocks` and the record files
//! `data-000`, `data-001`, …, numbered in as many digits as their count needs, and at least
//! three. The writer and the reader name them through this module, and the listing too.

use core::fmt;

/// The extension of an output time's directory.
pub const EXTENSION: &str = ".ndf";

/// What the writer appends to an output time's directory while it writes into it.
pub const PARTIAL_SUFFIX: &str = ".partial";

/// What the writer appends to an existing output time's directory while it replaces it.
pub const OLD_SUFFIX: &str = ".old";

/// The digits of an output time's number.
pub const NUMBER_DIGITS: u32 = 6;

/// The largest number of an output time: six digits.
pub const NUMBER_MAX: u32 = 999_999;

/// The index's file.
pub const INDEX_FILE: &str = "index.toml";

/// The resolved configuration's file.
pub const CONFIGURATION_FILE: &str = "configuration.toml";

/// The block table's file.
pub const TABLE_FILE: &str = "blocks";

/// What a record file's name starts with, before its number.
pub const RECORD_FILE_PREFIX: &str = "data-";

/// The extension of a `scalars` output's file, `<run>/<name>.jsonl`.
pub const SCALARS_EXTENSION: &str = ".jsonl";

/// The least digits of a record file's number.
const RECORD_FILE_DIGITS_MIN: u32 = 3;

/// The most record files an output time may have: their names then take at most five digits.
pub const RECORD_FILES_MAX: u32 = 100_000;

/// The bytes of the longest name of an output time's directory, `NNNNNN.ndf.partial`.
pub const DIRECTORY_NAME_BYTES_MAX: u32 = 18;

/// The bytes of the longest name of a file in an output time's directory, `configuration.toml`.
pub const FILE_NAME_BYTES_MAX: u32 = 18;

/// The name of an output time's directory, `NNNNNN.ndf`, followed by `suffix`: empty,
/// [`PARTIAL_SUFFIX`] or [`OLD_SUFFIX`].
#[derive(Clone, Copy, Debug)]
pub struct DirectoryName<'suffix> {
    /// The output time's number, at most [`NUMBER_MAX`].
    pub number: u32,
    /// What follows `.ndf`.
    pub suffix: &'suffix str,
}

/// The name of the record file `file` of an output time with `count` record files.
#[derive(Clone, Copy, Debug)]
pub struct RecordFileName {
    /// The file's number, below `count`.
    pub file: u32,
    /// The record files of the output time, from 1 to [`RECORD_FILES_MAX`].
    pub count: u32,
}

impl fmt::Display for DirectoryName<'_> {
    /// Writes `NNNNNN.ndf` and the suffix.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { number, suffix } = *self;
        assert!(number <= NUMBER_MAX, "an output time's number has six digits: {number}");
        // #[gamma::skip(collection.reverse_array, reason = "contains ignores the order")]
        let known = [PARTIAL_SUFFIX, OLD_SUFFIX, ""].contains(&suffix);
        assert!(known, "a directory's suffix is `.partial`, `.old` or none: {suffix:?}");
        write!(f, "{number:06}{EXTENSION}{suffix}")
    }
}

impl fmt::Display for RecordFileName {
    /// Writes `data-` and the file's number in as many digits as the count needs, and at least
    /// three.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { file, count } = *self;
        assert!((1..=RECORD_FILES_MAX).contains(&count), "an output has 1 to 100000 files");
        assert!(file < count, "record file {file} is one of the output's {count}");
        let largest = count - 1;
        // #[gamma::skip(fallback.map_or_to_default, reason = "max takes 3")]
        let digits = largest.checked_ilog10().map_or(
            // #[gamma::skip(literal.int_decrement, literal.int_increment, reason = "max takes 3")]
            1,
            |power| power + 1,
        );
        let width = usize::try_from(digits.max(RECORD_FILE_DIGITS_MIN)).expect("a u32 fits");
        write!(f, "{RECORD_FILE_PREFIX}{file:0width$}")
    }
}

/// The number of the output time whose directory is named `name`, if it is `NNNNNN.ndf`: six
/// ASCII digits and the extension, nothing before or after.
#[must_use]
pub fn finished_number(name: &str) -> Option<u32> {
    let digits = name.strip_suffix(EXTENSION)?;
    let six = usize::try_from(NUMBER_DIGITS).expect("a u32 fits in usize");
    if digits.len() != six || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // #[gamma::skip(try.propagate_to_unwrap, reason = "six ASCII digits parse as a u32")]
    let number: u32 = digits.parse().ok()?;
    assert!(number <= NUMBER_MAX, "six digits make at most 999999: {number}");
    let written = DirectoryName { number, suffix: "" }.to_string();
    assert_eq!(written, name, "the number names the directory");
    Some(number)
}

/// True for the name of an output, as the configuration's rule allows it: lowercase ASCII
/// letters, digits and `_`, starting with a letter (ADR-20261217-0001, point 1).
#[must_use]
pub fn output_name_holds(name: &str) -> bool {
    let starts = name.bytes().next().is_some_and(|first| first.is_ascii_lowercase());
    let rest =
        name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    let holds = starts && rest;
    assert!(!holds || finished_number(name).is_none(), "an output is not named as an output time");
    holds
}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: a record file's number takes three digits up to 1000 files and more beyond, all
    // the files of one output alike, so that they sort by name.
    #[test]
    fn record_file_names_take_as_many_digits_as_the_count_needs() {
        let name = |file, count| RecordFileName { file, count }.to_string();
        assert_eq!(name(0, 1), "data-000");
        assert_eq!(name(7, 1000), "data-007");
        assert_eq!(name(999, 1000), "data-999");
        assert_eq!(name(0, 1001), "data-0000");
        assert_eq!(name(1000, 1001), "data-1000");
        assert_eq!(name(99_999, RECORD_FILES_MAX), "data-99999");
    }

    // Goal: the longest names are those that the constants give, the partial directory's and
    // the configuration's, so that a path built from the constants holds every name.
    #[test]
    fn the_longest_names_are_those_of_the_constants() {
        let length = |text: &str| u32::try_from(text.len()).expect("a name's length fits");
        let partial = DirectoryName { number: NUMBER_MAX, suffix: PARTIAL_SUFFIX }.to_string();
        assert_eq!(length(&partial), DIRECTORY_NAME_BYTES_MAX);
        let old = DirectoryName { number: NUMBER_MAX, suffix: OLD_SUFFIX }.to_string();
        assert!(length(&old) <= DIRECTORY_NAME_BYTES_MAX, "{old} is not longer");
        assert_eq!(length(CONFIGURATION_FILE), FILE_NAME_BYTES_MAX);
        let last = RecordFileName { file: RECORD_FILES_MAX - 1, count: RECORD_FILES_MAX };
        for name in [INDEX_FILE, TABLE_FILE, &last.to_string()] {
            assert!(length(name) <= FILE_NAME_BYTES_MAX, "{name} is not longer");
        }
    }

    // Goal: only `NNNNNN.ndf` names a finished output time: a partial or old directory, another
    // digit count or other characters do not.
    #[test]
    fn only_six_digits_and_the_extension_name_a_finished_output_time() {
        assert_eq!(finished_number("000000.ndf"), Some(0));
        assert_eq!(finished_number("999999.ndf"), Some(999_999));
        let others = ["000000.ndf.partial", "000000.ndf.old", "00000.ndf", "0000000.ndf"];
        for other in others.into_iter().chain(["+00000.ndf", "00000a.ndf", "000000.nd"]) {
            assert_eq!(finished_number(other), None, "{other} names no finished output time");
        }
        let directory = DirectoryName { number: 42, suffix: PARTIAL_SUFFIX };
        assert_eq!(directory.to_string(), "000042.ndf.partial");
    }

    // Goal: an output's name is a lowercase letter, then lowercase letters, digits and `_`, and
    // nothing else.
    #[test]
    fn an_output_name_is_a_letter_then_letters_digits_and_underscores() {
        for name in ["a", "restart", "b2", "a_b", "z_9_"] {
            assert!(output_name_holds(name), "{name:?} is an output's name");
        }
        for name in ["", "2b", "_a", "aB", "Ab", "a-b", "a.b", "a b", "a\0", "é", "aé"] {
            assert!(!output_name_holds(name), "{name:?} is no output's name");
        }
    }
}
