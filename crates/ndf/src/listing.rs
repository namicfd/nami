//! The finished outputs of a run: each output's `<run>/<name>/NNNNNN.ndf/` directories in number
//! order, and the `scalars` files `<run>/<name>.jsonl` (ADR-20261217-0001, points 2 and 7).
//!
//! It lists only names that end in `.ndf`, so never a `.partial` or `.old` directory that a
//! writer has not finished or is replacing. An output is a directory whose name the
//! configuration's rule allows and that holds at least one finished output time; a `scalars`
//! output is a file `<name>.jsonl` whose name the rule allows. Anything else in the run's
//! directory is left out. The listing allocates: only readers outside the time loop use it.

use std::fs::{self, DirEntry};
use std::io;
use std::path::{Path, PathBuf};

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
/// [`Reason::System`] when a directory cannot be read, and
/// [`Reason::Damaged`] when one holds more than
/// [`ENTRIES_MAX`] entries.
pub fn list(run: &Path) -> Result<Listing, Error> {
    listing_of(entries(run)?)
}

/// The finished outputs among `held`, the names and paths of the entries of a run's directory,
/// which come in any order.
fn listing_of(held: Vec<(String, PathBuf)>) -> Result<Listing, Error> {
    let mut outputs: Vec<Listed> = Vec::new();
    let mut scalars: Vec<Scalars> = Vec::new();
    for (name, path) in held {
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
    // #[gamma::skip(relational.lt_to_le, reason = "dedup_by has left each number once")]
    let distinct = times.is_sorted_by(|before, after| before.number < after.number);
    assert!(distinct, "the output times are in number order, each once");
    times
}

/// The names that are UTF-8, and the paths, of the entries of `directory`, at most
/// [`ENTRIES_MAX`].
fn entries(directory: &Path) -> Result<Vec<(String, PathBuf)>, Error> {
    let reader =
        fs::read_dir(directory).map_err(|refusal| Error::system(directory, &refusal, FIX_READ))?;
    entries_read::<ENTRIES_MAX, _>(directory, reader)
}

/// The names that are UTF-8, and the paths, of the entries of `directory` that `reader` reads,
/// at most `LIMIT`.
fn entries_read<const LIMIT: u32, Reader>(
    directory: &Path,
    reader: Reader,
) -> Result<Vec<(String, PathBuf)>, Error>
where
    Reader: Iterator<Item = io::Result<DirEntry>>,
{
    let refused = |refusal: io::Error| Error::system(directory, &refusal, FIX_READ);
    let limit = usize::try_from(LIMIT).expect("a u32 fits in usize");
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    // #[gamma::skip(literal.int_increment, reason = "the loop returns at limit + 1")]
    let last = limit + 1;
    // #[gamma::skip(expr.increment, reason = "the loop returns at limit + 1")]
    let counts = 1..=last;
    for (count, listed) in counts.zip(reader) {
        if count > limit {
            let text = format!("the directory holds more than {LIMIT} entries");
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
    use core::iter;
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt as _;
    use std::{env, process, thread};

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

    /// A run's directory for one test, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        /// Creates a directory named after the test and the process.
        fn new(test: &str) -> Self {
            assert!(!test.is_empty(), "a scratch directory is named after its test");
            let path = env::temp_dir().join(format!("nami-ndf-listing-{}-{test}", process::id()));
            if path.exists() {
                fs::remove_dir_all(&path).expect("an old scratch directory can be removed");
            }
            fs::create_dir(&path).expect("the temporary directory is writable");
            Self(path)
        }

        /// Makes the directory of the output time 0 of `output`, and returns the entry of the
        /// output in the run's directory.
        fn output(&self, output: &str) -> (String, PathBuf) {
            let path = self.0.join(output);
            fs::create_dir_all(path.join("000000.ndf")).expect("the output can be made");
            (output.to_owned(), path)
        }

        /// Makes the empty file `name`, and returns its entry in the run's directory.
        fn file(&self, name: &str) -> (String, PathBuf) {
            let path = self.0.join(name);
            fs::write(&path, "").expect("the file can be made");
            (name.to_owned(), path)
        }
    }

    impl Drop for Scratch {
        /// Removes the directory. A removal that fails fails the test, unless the test is already
        /// panicking: a second panic would abort the process.
        fn drop(&mut self) {
            let removed = fs::remove_dir_all(&self.0);
            if !thread::panicking() {
                removed.expect("the scratch directory can be removed");
            }
        }
    }

    /// Checks that `error` is the system's refusal to read `path`, and names the fix.
    fn system_refused(error: &Error, path: &Path) {
        assert_eq!(error.reason, Reason::System, "{error}");
        assert!(error.message.starts_with(&format!("{}: ", path.display())), "{error}");
        assert!(error.message.ends_with(FIX_READ), "{error}");
    }

    // Goal: the outputs and the `scalars` outputs are listed in the order of their names,
    // whatever the order in which the system returns them.
    #[test]
    fn outputs_and_scalars_are_listed_in_name_order() {
        let scratch = Scratch::new("order");
        let mut held: Vec<_> = ["b", "c", "a"].map(|name| scratch.output(name)).into();
        held.extend(["e.jsonl", "f.jsonl", "d.jsonl"].map(|name| scratch.file(name)));
        let listed = listing_of(held).expect("the run can be listed");
        let outputs: Vec<&str> = listed.outputs.iter().map(|output| &*output.name).collect();
        assert_eq!(outputs, ["a", "b", "c"]);
        let scalars: Vec<&str> = listed.scalars.iter().map(|scalars| &*scalars.name).collect();
        assert_eq!(scalars, ["d", "e", "f"]);
    }

    // Goal: an output that comes twice is a bug, which an assertion stops instead of listing it
    // twice.
    #[test]
    #[should_panic(expected = "the outputs are in name order, each once")]
    fn an_output_that_comes_twice_is_refused() {
        let scratch = Scratch::new("twice");
        let held = vec![scratch.output("restart"), scratch.output("restart")];
        drop(listing_of(held));
    }

    // Goal: a file with an output's name and a directory whose name the rule refuses are no
    // outputs, even when that directory holds an output time.
    #[test]
    fn an_output_is_a_directory_with_an_allowed_name() {
        let scratch = Scratch::new("no-output");
        drop(scratch.file("restart"));
        // Not `Restart`: a disk that ignores case, as macOS's does, holds one entry for both.
        drop(scratch.output("Cast"));
        let listed = list(&scratch.0).expect("the run can be listed");
        assert_eq!(listed, Listing { outputs: Box::new([]), scalars: Box::new([]) });
    }

    // Goal: a run that has written nothing yet lists as empty.
    #[test]
    fn an_empty_run_has_an_empty_listing() {
        let scratch = Scratch::new("empty");
        let listed = list(&scratch.0).expect("the run can be listed");
        assert_eq!(listed, Listing { outputs: Box::new([]), scalars: Box::new([]) });
    }

    // Goal: a run's directory that does not exist is an error that names it, not a panic.
    #[test]
    fn a_missing_run_is_refused() {
        let scratch = Scratch::new("missing");
        let run = scratch.0.join("run");
        system_refused(&list(&run).expect_err("no run is there"), &run);
    }

    // Goal: an output's directory that may not be read is an error that names it, not a panic
    // or an output left out.
    #[test]
    fn an_unreadable_output_is_refused() {
        let scratch = Scratch::new("unreadable");
        let (_, output) = scratch.output("restart");
        fs::set_permissions(&output, Permissions::from_mode(0o000)).expect("it is ours");
        let listed = list(&scratch.0);
        fs::set_permissions(&output, Permissions::from_mode(0o755)).expect("it is ours");
        system_refused(&listed.expect_err("the output cannot be read"), &output);
    }

    // Goal: a directory may hold as many entries as the bound, and one more is refused, with
    // the bound and the fix.
    #[test]
    fn a_directory_past_the_bound_is_refused() {
        let scratch = Scratch::new("bound");
        let mut made = ["a", "b", "c"].map(|name| scratch.file(name));
        let run = &*scratch.0;
        let reader = || fs::read_dir(run).expect("the directory can be read");
        let mut held = entries_read::<3, _>(run, reader()).expect("three entries are allowed");
        held.sort_unstable();
        made.sort_unstable();
        assert_eq!(held, made);
        let error = entries_read::<2, _>(run, reader()).expect_err("a third entry is refused");
        assert_eq!(error.reason, Reason::Damaged, "{error}");
        let expected = format!(
            "{}: the directory holds more than 2 entries: move what is not the run's out of the \
             directory",
            run.display()
        );
        assert_eq!(&*error.message, expected);
    }

    // Goal: an entry that the system fails to read is an error that names the directory, not a
    // panic or an entry left out.
    #[test]
    fn an_entry_that_cannot_be_read_is_refused() {
        let run = Path::new("run");
        let failing = iter::once(Err(io::Error::from(io::ErrorKind::PermissionDenied)));
        let error = entries_read::<3, _>(run, failing).expect_err("the entry cannot be read");
        system_refused(&error, run);
    }
}
