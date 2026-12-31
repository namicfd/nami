//! Runs and their outputs, read through `ndf`: the outputs of a run's directory, and only the
//! finished `.ndf` directories among them (ADR-20261217-0004, points 1 and 6).
//!
//! A [`Run`] is a directory. It lists its outputs through [`ndf::listing`], which leaves out the
//! `.partial` and `.old` directories of a writer at work, and reads each output time's moment
//! once. [`Run::poll`] lists the directory again, as a live view does once a second, and opens
//! only the output times that are new or were written again since.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ndf::error::{Error, FIX_READ};
use ndf::index::Moment;
use ndf::listing::{self, OutputTime, Scalars};
use ndf::names::DirectoryName;
use ndf::read::Output;

/// A run's directory and its finished outputs, as last listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The run's directory.
    directory: PathBuf,
    /// Each output that holds a finished output time, in the order of their names.
    outputs: Box<[RunOutput]>,
    /// Each `scalars` output, in the order of their names.
    scalars: Box<[Scalars]>,
}

/// One output of a run and its finished output times.
#[derive(Clone, Debug, PartialEq)]
pub struct RunOutput {
    /// The output's name, `[output.<name>]` in the run's configuration.
    pub name: Box<str>,
    /// Its finished output times, in number order.
    pub times: Box<[RunTime]>,
}

/// One finished output time.
#[derive(Clone, Debug, PartialEq)]
pub struct RunTime {
    /// Its number, which a request names it by.
    pub number: u32,
    /// The simulation's time and steps.
    pub moment: Moment,
    /// Which directory the moment was read from.
    stamp: Stamp,
}

/// What tells an output time's directory from another written later under the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    /// The directory's inode.
    inode: u64,
    /// When an entry of the directory was last created, renamed or removed.
    modified: SystemTime,
}

impl Run {
    /// Opens the run whose directory is `directory`. A run that has not finished an output yet
    /// has none.
    ///
    /// # Errors
    ///
    /// Those of [`Run::poll`].
    pub fn open(directory: &Path) -> Result<Self, Error> {
        let mut run = Self {
            directory: directory.to_path_buf(),
            outputs: Box::new([]),
            scalars: Box::new([]),
        };
        let changed = run.poll()?;
        let empty = run.outputs.is_empty() && run.scalars.is_empty();
        assert_eq!(changed, !empty, "the first listing changes a run that has outputs");
        Ok(run)
    }

    /// Lists the run's directory again, and says whether its outputs changed.
    ///
    /// # Errors
    ///
    /// `ndf`'s, when the directory or an output time in it cannot be read or is damaged. The run
    /// then stays as it was, so the next poll starts from it. An output time that a writer
    /// replaces during the poll may be such an error, or be missing until the next poll.
    pub fn poll(&mut self) -> Result<bool, Error> {
        let listed = listing::list(&self.directory)?;
        let mut outputs = Vec::with_capacity(listed.outputs.len());
        for output in &listed.outputs {
            let known = self.output(&output.name).map_or(&[][..], |before| &before.times);
            let ordered = known.is_sorted_by(|before, after| before.number < after.number);
            assert!(ordered, "the known times are in number order");
            let read = output.times.iter().map(|time| time_read(time, known));
            let times = read.collect::<Result<Box<[RunTime]>, Error>>()?;
            assert_eq!(times.len(), output.times.len(), "every listed output time is read");
            outputs.push(RunOutput { name: output.name.clone(), times });
        }
        let polled = Self {
            directory: self.directory.clone(),
            outputs: outputs.into_boxed_slice(),
            scalars: listed.scalars,
        };
        assert_eq!(polled.outputs.len(), listed.outputs.len(), "every listed output is kept");
        let changed = *self != polled;
        *self = polled;
        Ok(changed)
    }

    /// The run's directory.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The outputs, in the order of their names.
    #[must_use]
    pub fn outputs(&self) -> &[RunOutput] {
        &self.outputs
    }

    /// The `scalars` outputs, in the order of their names.
    #[must_use]
    pub fn scalars(&self) -> &[Scalars] {
        &self.scalars
    }

    /// The names of the variables of `output`, one of this run's, in the order of a block's record,
    /// as the index of its first time says.
    ///
    /// # Errors
    ///
    /// `ndf`'s, when that output time cannot be read or is damaged.
    pub fn variables(&self, output: &RunOutput) -> Result<Box<[Box<str>]>, Error> {
        let first = output.times.first().expect("a listed output holds a finished time");
        let name = DirectoryName { number: first.number, suffix: "" }.to_string();
        let index = Output::open(&self.directory.join(&*output.name).join(name))?.index;
        let names: Box<[Box<str>]> =
            index.description.variables.iter().map(|variable| variable.name.clone()).collect();
        assert!(!names.is_empty(), "an output holds a variable");
        Ok(names)
    }

    /// The output named `name`, if the run holds a finished time of it.
    #[must_use]
    pub fn output(&self, name: &str) -> Option<&RunOutput> {
        self.outputs.iter().find(|output| &*output.name == name)
    }
}

/// The output time `listed`: the one in `known` if its directory is still the same, or else as
/// its index says. `known` is in number order, which [`Run::poll`] asserts once per output.
fn time_read(listed: &OutputTime, known: &[RunTime]) -> Result<RunTime, Error> {
    let refused = |refusal| Error::system(&listed.path, &refusal, FIX_READ);
    let metadata = fs::metadata(&listed.path).map_err(refused)?;
    // #[gamma::skip(try.propagate_to_unwrap, reason = "Linux tells every modification time")]
    let modified = metadata.modified().map_err(refused)?;
    let stamp = Stamp { inode: metadata.ino(), modified };
    let place = known.binary_search_by_key(&listed.number, |time| time.number);
    let before = place.ok().and_then(|position| known.get(position));
    if let Some(same) = before.filter(|time| time.stamp == stamp) {
        assert_eq!(same.number, listed.number, "the known time is the listed one");
        return Ok(same.clone());
    }
    let moment = Output::open(&listed.path)?.index.moment;
    Ok(RunTime { number: listed.number, moment, stamp })
}

/// Outputs written with `ndf`'s writer, for this crate's tests.
#[cfg(test)]
pub(crate) mod support {
    use std::{env, io, process};

    use base::index::CellCount;
    use ndf::blocks::{BlockNumber, Key};
    use ndf::index::{
        BuildFields, Centring, Coordinates, Description, Mesh, OutputSection, ProblemSection,
        ValueType, Variable, VariableNumber,
    };
    use ndf::names::INDEX_FILE;
    use ndf::write::{Layout, Values, Writer};
    use reference::euler::exact::{Riemann, State, exact_cell_averages};

    use super::*;

    /// A directory that is removed when the test ends.
    pub(crate) struct Scratch(pub(crate) PathBuf);

    impl Drop for Scratch {
        /// Removes the directory. A removal that fails is reported on stderr, since a drop
        /// cannot fail the test.
        fn drop(&mut self) {
            assert!(self.0.starts_with(env::temp_dir()), "a scratch directory is temporary");
            if let Err(error) = fs::remove_dir_all(&self.0)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("cannot remove the scratch directory {}: {error}", self.0.display());
            }
        }
    }

    /// A fresh, empty scratch directory for the test `test`.
    pub(crate) fn scratch(test: &str) -> Scratch {
        assert!(!test.contains('/'), "a test's name is one path component: {test}");
        let directory = env::temp_dir().join(format!("nami-viewer-core-{}-{test}", process::id()));
        if directory.exists() {
            fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
        }
        fs::create_dir_all(&directory).expect("the scratch directory can be created");
        Scratch(directory)
    }

    /// One output time to write, of the one variable `density`, on the domain from 0 to 1 along
    /// each axis.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Written<'values> {
        /// The output's name.
        pub(crate) name: &'static str,
        /// The output time's number.
        pub(crate) number: u32,
        /// The simulation's time.
        pub(crate) time: f64,
        /// The mesh's cells along x, y and z.
        pub(crate) cells: [u32; 3],
        /// A block's cells along x, y and z. Several blocks lie along one axis only.
        pub(crate) block_cells: [u32; 3],
        /// Where the values lie.
        pub(crate) centring: Centring,
        /// The values of every block, block after block.
        pub(crate) values: Values<'values>,
    }

    impl<'values> Written<'values> {
        /// The first time of the output `field`, of `values` in one block along x.
        pub(crate) fn new(values: Values<'values>) -> Self {
            let length = match values {
                Values::F64(slice) => slice.len(),
                Values::F32(slice) => slice.len(),
            };
            let cells = [u32::try_from(length).expect("a test writes few values"), 1, 1];
            assert!(length > 0, "an output holds values");
            Self {
                name: "field",
                number: 0,
                time: 0.0,
                cells,
                block_cells: cells,
                centring: Centring::Centre,
                values,
            }
        }
    }

    /// What the index of `written` says.
    pub(crate) fn description(written: &Written<'_>) -> Description {
        let value_type = match written.values {
            Values::F64(_) => ValueType::F64,
            Values::F32(_) => ValueType::F32,
        };
        let centring = written.centring;
        let density = Variable { name: "density".into(), centring, value_type, component: None };
        assert!(written.cells.iter().all(|&cells| cells > 0), "a mesh has cells");
        Description {
            output: OutputSection {
                name: written.name.into(),
                kind: "checkpoint".into(),
                parameters: Box::new([]),
            },
            problem: ProblemSection {
                name: "advection".into(),
                system: "advection".into(),
                parameters: Box::new([]),
            },
            mesh: Mesh {
                coordinates: Coordinates::Cartesian,
                lower: [0.0; 3],
                upper: [1.0; 3],
                cells: written.cells,
                block_cells: written.block_cells,
                levels: 1,
            },
            variables: Box::new([density]),
            build: BuildFields {
                results_version: 1,
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                tree: "clean".into(),
                rustc: "rustc 1.94.0".into(),
                cargo_lock: "fnv1a64:0123456789abcdef".into(),
                target: "x86_64-unknown-linux-gnu".into(),
                cpu_flags: "+sse2".into(),
                combination: "Advection".into(),
                different_build: "".into(),
            },
        }
    }

    /// Writes `written` into the run's directory `run`.
    pub(crate) fn write(run: &Path, written: &Written<'_>) {
        let described = description(written);
        let mut blocks = written.cells;
        for (along, block_cells) in blocks.iter_mut().zip(written.block_cells) {
            assert!(along.is_multiple_of(block_cells), "whole blocks fill the mesh");
            *along = along.div_euclid(block_cells);
        }
        let count: u32 = blocks.iter().product();
        assert_eq!(blocks.iter().max(), Some(&count), "blocks lie along one axis only");
        let keys: Vec<Key> = (0..count)
            .map(|block| Key::new(0, blocks.map(|along| if along > 1 { block } else { 0 })))
            .collect();
        let layout = Layout { keys: &keys, file_count: 1 };
        let directory = run.join(written.name);
        let mut writer = Writer::new(&directory, &described, layout, "[advection]\n");
        let moment = Moment { time: written.time, steps: u64::from(written.number) * 10 };
        let output = writer.begin(written.number, moment).expect("the output can be begun");
        let held = usize::try_from(described.mesh.values(written.centring)).expect("few values");
        for (block, position) in (0..count).map(BlockNumber::new).zip(0..) {
            let range = position * held..(position + 1) * held;
            let values = match written.values {
                Values::F64(slice) => Values::F64(&slice[range]),
                Values::F32(slice) => Values::F32(&slice[range]),
            };
            output.write(block, VariableNumber::new(0), values).expect("a block can be written");
        }
        output.finish().expect("the output can be finished");
    }

    /// The parameters of Sod's shock tube, as the solver's Euler example records them.
    const SOD: &str = "\n[problem.parameters]\nmesh.boundary = \"outflow\"\neuler.gamma = 1.4e0\n\
                       euler.profile = \"shock tube\"\neuler.jump = 5e-1\n\
                       euler.left_density = 1e0\neuler.left_u = 0e0\neuler.left_v = 0e0\n\
                       euler.left_w = 0e0\neuler.left_pressure = 1e0\n\
                       euler.right_density = 1.25e-1\neuler.right_u = 0e0\n\
                       euler.right_v = 0e0\neuler.right_w = 0e0\n\
                       euler.right_pressure = 1e-1\neuler.wave_density = 5e-1\n\
                       euler.wave_v = 0e0\neuler.wave_w = 0e0\n\n[mesh]\n";

    /// A run of Sod's shock tube whose density is wrong in one cell.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct SodRun {
        /// The cells along x.
        pub(crate) cells: u32,
        /// The time.
        pub(crate) time: f64,
        /// How much too high the density of the first cell is.
        pub(crate) error: f64,
    }

    /// Writes the first time of the output `field` of the run `name` below `scratch`, whose
    /// directory it makes: the density of `sod`, `reference`'s averages but for the error.
    pub(crate) fn write_sod(scratch: &Scratch, name: &str, sod: SodRun) {
        let gas = |density, pressure| State { density, velocity: [0.0; 3], pressure };
        let riemann = Riemann { left: gas(1.0, 1.0), right: gas(0.125, 0.1), origin: 0.5 };
        let cells = CellCount::new(sod.cells);
        let [mut density, ..] = exact_cell_averages(riemann, cells, sod.time);
        density[0] += sod.error;
        let run = scratch.0.join(name);
        fs::create_dir_all(&run).expect("the run's directory can be created");
        write(&run, &Written { time: sod.time, ..Written::new(Values::F64(&density)) });
        let index = run.join("field").join("000000.ndf").join(INDEX_FILE);
        let mut text = fs::read_to_string(&index).expect("the index can be read");
        for (old, new) in [
            ("\nname = \"advection\"\n", "\nname = \"euler\"\n"),
            ("\nsystem = \"advection\"\n", "\nsystem = \"euler\"\n"),
            ("\n[mesh]\n", SOD),
        ] {
            assert_eq!(text.matches(old).count(), 1, "the index holds {old:?} once");
            text = text.replace(old, new);
        }
        fs::write(&index, text).expect("the index can be written");
    }
}

#[cfg(test)]
mod tests {
    use ndf::names::INDEX_FILE;
    use ndf::write::Values;

    use super::support::{Written, scratch, write};
    use super::*;

    /// The numbers and times of the output `name` of `run`.
    fn times(run: &Run, name: &str) -> Vec<(u32, f64)> {
        let output = run.output(name).expect("the run holds the output");
        assert!(!output.times.is_empty(), "a listed output holds a time");
        output.times.iter().map(|time| (time.number, time.moment.time)).collect()
    }

    // Goal: a run lists its outputs in name order, each with its output times in number order
    // and the times and steps their indices hold, and its `scalars` files; a run with no output
    // lists none.
    #[test]
    fn a_run_lists_its_outputs_and_their_times() {
        let directory = scratch("a_run_lists");
        let empty = Run::open(&directory.0).expect("an empty run can be opened");
        assert!(empty.outputs().is_empty(), "no output is finished yet");
        let field = Written::new(Values::F64(&[1.0, 2.0]));
        for (name, number, time) in [("fine", 1, 0.5), ("fine", 0, 0.25), ("cast", 3, 0.75)] {
            write(&directory.0, &Written { name, number, time, ..field });
        }
        fs::write(directory.0.join("totals.jsonl"), "").expect("a scalars file can be written");
        let run = Run::open(&directory.0).expect("the run can be opened");
        assert_eq!(run.directory(), directory.0);
        let names: Vec<&str> = run.outputs().iter().map(|output| &*output.name).collect();
        assert_eq!(names, ["cast", "fine"]);
        assert_eq!(times(&run, "fine"), [(0, 0.25), (1, 0.5)]);
        assert_eq!(times(&run, "cast"), [(3, 0.75)]);
        let cast = run.output("cast").expect("the output is listed");
        assert_eq!(cast.times[0].moment.steps, 30);
        assert_eq!(run.output("coarse"), None);
        let scalars: Vec<&str> = run.scalars().iter().map(|output| &*output.name).collect();
        assert_eq!(scalars, ["totals"]);
    }

    // Goal: a run names the variables of an output, from its first time, whatever its number.
    #[test]
    fn a_run_names_the_variables_of_an_output() {
        let directory = scratch("a_run_names");
        let field = Written::new(Values::F64(&[1.0, 2.0]));
        write(&directory.0, &Written { number: 3, ..field });
        let run = Run::open(&directory.0).expect("the run can be opened");
        let output = run.output("field").expect("the output is listed");
        let names = run.variables(output).expect("the index is read");
        assert_eq!(names.iter().map(|name| &**name).collect::<Vec<_>>(), ["density"]);
        fs::remove_dir_all(directory.0.join("field")).expect("the output can be removed");
        let error = run.variables(output).expect_err("the output is gone");
        assert!(error.message.contains("000003.ndf"), "the path is named: {error}");
    }

    // Goal: a poll sees an output time finished since the last one, and one written again under
    // its number, says whether anything changed, and never sees a `.partial` or `.old` directory.
    #[test]
    fn a_poll_sees_a_new_output_and_no_partial_or_old_one() {
        let directory = scratch("a_poll_sees");
        let field = Written::new(Values::F64(&[1.0, 2.0]));
        write(&directory.0, &field);
        let mut run = Run::open(&directory.0).expect("the run can be opened");
        assert!(!run.poll().expect("the run can be polled"), "nothing changed");
        for unfinished in ["000001.ndf.partial", "000000.ndf.old"] {
            fs::create_dir(directory.0.join("field").join(unfinished)).expect("a new directory");
        }
        assert!(!run.poll().expect("the run can be polled"), "nothing was finished");
        assert_eq!(times(&run, "field"), [(0, 0.0)]);
        write(&directory.0, &Written { number: 1, time: 0.5, ..field });
        assert!(run.poll().expect("the run can be polled"), "an output time was finished");
        assert_eq!(times(&run, "field"), [(0, 0.0), (1, 0.5)]);
        write(&directory.0, &Written { number: 1, time: 0.75, ..field });
        assert!(run.poll().expect("the run can be polled"), "an output time was written again");
        assert_eq!(times(&run, "field"), [(0, 0.0), (1, 0.75)]);
    }

    // Goal: a poll opens only the output times that are new or were written again. The index of
    // an output time is damaged in place, which leaves its directory's inode and modification
    // time alone: polls do not notice, also when they read a new output time, until a run opened
    // afresh reads it. Written again, it is read again.
    #[test]
    fn a_poll_opens_only_new_and_rewritten_output_times() {
        let directory = scratch("a_poll_opens_only");
        let field = Written::new(Values::F64(&[1.0, 2.0]));
        write(&directory.0, &field);
        let mut run = Run::open(&directory.0).expect("the run can be opened");
        let index = directory.0.join("field").join("000000.ndf").join(INDEX_FILE);
        fs::write(&index, "damaged").expect("the index can be written over");
        assert!(!run.poll().expect("the known time is not opened"), "nothing changed");
        write(&directory.0, &Written { number: 1, time: 0.5, ..field });
        assert!(run.poll().expect("only the new time is opened"), "an output time was finished");
        assert_eq!(times(&run, "field"), [(0, 0.0), (1, 0.5)]);
        let error = Run::open(&directory.0).expect_err("a run opened afresh reads every time");
        assert!(error.message.contains("000000.ndf"), "the damaged time is named: {error}");
        write(&directory.0, &Written { time: 0.25, ..field });
        assert!(run.poll().expect("the rewritten time is sound"), "it was written again");
        assert_eq!(times(&run, "field"), [(0, 0.25), (1, 0.5)]);
    }

    // Goal: a poll that meets a damaged output time fails with its path, and leaves the run as
    // it was.
    #[test]
    fn a_poll_that_fails_leaves_the_run_as_it_was() {
        let directory = scratch("a_poll_that_fails");
        write(&directory.0, &Written::new(Values::F64(&[1.0, 2.0])));
        let mut run = Run::open(&directory.0).expect("the run can be opened");
        let before = run.clone();
        let damaged = directory.0.join("field").join("000001.ndf");
        fs::create_dir(&damaged).expect("a new directory");
        let error = run.poll().expect_err("the output time holds no index");
        assert!(error.message.contains("000001.ndf"), "the path is named: {error}");
        assert_eq!(run, before);
    }

    // Goal: a run that holds only a `scalars` output is opened like any other.
    #[test]
    fn a_run_of_only_scalars_can_be_opened() {
        let directory = scratch("a_run_of_only_scalars");
        fs::write(directory.0.join("totals.jsonl"), "").expect("a scalars file can be written");
        let run = Run::open(&directory.0).expect("the run can be opened");
        assert!(run.outputs().is_empty(), "no output time is finished");
        assert_eq!(run.scalars().len(), 1, "the scalars are listed");
    }

    // Goal: an output time that a writer removes between the listing and its reading is an error
    // that names it, not a panic. Method: read a listed time whose directory is not there.
    #[test]
    fn an_output_time_that_is_gone_is_an_error() {
        let directory = scratch("an_output_time_that_is_gone");
        let path = directory.0.join("000003.ndf");
        let error = time_read(&OutputTime { number: 3, path }, &[]).expect_err("it is gone");
        assert!(error.message.contains("000003.ndf"), "the path is named: {error}");
    }

    // Goal: a run that knows an output time twice is a bug, which the next poll reports.
    #[test]
    #[should_panic(expected = "the known times are in number order")]
    fn a_time_known_twice_is_a_bug() {
        let directory = scratch("a_time_known_twice");
        write(&directory.0, &Written::new(Values::F64(&[1.0, 2.0])));
        let mut run = Run::open(&directory.0).expect("the run can be opened");
        let output = run.outputs.first_mut().expect("the output is listed");
        output.times = [&output.times[..], &output.times[..]].concat().into();
        let _changed = run.poll().expect("the run can be polled");
    }
}
