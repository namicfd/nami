//! The finished outputs of a run: each output's `<run>/<name>/NNNNNN.ndf/` directories in number
//! order, and the `scalars` files `<run>/<name>.jsonl` (ADR-20261217-0001, points 2 and 7).
//!
//! It lists only names that end in `.ndf`, so never a `.partial` or `.old` directory that a
//! writer has not finished or is replacing. An output is a directory whose name the
//! configuration's rule allows and that holds at least one finished output time; a `scalars`
//! output is a file `<name>.jsonl` whose name the rule allows. Anything else in the run's
//! directory is left out. The listing allocates: only readers outside the time loop use it.

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::error::{Error, FIX_READ, Place, Reason};
use crate::names::{SCALARS_EXTENSION, finished_number, output_name_holds};

/// The most entries a directory of a run may hold for the listing: a bound on its loops, above
/// the million output times of one output and their partial and old directories.
pub const ENTRIES_MAX: u32 = 1 << 22;

/// A run's finished outputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// Each output that holds a finished output time, in the order of their names.
    pub outputs: Box<[Listed]>,
    /// Each `scalars` output, in the order of their names.
    pub scalars: Box<[Scalars]>,
}

/// One output of a run and its finished output times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The output's name, `[output.<name>]`.
    pub name: Box<str>,
    /// Its finished output times, in number order.
    pub times: Box<[OutputTime]>,
}

/// One finished output time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputTime {
    /// Its number.
    pub number: u32,
    /// Its directory, `<run>/<name>/NNNNNN.ndf`.
    pub path: PathBuf,
}

/// One `scalars` output of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scalars {
    /// The output's name.
    pub name: Box<str>,
    /// Its file, `<run>/<name>.jsonl`.
    pub path: PathBuf,
}

/// The finished outputs of the run whose directory is `run`.
///
/// # Errors
///
/// [`Reason::System`](crate::error::Reason::System) when a directory cannot be read, and
/// [`Reason::Damaged`](crate::error::Reason::Damaged) when one holds more than
/// [`ENTRIES_MAX`] entries.
pub fn list(run: &Path) -> Result<Listing, Error> {
    let mut outputs: Vec<Listed> = Vec::new();
    let mut scalars: Vec<Scalars> = Vec::new();
    for (name, path) in entries(run)? {
        if path.is_dir() && output_name_holds(&name) {
            let times = times_list(&path)?;
            if !times.is_empty() {
                outputs.push(Listed { name: name.into(), times });
            }
        } else if let Some(stem) = name.strip_suffix(SCALARS_EXTENSION)
            && output_name_holds(stem)
            && path.is_file()
        {
            scalars.push(Scalars { name: stem.into(), path });
        } else {
            // Anything else in the run's directory is no output.
        }
    }
    outputs.sort_by(|left, right| left.name.cmp(&right.name));
    scalars.sort_by(|left, right| left.name.cmp(&right.name));
    assert!(outputs.iter().all(|output| !output.times.is_empty()), "each output holds a time");
    let sorted = outputs.is_sorted_by(|before, after| before.name < after.name);
    assert!(sorted, "the outputs are in name order, each once");
    Ok(Listing { outputs: outputs.into_boxed_slice(), scalars: scalars.into_boxed_slice() })
}

/// The finished output times in the output directory `directory`, in number order.
fn times_list(directory: &Path) -> Result<Box<[OutputTime]>, Error> {
    let read: Vec<OutputTime> = entries(directory)?
        .into_iter()
        .filter_map(|(name, path)| {
            let number = finished_number(&name)?;
            path.is_dir().then_some(OutputTime { number, path })
        })
        .collect();
    let times = each_once(read);
    let inside = times.iter().all(|time| time.path.starts_with(directory));
    assert!(inside, "the output times are in the output's directory");
    Ok(times.into_boxed_slice())
}

/// The output times `times` of one directory in number order, each once.
///
/// One read of a directory may return a name twice: POSIX leaves open whether it returns an
/// entry that a writer renames into place during the read. Both entries hold the same path.
fn each_once(mut times: Vec<OutputTime>) -> Vec<OutputTime> {
    times.sort_by_key(|time| time.number);
    times.dedup_by(|after, before| {
        let same = after.number == before.number;
        if same {
            assert_eq!(after.path, before.path, "a number names one directory");
        }
        same
    });
    let distinct = times.is_sorted_by(|before, after| before.number < after.number);
    assert!(distinct, "the output times are in number order, each once");
    times
}

/// The names that are UTF-8, and the paths, of the entries of `directory`, at most
/// [`ENTRIES_MAX`].
fn entries(directory: &Path) -> Result<Vec<(String, PathBuf)>, Error> {
    let refused = |refusal: io::Error| Error::system(directory, &refusal, FIX_READ);
    let reader = fs::read_dir(directory).map_err(refused)?;
    let limit = usize::try_from(ENTRIES_MAX).expect("a u32 fits in usize");
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for (count, listed) in (1..=limit + 1).zip(reader) {
        if count > limit {
            let text = format!("the directory holds more than {ENTRIES_MAX} entries");
            let place = Place { path: directory, line: None };
            let fix = "move what is not the run's out of the directory";
            return Err(Error::new(Reason::Damaged, place, &text, fix));
        }
        let entry = listed.map_err(refused)?;
        if let Ok(name) = entry.file_name().into_string() {
            found.push((name, entry.path()));
        }
    }
    assert!(found.len() <= limit, "the listing stays under its bound");
    let named = found.iter().all(|(name, path)| path.ends_with(name));
    assert!(named, "each path ends in its entry's name");
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry of the output time `number` in the output directory `run/<output>`.
    fn entry(output: &str, number: u32) -> OutputTime {
        let path = Path::new("run").join(output).join(format!("{number:06}.ndf"));
        OutputTime { number, path }
    }

    // Goal: a name that one directory read returns twice, as it may while a writer replaces the
    // output time, is listed once, and no other output time is lost.
    #[test]
    fn a_name_read_twice_is_listed_once() {
        let read = [2, 1, 0, 1].map(|number| entry("restart", number));
        let listed = each_once(read.into());
        assert_eq!(listed, [0, 1, 2].map(|number| entry("restart", number)));
    }

    // Goal: two different directories with one number are a bug, which an assertion stops
    // instead of dropping one of them.
    #[test]
    #[should_panic(expected = "a number names one directory")]
    fn two_directories_with_one_number_are_refused() {
        drop(each_once(vec![entry("restart", 1), entry("cast", 1)]));
    }
}
