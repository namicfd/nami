//! The interface of the outputs extension point, [`FieldOutput`], and its first implementation,
//! [`Checkpoint`] (ADR-0037, point 2; ADR-20261222-2149).
//!
//! **The interface.** An output kind that writes fields of the state in the `.ndf` container
//! (ADR-20261217-0001; ADR-20261217-0003) implements [`FieldOutput`]. At init it is made from its
//! table of the configuration ([`Request`]) and says what it writes ([`Fields`]): each variable's
//! name, centring, component and type, and the kind's own keys of the index. The size of each
//! block's record follows from the variables and the mesh, since the container stores nothing
//! else in it (ADR-20261217-0003, point 4), so it is known at init too. At an output time it fills
//! the buffers that it is given ([`Slot`]) from the state, one variable of one block at a time.
//! `crate::cast` is the second implementation, and a problem adds its own with
//! `Problem::own_outputs` (`crate::problem`) and a [`crate::config::Declaration`] in its schema.
//!
//! **What every output of fields writes.** One directory per output time,
//! `<run>/<name>/NNNNNN.ndf/`, with the container's writer (`ndf::write`). Its index holds what a
//! reader needs to use the data without this code: the output's name, kind and parameters, the time
//! and the steps, the problem's name, equation system and parameters, the mesh, the variables, and
//! the build. Its `configuration.toml` is the resolved configuration, as `Config::to_toml` writes
//! it.
//!
//! **A checkpoint** holds the full state, from which a restart runs (`crate::restart`). A block's
//! record holds its **interior cells** alone, one variable after the other, in the order
//! `[k][j][i]` with `i` fastest, as raw little-endian `f64`. No ghost cell is stored: each stage
//! of a step fills them before it reads them (`crate::time_loop`), so a restart needs none.
//!
//! An index's `different_build` names, separated by commas, the fields that differed between a
//! checkpoint and the build that restarted from it under `--allow-different-build`, in the run
//! that wrote the output or in any run it was restarted from (`crate::restart`). It is empty for
//! a run whose every restart was by the same build.
//!
//! A run makes one [`FieldWriter`] per output of fields. All the allocation is at init: the kind
//! allocates its own state in [`FieldOutput::init`], and the writer the buffers that a variable of
//! a block is filled in. [`FieldWriter::write`] then allocates nothing
//! unless it fails (ADR-0003). [`read`] reads a checkpoint back, and allocates: only a restart uses
//! it, at init.

use core::error::Error as StdError;
use core::fmt;
use std::path::Path;

use base::index::CellCount;
use ndf::blocks::{BlockNumber, Key};
use ndf::error::{Error, Place, Reason};
use ndf::index::{
    self, Centring, Coordinates, Description, Index, Mesh, Moment, OutputSection, Parameter,
    ProblemSection, ValueType, Variable, VariableNumber,
};
use ndf::read::{Output as Opened, Stored};
use ndf::write::{Layout, OutputWrite, Values, Writer};

use crate::build_fields::BuildFields;
use crate::config::{Config, KIND_CHECKPOINT, OutputKind, Reduction, echo};

/// The version of the results (ADR-0041, point 6).
///
/// A pull request that changes an existing hash line in `crates/solver/determinism.txt`
/// increments it; one that only adds a problem's line does not (ADR-20261217-0324). With the
/// same source, `Cargo.lock`, toolchain and configuration, runs give bitwise equal data
/// (ADR-0041, point 8); across a change of this version, they need not.
pub const RESULTS_VERSION: u32 = 1;

/// The fix for an output that is not a checkpoint.
const FIX_KIND: &str = "restart from an output of kind `checkpoint`";

/// A kind of output that writes fields of the state in the `.ndf` container: the interface of the
/// outputs extension point (ADR-0037, point 2; ADR-20261222-2149).
///
/// The type holds what one output of the kind needs, all of it allocated in
/// [`FieldOutput::init`]. A problem with several kinds of its own makes the type an `enum` with a
/// variant for each. A kind's name, its keys and their types are its
/// [`crate::config::Declaration`], which the problem's schema lists.
pub trait FieldOutput: Sized {
    /// Makes the output that `request` describes, and says what it writes. This is the one place
    /// where a kind may allocate.
    ///
    /// # Errors
    ///
    /// One line that names the key, `output.<name>.<key>`, what is wrong with its value and the
    /// fix, for a value that the kind cannot use.
    fn init(request: Request<'_>) -> Result<(Self, Fields), String>;

    /// Fills every value of `slot`, one variable of one block, from the state, and allocates
    /// nothing unless it fails. `gather` puts the interior cells of a variable of a block of the
    /// state in the slice it is given, `i` fastest. A value left as it was, or one that is not
    /// finite, is a programmer error that [`FieldWriter::write`] stops at.
    ///
    /// # Errors
    ///
    /// One line that says which value the output cannot hold, and the fix. The run then ends with
    /// it, and the output time is not written.
    fn fill<Gather>(&mut self, slot: Slot<'_>, gather: &Gather) -> Result<(), String>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]);
}

/// What an output is made from, at init.
#[derive(Clone, Copy, Debug)]
pub struct Request<'run> {
    /// The output's name in the configuration, `[output.<name>]`.
    pub output: &'run str,
    /// Its kind, with the values of the keys that the kind declares.
    pub kind: &'run OutputKind,
    /// The run's configuration, for a kind that needs the problem's parameters, such as one that
    /// derives a field from the state.
    pub config: &'run Config,
    /// The state that the output is filled from.
    pub state: &'run StateLayout,
}

/// The state of a run as the outputs see it.
#[derive(Clone, Debug, PartialEq)]
pub struct StateLayout {
    /// The mesh, as [`unit_mesh`] gives it.
    pub mesh: Mesh,
    /// The variables, as [`variables`] gives them: `f64`, in the order that `gather` numbers them.
    pub variables: Box<[Variable]>,
}

/// What an output writes at each of its output times, said at init.
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    /// The kind's own keys of the index's `[output]`, with their values, such as a cast's
    /// `precision`. Say in the kind's documentation where each is read (ADR-20261217-0001).
    pub parameters: Box<[Parameter]>,
    /// The variables, in the order of a block's record.
    pub variables: Box<[Variable]>,
}

/// One variable of one block, for a kind to fill: the caller's buffer.
#[derive(Debug)]
pub struct Slot<'values> {
    /// The block.
    pub block: BlockNumber,
    /// The variable: its place in [`Fields::variables`].
    pub variable: VariableNumber,
    /// The values to fill.
    pub values: ValuesMut<'values>,
}

/// The values to fill, in the type that the variable declares, `i` fastest, then `j`, then `k`.
#[derive(Debug)]
pub enum ValuesMut<'values> {
    /// Values of a variable of type `f64`.
    F64(&'values mut [f64]),
    /// Values of a variable of type `f32`.
    F32(&'values mut [f32]),
}

/// An output that its kind has initialised: what the kind keeps, and what it writes.
#[derive(Clone, Debug)]
pub struct Initialised<Field> {
    /// The kind's name.
    pub kind: &'static str,
    /// The kind's own state.
    pub field: Field,
    /// What it writes.
    pub fields: Fields,
}

/// The kind `checkpoint`: every variable of the state as it is, in `f64`, from which a run
/// restarts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checkpoint;

/// An output time that was not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// The container's error, which names the path.
    Container(Error),
    /// The kind's refusal of a value, in one line that names the fix.
    Refused(Box<str>),
}

/// What every output of fields records about how the run was made (ADR-0041, point 6), besides
/// the results version and the configuration.
#[derive(Clone, Copy, Debug)]
pub struct Provenance<'text> {
    /// The build that runs.
    pub build: &'text BuildFields,
    /// The type names of the compiled combination (ADR-0037), on one line.
    pub combination: &'text str,
    /// The fields that a restart let differ, separated by commas: empty if none
    /// (`crate::restart`).
    pub different_build: &'text str,
}

/// What an output of a run holds, for its writer.
#[derive(Clone, Debug)]
pub struct Contents<'text, Field> {
    /// The output's name in the configuration, `[output.<name>]`.
    pub output: &'text str,
    /// The output, initialised by its kind.
    pub initialised: Initialised<Field>,
    /// The problem's name, equation system and parameters.
    pub problem: ProblemSection,
    /// The mesh, as [`unit_mesh`] gives it.
    pub mesh: Mesh,
    /// How the run was made.
    pub provenance: Provenance<'text>,
}

/// Writes the output times of one output, from what it allocated at init.
#[derive(Debug)]
pub struct FieldWriter<Field> {
    /// The kind's own state, which fills the buffers.
    field: Field,
    /// The container's writer.
    writer: Writer,
    /// The blocks of an output time.
    blocks: u32,
    /// The variables of a block, in the order of its record.
    extents: Box<[Extent]>,
    /// Where the kind puts a variable's values.
    buffers: Buffers,
}

/// Which output time is written.
#[derive(Clone, Copy, Debug)]
struct OutputTime {
    /// Its number.
    number: u32,
    /// The time and the steps that its index records.
    moment: Moment,
}

/// The values of a variable of a block's record.
#[derive(Clone, Copy, Debug)]
struct Extent {
    /// Their type.
    value_type: ValueType,
    /// Their count.
    values: CellCount,
}

/// The buffers that a kind fills, one for each type, which every variable of the type shares.
#[derive(Debug)]
struct Buffers {
    /// The buffer of the variables of type `f64`: as many values as the largest of them has.
    doubles: Box<[f64]>,
    /// The buffer of the variables of type `f32`: as many values as the largest of them has.
    singles: Box<[f32]>,
}

/// A checkpoint as read back.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// What its index says.
    pub index: Index,
    /// The resolved configuration, as `Config::to_toml` wrote it.
    pub configuration: Box<str>,
    /// Each block's values, in the tree's order: the interior cells of each variable in turn,
    /// `i` fastest.
    pub blocks: Box<[Box<[f64]>]>,
}

/// The mesh of a run whose one block of `cells` interior cells along x, y and z covers the unit
/// cube.
#[must_use]
pub fn unit_mesh(cells: [u32; 3]) -> Mesh {
    assert!(cells.iter().all(|&count| count > 0), "a mesh has cells along each axis: {cells:?}");
    let mesh = Mesh {
        coordinates: Coordinates::Cartesian,
        lower: [0.0; 3],
        upper: [1.0; 3],
        cells,
        block_cells: cells,
        levels: 1,
    };
    assert_eq!(mesh.cells, mesh.block_cells, "one block covers the domain");
    mesh
}

/// The cell-centred `f64` variables named `names`, in the order of a block's record.
#[must_use]
pub fn variables(names: &[&str]) -> Box<[Variable]> {
    assert!(!names.is_empty(), "an equation system has a variable");
    let listed: Box<[Variable]> = names
        .iter()
        .map(|&name| Variable {
            name: name.into(),
            centring: Centring::Centre,
            value_type: ValueType::F64,
            component: None,
        })
        .collect();
    assert_eq!(listed.len(), names.len(), "one variable per name");
    listed
}

/// Makes the output of `request` with its kind, `Field`.
///
/// # Errors
///
/// The kind's, as [`FieldOutput::init`] says.
pub fn initialise<Field: FieldOutput>(request: Request<'_>) -> Result<Initialised<Field>, String> {
    assert!(!request.output.is_empty(), "an output has a name");
    let (field, fields) = Field::init(request).inspect_err(|refusal| {
        assert!(!refusal.is_empty(), "a refusal says what is wrong");
        assert!(!refusal.contains('\n'), "a refusal is one line: {refusal}");
    })?;
    assert!(!fields.variables.is_empty(), "an output writes a variable");
    Ok(Initialised { kind: request.kind.name(), field, fields })
}

/// What the index of every output time of an output says but the time and the steps, and the
/// output's kind, which fills it.
fn description<Field>(contents: Contents<'_, Field>) -> (Description, Field) {
    let Contents { output, initialised, problem, mesh, provenance } = contents;
    let Initialised { kind, field, fields } = initialised;
    let Fields { parameters, variables } = fields;
    let Provenance { build, combination, different_build } = provenance;
    assert!(!problem.name.is_empty(), "every output records its problem");
    assert!(!combination.is_empty(), "every output records its combination (ADR-0041)");
    let BuildFields { commit, tree, rustc, cargo_lock, target, cpu_flags } = build.clone();
    let described = Description {
        output: OutputSection { name: output.into(), kind: kind.into(), parameters },
        problem,
        mesh,
        variables,
        build: index::BuildFields {
            results_version: RESULTS_VERSION,
            commit,
            tree: tree.text().into(),
            rustc,
            cargo_lock,
            target,
            cpu_flags,
            combination: combination.into(),
            different_build: different_build.into(),
        },
    };
    (described, field)
}

impl Request<'_> {
    /// The output's table, of a kind that a [`crate::config::Declaration`] declares.
    #[must_use]
    pub fn reduction(&self) -> &Reduction {
        let OutputKind::Reduction(reduction) = self.kind else {
            panic!("the kind `{}` declares no keys: a programmer error", self.kind.name());
        };
        assert!(!self.output.is_empty(), "an output has a name");
        assert!(reduction.time_interval.is_finite(), "a float of the configuration is finite");
        reduction
    }
}

impl ValuesMut<'_> {
    /// How many values there are to fill.
    #[must_use]
    pub fn count(&self) -> CellCount {
        CellCount::from_usize(match self {
            Self::F64(values) => values.len(),
            Self::F32(values) => values.len(),
        })
    }
}

impl StateLayout {
    /// The most values that a variable of a block of the state has.
    #[must_use]
    pub fn values_largest(&self) -> CellCount {
        assert!(!self.variables.is_empty(), "an equation system has a variable");
        let counts = self.variables.iter().map(|variable| values_of(&self.mesh, variable));
        let largest = counts.max_by_key(|count| count.value()).expect("there is a variable");
        assert!(largest.value() > 0, "a variable has values");
        largest
    }
}

/// The values of `variable` of one block of `mesh`.
fn values_of(mesh: &Mesh, variable: &Variable) -> CellCount {
    assert!(!variable.name.is_empty(), "a variable has a name");
    let count = u32::try_from(mesh.values(variable.centring));
    let values = CellCount::new(count.expect("a block's values are counted in u32 (ADR-0002)"));
    assert!(values.value() > 0, "a variable has values");
    values
}

impl FieldOutput for Checkpoint {
    /// The state's variables, as they are.
    fn init(request: Request<'_>) -> Result<(Self, Fields), String> {
        let Request { output, kind, state, .. } = request;
        assert_eq!(kind.name(), KIND_CHECKPOINT, "`{output}` is a checkpoint output");
        Ok((Self, Self::fields(&state.variables)))
    }

    /// Gathers the variable's interior cells.
    fn fill<Gather>(&mut self, slot: Slot<'_>, gather: &Gather) -> Result<(), String>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
    {
        let Slot { block, variable, values } = slot;
        let ValuesMut::F64(cells) = values else {
            panic!("a checkpoint holds every variable in f64");
        };
        assert!(!cells.is_empty(), "a block has interior cells");
        gather(block, variable, cells);
        Ok(())
    }
}

impl Checkpoint {
    /// What a checkpoint of a state with `variables` writes.
    #[must_use]
    pub fn fields(variables: &[Variable]) -> Fields {
        let centred = variables.iter().all(is_centred_double);
        assert!(centred, "a checkpoint holds cell-centred variables in f64");
        assert!(!variables.is_empty(), "an equation system has a variable");
        Fields { parameters: Box::default(), variables: variables.into() }
    }
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::Container(error) => &error.message,
            Self::Refused(refusal) => refusal,
        };
        assert!(!message.is_empty(), "an error says what is wrong");
        assert!(!message.contains('\n'), "an error is one line: {message}");
        f.write_str(message)
    }
}

impl StdError for WriteError {}

impl From<Error> for WriteError {
    fn from(error: Error) -> Self {
        Self::Container(error)
    }
}

impl Buffers {
    /// The buffer for a variable of the extent `extent`, every value of it NaN.
    fn unset(&mut self, extent: Extent) -> ValuesMut<'_> {
        let values = 0..extent.values.to_usize();
        assert!(!values.is_empty(), "a variable has values");
        let unset = match extent.value_type {
            ValueType::F64 => {
                let cells = self.doubles.get_mut(values).expect("the buffer holds the largest");
                cells.fill(f64::NAN);
                ValuesMut::F64(cells)
            }
            ValueType::F32 => {
                let cells = self.singles.get_mut(values).expect("the buffer holds the largest");
                cells.fill(f32::NAN);
                ValuesMut::F32(cells)
            }
        };
        assert_eq!(unset.count(), extent.values, "a place for each value of the variable");
        unset
    }

    /// The values that a kind put in the buffer that [`Buffers::unset`] gave for `extent`.
    fn filled(&self, extent: Extent) -> Values<'_> {
        let values = 0..extent.values.to_usize();
        assert!(!values.is_empty(), "a variable has values");
        let held = match extent.value_type {
            ValueType::F64 => self.doubles.len(),
            ValueType::F32 => self.singles.len(),
        };
        assert!(values.end <= held, "the buffer holds the largest variable of its type");
        match extent.value_type {
            ValueType::F64 => {
                Values::F64(self.doubles.get(values).expect("the buffer holds the largest"))
            }
            ValueType::F32 => {
                Values::F32(self.singles.get(values).expect("the buffer holds the largest"))
            }
        }
    }
}

impl<Field: FieldOutput> FieldWriter<Field> {
    /// Makes the writer of the output whose directory is `directory`, `<run>/<name>`, for the
    /// blocks with the keys `keys`, in one record file. `configuration` is the run's resolved
    /// configuration.
    #[must_use]
    pub fn new(
        directory: &Path,
        contents: Contents<'_, Field>,
        keys: &[Key],
        configuration: &str,
    ) -> Self {
        let (described, field) = description(contents);
        let extents: Box<[Extent]> = described
            .variables
            .iter()
            .map(|variable| Extent {
                value_type: variable.value_type,
                values: values_of(&described.mesh, variable),
            })
            .collect();
        let largest = |value_type: ValueType| {
            let typed = extents.iter().filter(|extent| extent.value_type == value_type);
            let counts = typed.map(|extent| extent.values.value());
            CellCount::new(counts.max().unwrap_or(0)).to_usize()
        };
        let layout = Layout { keys, file_count: 1 };
        let (double_count, single_count) = (largest(ValueType::F64), largest(ValueType::F32));
        assert_eq!(extents.len(), described.variables.len(), "an extent per variable");
        assert!(double_count + single_count > 0, "a kind writes a value");
        Self {
            field,
            writer: Writer::new(directory, &described, layout, configuration),
            blocks: u32::try_from(keys.len()).expect("the writer checked the count of blocks"),
            buffers: Buffers {
                doubles: vec![f64::NAN; double_count].into_boxed_slice(),
                singles: vec![f32::NAN; single_count].into_boxed_slice(),
            },
            extents,
        }
    }

    /// Writes the output time `number` at `moment`, complete or not at all, over an earlier one
    /// of that number. `gather` puts the interior cells of a variable of a block of the state in
    /// the slice it is given, `i` fastest. It allocates nothing unless it fails.
    ///
    /// Each buffer is NaN before the kind fills it, so a value that a kind leaves unset stops the
    /// run at the container's assertion that every value is finite.
    ///
    /// # Errors
    ///
    /// [`WriteError::Container`], which names the path: when the operating system refuses to
    /// create, write, rename or remove a file or a directory, or when a directory to remove holds
    /// a file that the writer does not name. [`WriteError::Refused`] when the kind refuses a
    /// value: a `NNNNNN.ndf.partial` stays, which no reader lists and the next write of the
    /// number removes.
    pub fn write<Gather>(
        &mut self,
        number: u32,
        moment: Moment,
        gather: Gather,
    ) -> Result<(), WriteError>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
    {
        assert!(self.blocks > 0, "an output holds a block");
        let time = OutputTime { number, moment };
        self.write_through(time, gather, |output, (block, variable), values| {
            output.write(block, variable, values)
        })
    }

    /// [`FieldWriter::write`], with each variable of each block written through `put`:
    /// [`OutputWrite::write`], or in a test a stand-in that refuses a write.
    fn write_through<Gather, Put>(
        &mut self,
        time: OutputTime,
        gather: Gather,
        put: Put,
    ) -> Result<(), WriteError>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
        Put: Fn(&OutputWrite<'_>, (BlockNumber, VariableNumber), Values<'_>) -> Result<(), Error>,
    {
        let Self { field, writer, blocks, extents, buffers } = self;
        assert!(!extents.is_empty(), "an output holds a variable");
        let refused = |refusal: String| WriteError::Refused(refusal.into_boxed_str());
        let output = writer.begin(time.number, time.moment)?;
        for block in (0..*blocks).map(BlockNumber::new) {
            for (position, extent) in (0_u32..).zip(&*extents) {
                let variable = VariableNumber::new(position);
                let slot = Slot { block, variable, values: buffers.unset(*extent) };
                field.fill(slot, &gather).map_err(refused)?;
                put(&output, (block, variable), buffers.filled(*extent))?;
            }
        }
        Ok(output.finish()?)
    }
}

/// Whether `variable` is as a checkpoint holds it: cell-centred, in `f64`.
fn is_centred_double(variable: &Variable) -> bool {
    assert!(!variable.name.is_empty(), "a variable has a name");
    variable.centring == Centring::Centre && variable.value_type == ValueType::F64
}

/// Reads the checkpoint whose directory is `directory`, `NNNNNN.ndf`.
///
/// # Errors
///
/// The container's, which names the file: when it cannot be read, is of another major version or
/// is damaged. [`Reason::Damaged`] too for an output of another kind than `checkpoint`, or whose
/// variables are not cell-centred `f64`: a run cannot go on from it.
pub fn read(directory: &Path) -> Result<Output, Error> {
    assert!(!directory.as_os_str().is_empty(), "the caller names the checkpoint");
    let opened = Opened::open(directory)?;
    let held = &opened.index.description;
    let refused = |problem: &str| {
        Error::new(Reason::Damaged, Place { path: directory, line: None }, problem, FIX_KIND)
    };
    if &*held.output.kind != KIND_CHECKPOINT {
        return Err(refused(&format!("the output is of kind `{}`", echo(&held.output.kind))));
    }
    if let Some(other) = held.variables.iter().find(|variable| !is_centred_double(variable)) {
        let (name, centring) = (&other.name, other.centring.name());
        let stored = other.value_type.name();
        return Err(refused(&format!(
            "its variable `{name}` has centring `{centring}` and type `{stored}`, and a \
             checkpoint's are `cell` and `f64`"
        )));
    }
    let variable_count = u32::try_from(held.variables.len()).expect("at most 1024 variables");
    let mut blocks = Vec::with_capacity(opened.records.len());
    for block in (0..opened.index.table.count).map(BlockNumber::new) {
        let mut values = Vec::new();
        for variable in (0..variable_count).map(VariableNumber::new) {
            match opened.values(block, variable)? {
                Stored::F64(cells) => values.extend_from_slice(&cells),
                Stored::F32(_) => panic!("the type of each variable was checked above"),
            }
        }
        assert!(!values.is_empty(), "a block holds values");
        blocks.push(values.into_boxed_slice());
    }
    assert_eq!(blocks.len(), opened.records.len(), "one block of values per record");
    let Opened { index, configuration, .. } = opened;
    Ok(Output { index, configuration, blocks: blocks.into_boxed_slice() })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use ndf::blocks::{BlockNumber, Key};
    use ndf::index::{
        Axis, Centring, Coordinates, MAJOR, MINOR, Mesh, Moment, Parameter, ProblemSection,
        ValueType, Variable, VariableNumber,
    };
    use ndf::toml::Value;

    use super::{
        Checkpoint, Contents, Error, FieldOutput, FieldWriter, Fields, Initialised, Output,
        OutputTime, Place, Provenance, RESULTS_VERSION, Reason, Request, Slot, ValuesMut,
        WriteError, read, unit_mesh, variables,
    };
    use crate::build_fields::{BuildFields, TreeState};
    use crate::config::KIND_CHECKPOINT;

    // `assert_no_allocations` sees allocations through the counting allocator that the crate
    // root declares for the whole test binary.

    /// The cells of a block of the tests along x, y and z.
    const CELLS: [u32; 3] = [4, 3, 1];

    /// The values of one variable of a block of the tests.
    const VALUES: u32 = 12;
    const _: () = assert!(VALUES == CELLS[0] * CELLS[1] * CELLS[2], "one value per cell");

    /// The configuration that the tests' outputs record.
    const CONFIGURATION: &str = "[run]\ndirectory = \"out\"\n\n[time]\nend = 0.25\n";

    /// The time and steps of the tests' first output, an inexact time included.
    const MOMENT: Moment = Moment { time: 1.0 / 3.0, steps: 12_345 };

    /// A run's directory for one test, in the temporary directory, that no other test or
    /// process uses.
    struct Scratch(PathBuf);

    impl Scratch {
        /// Creates a directory named after the test and the process.
        fn new(test: &str) -> Self {
            assert!(!test.is_empty(), "a scratch directory is named after its test");
            let path = env::temp_dir().join(format!("nami-output-{test}-{}", process::id()));
            fs::create_dir_all(&path).expect("the temporary directory is writable");
            Self(path)
        }

        /// The directory of the output `restart`.
        fn output(&self) -> PathBuf {
            self.0.join("restart")
        }

        /// The directory of the output time `number` of the output `restart`.
        fn time(&self, number: u32) -> PathBuf {
            self.output().join(format!("{number:06}.ndf"))
        }
    }

    impl Drop for Scratch {
        /// Removes the directory with the outputs in it.
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    /// Build fields that differ from the running build's in every field, the tree state
    /// included, so that a reader that gave the running build's fields fails the tests.
    fn made_up_build() -> BuildFields {
        let current = BuildFields::current();
        let tree =
            if current.tree == TreeState::Dirty { TreeState::Clean } else { TreeState::Dirty };
        let build = BuildFields {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            tree,
            rustc: "rustc 1.0.0 (made up for a test)".into(),
            cargo_lock: "fnv1a64:0123456789abcdef".into(),
            target: "made-up-target".into(),
            cpu_flags: "sse2,made-up".into(),
        };
        let pairs = current.texts().into_iter().zip(build.texts());
        let differ = pairs.filter(|((_, running), (_, made_up))| running != made_up).count();
        assert_eq!(differ, 5, "every text field differs from the running build's: {current:?}");
        assert_ne!(build.tree, current.tree, "the tree state differs from the running build's");
        build
    }

    /// The problem that the tests' outputs record.
    fn problem() -> ProblemSection {
        let speed = Parameter { name: "advection.speed".into(), value: Value::Float(-0.1) };
        ProblemSection {
            name: "pulse".into(),
            system: "advection".into(),
            parameters: Box::new([speed]),
        }
    }

    /// The mesh that the tests' outputs record: two blocks beside each other along x.
    fn mesh() -> Mesh {
        let mesh = Mesh { cells: [2 * CELLS[0], CELLS[1], CELLS[2]], ..unit_mesh(CELLS) };
        assert_eq!(mesh.block_cells, CELLS, "a block's cells");
        mesh
    }

    /// The keys of two blocks beside each other along x.
    fn keys() -> [Key; 2] {
        let keys = [Key::new(0, [0, 0, 0]), Key::new(0, [1, 0, 0])];
        assert!(keys.is_sorted_by(|before, after| before < after), "in the tree's order");
        keys
    }

    /// The checkpoint output of a state with the variables `names`.
    fn checkpoint(names: &[&str]) -> Initialised<Checkpoint> {
        let fields = Checkpoint::fields(&variables(names));
        assert_eq!(fields.variables.len(), names.len(), "it writes every variable");
        assert!(fields.parameters.is_empty(), "it has no keys of its own");
        Initialised { kind: KIND_CHECKPOINT, field: Checkpoint, fields }
    }

    /// The writer of the output `restart` in the directory `output`, with two variables and two
    /// blocks, made by `build`.
    fn writer(output: &Path, build: &BuildFields) -> FieldWriter<Checkpoint> {
        let contents = Contents {
            output: "restart",
            initialised: checkpoint(&["density", "energy"]),
            problem: problem(),
            mesh: mesh(),
            provenance: Provenance {
                build,
                combination: "LinearAdvection, Llf, DonorCell, ForwardEuler, Cartesian",
                different_build: "rustc,cargo_lock",
            },
        };
        FieldWriter::new(output, contents, &keys(), CONFIGURATION)
    }

    /// The value of cell `cell` of `variable` of `block`, different for each, with signed zeros,
    /// the smallest and largest magnitudes and inexact fractions among them.
    fn value(block: BlockNumber, variable: VariableNumber, cell: u32) -> f64 {
        let special = [-0.0, f64::MIN_POSITIVE, 5.0e-324, f64::MAX, -f64::MAX, -1.0 / 3.0];
        let position = (block.value() * 2 + variable.value()) * VALUES + cell;
        assert!(cell < VALUES, "the cell is one of the block's");
        let pick = usize::try_from(position.rem_euclid(8)).expect("a small index");
        special.get(pick).copied().unwrap_or_else(|| (1.0 + f64::from(position)) / 7.0)
    }

    /// Puts the values of `variable` of `block` in `cells`.
    fn gather(block: BlockNumber, variable: VariableNumber, cells: &mut [f64]) {
        assert_eq!(u32::try_from(cells.len()), Ok(VALUES), "the buffer holds the block's cells");
        for (number, slot) in (0..VALUES).zip(cells) {
            *slot = value(block, variable, number);
        }
    }

    /// The bits of the values of both variables of `block`, one variable after the other.
    fn block_bits(block: u32) -> Vec<u64> {
        let variable_bits = |variable: u32| {
            (0..VALUES).map(move |cell| {
                value(BlockNumber::new(block), VariableNumber::new(variable), cell).to_bits()
            })
        };
        assert!(block < 2, "the tests' outputs hold two blocks");
        variable_bits(0).chain(variable_bits(1)).collect()
    }

    /// Writes the output time 7 with made-up build fields at [`MOMENT`], and reads it back.
    fn written(scratch: &Scratch) -> Output {
        let mut writer = writer(&scratch.output(), &made_up_build());
        writer.write(7, MOMENT, gather).expect("the scratch directory is writable");
        let output = read(&scratch.time(7)).expect("a checkpoint that was written can be read");
        assert_eq!(output.blocks.len(), 2, "both blocks are read");
        output
    }

    // Goal: what is written is read back bit for bit, in every variable of every block: signed
    // zeros, subnormals and the largest values included.
    #[test]
    fn write_then_read_round_trips_bits() {
        let scratch = Scratch::new("round-trip");
        let output = written(&scratch);
        for (number, block) in (0_u32..).zip(&output.blocks) {
            let bits: Vec<u64> = block.iter().map(|value| value.to_bits()).collect();
            assert_eq!(bits, block_bits(number), "block {number}");
        }
    }

    // Goal: a block's variable longer than the chunks of 4096 bytes that `ndf` writes, and not a
    // multiple of them, is written whole, each chunk at its place: a writer that wrote only the
    // first chunk, or wrote every chunk at the variable's start, fails this.
    #[test]
    fn a_block_longer_than_the_write_buffer_round_trips() {
        let scratch = Scratch::new("long-block");
        let build = made_up_build();
        let contents = Contents {
            output: "restart",
            initialised: checkpoint(&["density", "energy"]),
            problem: problem(),
            mesh: unit_mesh([40, 30, 1]),
            provenance: Provenance {
                build: &build,
                combination: "Combination",
                different_build: "",
            },
        };
        let key = [Key::new(0, [0, 0, 0])];
        let mut writer = FieldWriter::new(&scratch.output(), contents, &key, CONFIGURATION);
        let long = |_: BlockNumber, variable: VariableNumber, cells: &mut [f64]| {
            assert_eq!(cells.len(), 1200, "9600 bytes: two chunks and a part of one");
            for (number, slot) in (variable.value() * 1200..).zip(cells) {
                *slot = f64::from(number) / 7.0;
            }
        };
        writer.write(0, MOMENT, long).expect("the scratch directory is writable");
        let output = read(&scratch.time(0)).expect("a checkpoint that was written can be read");
        let bits: Vec<u64> = output.blocks.iter().flatten().map(|value| value.to_bits()).collect();
        let expected: Vec<u64> =
            (0..2400_u32).map(|number| (f64::from(number) / 7.0).to_bits()).collect();
        assert_eq!(bits, expected, "both variables, each value at its place");
    }

    // Goal: the index keeps every version field, every build field, the combination, the time and
    // step count, the output, the problem and the mesh, exactly as given, and the configuration
    // is kept beside it: build fields that differ from the running build's read back as written,
    // not as the running build's.
    #[test]
    fn header_records_every_version_field() {
        let scratch = Scratch::new("header");
        let output = written(&scratch);
        assert_eq!((MAJOR, output.index.minor), (1, MINOR), "the format's version");
        assert_eq!(output.index.moment.time.to_bits(), MOMENT.time.to_bits());
        assert_eq!(output.index.moment.steps, MOMENT.steps);
        let held = &output.index.description;
        assert_eq!(held.build.results_version, RESULTS_VERSION);
        let made_up = made_up_build();
        assert_eq!(&*held.build.tree, made_up.tree.text());
        for (name, text) in made_up.texts() {
            let recorded = match name {
                "commit" => &held.build.commit,
                "rustc" => &held.build.rustc,
                "cargo_lock" => &held.build.cargo_lock,
                "target" => &held.build.target,
                "cpu_flags" => &held.build.cpu_flags,
                other => panic!("the build has the field {other}, which this test does not read"),
            };
            assert_eq!(&**recorded, text, "{name}");
        }
        let combination = "LinearAdvection, Llf, DonorCell, ForwardEuler, Cartesian";
        assert_eq!(&*held.build.combination, combination);
        assert_eq!(&*held.build.different_build, "rustc,cargo_lock");
        assert_eq!((&*held.output.name, &*held.output.kind), ("restart", "checkpoint"));
        assert_eq!(held.problem, problem());
        assert_eq!(held.mesh, mesh());
        assert_eq!(held.variables, variables(&["density", "energy"]));
        assert_eq!(&*output.configuration, CONFIGURATION);
    }

    // Goal: each block's values lie in `data-000` at the offset that the block table gives, one
    // variable after the other, as raw little-endian f64, and nothing else is in the file: no
    // ghost cell and no header. Method: the table's records are read from its bytes, 32 each
    // after the 8 of its magic: key, file, offset and length.
    #[test]
    fn blocks_land_at_their_offsets() {
        let scratch = Scratch::new("offsets");
        let _: Output = written(&scratch);
        let table = fs::read(scratch.time(7).join("blocks")).expect("the table is readable");
        let records = table.get(8..).expect("records follow the magic");
        let (words, rest) = records.as_chunks::<8>();
        assert!(rest.is_empty(), "the table holds whole fields");
        let fields: Vec<u64> = words.iter().map(|word| u64::from_le_bytes(*word)).collect();
        let [first, second] = keys().map(Key::bits);
        // Each block holds 2 variables of 12 values of 8 bytes: 192 bytes.
        assert_eq!(fields, [first, 0, 0, 192, second, 0, 192, 192], "key, file, offset, length");
        let stored =
            fs::read(scratch.time(7).join("data-000")).expect("the record file is readable");
        let expected: Vec<u8> = (0..2).flat_map(block_bits).flat_map(u64::to_le_bytes).collect();
        assert_eq!(stored.len(), 384, "the interior cells of both blocks, and nothing else");
        assert_eq!(stored, expected, "each block's values, at its offset");
    }

    // Goal: a checkpoint written after init allocates nothing, over an existing number, which it
    // replaces, and over a `.partial` that a crash left (ADR-0003). Method: each case writes
    // under the allocation guard what differs from what is there, reads back as the new output,
    // and leaves neither a `.partial` nor a `.old` behind.
    #[test]
    fn writing_a_checkpoint_over_an_existing_number_after_init_does_not_allocate() {
        let scratch = Scratch::new("no-allocation");
        let mut writer = writer(&scratch.output(), &BuildFields::current());
        writer.write(0, MOMENT, gather).expect("the scratch directory is writable");
        let partial = scratch.output().join("000001.ndf.partial");
        fs::create_dir(&partial).expect("a left directory");
        for file in ["blocks", "data-000"] {
            fs::write(partial.join(file), b"left by a crash").expect("a left file");
        }
        for number in [0, 1] {
            let moment = Moment { time: 2.5, steps: 20_000 + u64::from(number) };
            alloc_guard::assert_no_allocations(|| {
                writer
                    .write(number, moment, |_, _, cells| cells.fill(0.5))
                    .expect("the scratch directory is writable");
            });
            let output = read(&scratch.time(number)).expect("the new checkpoint can be read");
            assert_eq!(output.index.moment, moment, "output time {number} is the new one");
            let filled = output.blocks.iter().flatten().all(|value| value.to_bits() == HALF);
            assert!(filled, "with the new values");
        }
        let entries = fs::read_dir(scratch.output()).expect("the output's directory is readable");
        let mut names: Vec<String> = entries
            .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["000000.ndf", "000001.ndf"], "nothing but the output times is left");
    }

    /// The bits of 0.5.
    const HALF: u64 = 0.5_f64.to_bits();

    // Goal: an output that a run cannot go on from is refused with an error that names its path,
    // what it is and the fix: an output of another kind, and a variable stored in f32. Method: the
    // index of a written checkpoint is edited, and the record file cut to the f32's length.
    #[test]
    fn an_output_that_is_no_checkpoint_is_refused() {
        let scratch = Scratch::new("no-checkpoint");
        let _: Output = written(&scratch);
        let index = scratch.time(7).join("index.toml");
        let text = fs::read_to_string(&index).expect("the index is readable");
        let cases = [
            ("kind = \"checkpoint\"", "kind = \"cast\"", "the output is of kind `cast`"),
            (
                "centring = \"cell\"\ntype = \"f64\"\n\n[variable.energy]",
                "centring = \"cell\"\ntype = \"f32\"\n\n[variable.energy]",
                "its variable `density` has centring `cell` and type `f32`",
            ),
        ];
        for (from, into, problem) in cases {
            let edited = text.replacen(from, into, 1);
            assert_ne!(edited, text, "the edit changes the index");
            fs::write(&index, edited).expect("the index is writable");
            if into.contains("f32") {
                shorten(&scratch.time(7));
            }
            let error = read(&scratch.time(7)).expect_err("it is no checkpoint");
            assert_eq!(error.reason, Reason::Damaged, "{error}");
            let start = format!("{}: {problem}", scratch.time(7).display());
            assert!(error.message.starts_with(&start), "{error}");
            assert!(error.message.ends_with("restart from an output of kind `checkpoint`"));
        }
    }

    // Goal: the reader returns the results version that the index records, not its own, so that a
    // restart can tell results of another version apart.
    #[test]
    fn another_results_version_is_read_as_recorded() {
        let scratch = Scratch::new("results-version");
        let _: Output = written(&scratch);
        let index = scratch.time(7).join("index.toml");
        let text = fs::read_to_string(&index).expect("the index is readable");
        let later = RESULTS_VERSION + 1;
        let own = format!("\nresults_version = {RESULTS_VERSION}\n");
        let edited = text.replacen(&own, &format!("\nresults_version = {later}\n"), 1);
        assert_ne!(edited, text, "the edit changes the index");
        fs::write(&index, edited).expect("the index is writable");
        let output = read(&scratch.time(7)).expect("another results version is read");
        assert_eq!(output.index.description.build.results_version, later);
    }

    // Goal: an output of a run whose directory does not exist is refused with an error that names
    // the path and the fix.
    #[test]
    fn an_output_in_a_missing_directory_names_its_path() {
        let scratch = Scratch::new("missing-directory");
        let directory = scratch.0.join("missing").join("restart");
        let written = writer(&directory, &made_up_build()).write(0, MOMENT, gather);
        let refused = written.expect_err("a missing directory is refused");
        let WriteError::Container(error) = refused else {
            panic!("the container refuses the directory, not the kind: {refused}");
        };
        assert_eq!(error.reason, Reason::System, "{error}");
        assert!(error.message.starts_with(&directory.display().to_string()), "{error}");
        assert!(error.message.contains("check that"), "it says the fix: {error}");
    }

    // Goal: a path that holds a line break and a carriage return is shown escaped, as the
    // command line shows a path, so that the error stays one line that names the real path.
    #[test]
    fn a_path_with_control_characters_is_shown_escaped() {
        let scratch = Scratch::new("control\n\rcharacters");
        let error = read(&scratch.time(0)).expect_err("a missing checkpoint cannot be read");
        assert_eq!(error.reason, Reason::System, "{error}");
        let path = scratch.time(0).display().to_string();
        let shown = path.replace('\n', "\\n").replace('\r', "\\r");
        assert!(error.message.starts_with(&shown), "{error}");
        assert!(!error.message.contains(['\n', '\r']), "one line: {error}");
    }

    // Goal: a NaN in the data is refused, naming the block and the index: NaN is always a bug
    // (ADR-0005), and a restart must not start from one.
    #[test]
    fn a_value_that_is_not_finite_is_refused() {
        let scratch = Scratch::new("nan-data");
        let _: Output = written(&scratch);
        let file = scratch.time(7).join("data-000");
        let mut stored = fs::read(&file).expect("the record file is readable");
        // Block 1 starts at byte 192, and its first variable is `density`.
        let slot = stored.get_mut(192 + 3 * 8..192 + 4 * 8).expect("a fourth value of block 1");
        slot.copy_from_slice(&f64::NAN.to_le_bytes());
        fs::write(&file, stored).expect("the record file is writable");
        let error = read(&scratch.time(7)).expect_err("a NaN is refused");
        assert_eq!(error.reason, Reason::Damaged, "{error}");
        let problem = "block 1 holds a value of `density` that is not finite at index 3";
        assert!(error.message.contains(problem), "{error}");
    }

    // Goal: a value that is not finite is never written: NaN is always a bug (ADR-0005).
    #[test]
    #[should_panic(expected = "a value to write is not finite")]
    fn a_value_that_is_not_finite_is_not_written() {
        let scratch = Scratch::new("nan");
        let mut writer = writer(&scratch.output(), &made_up_build());
        drop(writer.write(0, MOMENT, |_, _, cells| cells.fill(f64::INFINITY)));
    }

    // Goal: a time that is not finite is a programmer error.
    #[test]
    #[should_panic(expected = "the time is finite")]
    fn a_time_that_is_not_finite_is_rejected() {
        let scratch = Scratch::new("time-infinite");
        let moment = Moment { time: f64::INFINITY, ..MOMENT };
        drop(writer(&scratch.output(), &made_up_build()).write(0, moment, gather));
    }

    // Goal: a negative time is a programmer error.
    #[test]
    #[should_panic(expected = "the time is not negative")]
    fn a_negative_time_is_rejected() {
        let scratch = Scratch::new("time-negative");
        let moment = Moment { time: -0.5, ..MOMENT };
        drop(writer(&scratch.output(), &made_up_build()).write(0, moment, gather));
    }

    /// Makes a writer of an output that records `combination` and `configuration`, for the blocks
    /// with the keys `keys`.
    fn made(combination: &str, configuration: &str, keys: &[Key]) -> FieldWriter<Checkpoint> {
        let build = made_up_build();
        let contents = Contents {
            output: "restart",
            initialised: checkpoint(&["density"]),
            problem: problem(),
            mesh: unit_mesh(CELLS),
            provenance: Provenance { build: &build, combination, different_build: "" },
        };
        FieldWriter::new(Path::new("never-written"), contents, keys, configuration)
    }

    // Goal: a writer whose outputs would not name the combination that wrote them is a programmer
    // error (ADR-0041).
    #[test]
    #[should_panic(expected = "every output records its combination")]
    fn an_output_without_a_combination_is_rejected() {
        drop(made("", CONFIGURATION, &keys()));
    }

    // Goal: a combination that the index cannot hold on one line is a programmer error.
    #[test]
    #[should_panic(expected = "a build field is one line: combination")]
    fn an_unquotable_combination_is_rejected() {
        drop(made("Llf\nHlle", CONFIGURATION, &keys()));
    }

    // Goal: a writer whose outputs would not record their configuration is a programmer error.
    #[test]
    #[should_panic(expected = "every output records its configuration")]
    fn an_output_without_a_configuration_is_rejected() {
        drop(made("Combination", "", &keys()));
    }

    // Goal: a writer of outputs without blocks is a programmer error.
    #[test]
    #[should_panic(expected = "an output holds 1 to")]
    fn an_output_without_blocks_is_rejected() {
        drop(made("Combination", CONFIGURATION, &[]));
    }

    // Goal: a path too long to open without allocating is a programmer error, at init.
    #[test]
    #[should_panic(expected = "an output's paths stay under")]
    fn a_path_of_384_bytes_is_rejected() {
        let directory = PathBuf::from("p".repeat(384));
        drop(writer(&directory, &made_up_build()));
    }

    /// A kind that writes variables of both types and of two sizes, and leaves the last one unset.
    #[derive(Debug)]
    struct Forgetful;

    impl Forgetful {
        /// A cell-centred and a face-centred variable in `f64`, then two cell-centred ones in
        /// `f32`.
        fn fields() -> Fields {
            let variable = |name: &str, centring: Centring, value_type: ValueType| Variable {
                name: name.into(),
                centring,
                value_type,
                component: None,
            };
            let listed = [
                variable("density", Centring::Centre, ValueType::F64),
                variable("flux", Centring::Face(Axis::AlongX), ValueType::F64),
                variable("filled", Centring::Centre, ValueType::F32),
                variable("unset", Centring::Centre, ValueType::F32),
            ];
            Fields { parameters: Box::default(), variables: Box::new(listed) }
        }

        /// The writer of the kind's output in the directory `output`, with one block.
        fn writer(output: &Path) -> FieldWriter<Self> {
            let build = made_up_build();
            let contents = Contents {
                output: "forgetful",
                initialised: Initialised { kind: "forgetful", field: Self, fields: Self::fields() },
                problem: problem(),
                mesh: unit_mesh(CELLS),
                provenance: Provenance {
                    build: &build,
                    combination: "Combination",
                    different_build: "",
                },
            };
            FieldWriter::new(output, contents, &[Key::new(0, [0, 0, 0])], CONFIGURATION)
        }
    }

    impl FieldOutput for Forgetful {
        fn init(_: Request<'_>) -> Result<(Self, Fields), String> {
            Ok((Self, Self::fields()))
        }

        fn fill<Gather>(&mut self, slot: Slot<'_>, _: &Gather) -> Result<(), String>
        where
            Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
        {
            assert_eq!(slot.block, BlockNumber::new(0), "the output holds one block");
            match slot.values {
                ValuesMut::F64(cells) => cells.fill(0.5),
                ValuesMut::F32(cells) if slot.variable == VariableNumber::new(2) => cells.fill(0.5),
                ValuesMut::F32(_) => {}
            }
            Ok(())
        }
    }

    // Goal: a writer holds one buffer for each type, as long as the largest variable of that type,
    // and none for a type that no variable has.
    #[test]
    fn a_buffer_holds_the_largest_variable_of_its_type() {
        let mixed = Forgetful::writer(Path::new("never-written")).buffers;
        assert_eq!(mixed.doubles.len(), 15, "the 5 by 3 faces along x");
        assert_eq!(mixed.singles.len(), 12, "the 4 by 3 cells");
        let doubles = made("Combination", CONFIGURATION, &keys()).buffers;
        assert_eq!((doubles.doubles.len(), doubles.singles.len()), (12, 0), "no f32 variable");
    }

    // Goal: a variable in f64 that is left unset stops the run, rather than being written with the
    // values of the variable before it.
    #[test]
    #[should_panic(expected = "a value to write is not finite")]
    fn an_unset_variable_in_f64_is_not_written() {
        let scratch = Scratch::new("unset-f64");
        let mut writer = writer(&scratch.output(), &made_up_build());
        drop(writer.write(0, MOMENT, |_, variable, cells| {
            if variable == VariableNumber::new(0) {
                cells.fill(0.5);
            }
        }));
    }

    // Goal: the same of a variable in f32.
    #[test]
    #[should_panic(expected = "a value to write is not finite")]
    fn an_unset_variable_in_f32_is_not_written() {
        let scratch = Scratch::new("unset-f32");
        drop(Forgetful::writer(&scratch.output()).write(0, MOMENT, gather));
    }

    // Goal: an output time that cannot be finished is refused with the container's error, not a
    // panic. Method: the directory being written is removed while its values are gathered.
    #[test]
    fn an_output_time_that_cannot_be_finished_is_refused() {
        let scratch = Scratch::new("unfinished");
        let partial = scratch.output().join("000000.ndf.partial");
        let removing = |block: BlockNumber, variable: VariableNumber, cells: &mut [f64]| {
            gather(block, variable, cells);
            if (block, variable) == (BlockNumber::new(1), VariableNumber::new(1)) {
                fs::remove_dir_all(&partial).expect("the directory is being written");
            }
        };
        let written = writer(&scratch.output(), &made_up_build()).write(0, MOMENT, removing);
        let refused = written.expect_err("its directory is gone");
        let WriteError::Container(error) = refused else {
            panic!("the container refuses the output time, not the kind: {refused}");
        };
        assert_eq!(error.reason, Reason::System, "{error}");
        assert!(error.message.starts_with(&partial.display().to_string()), "{error}");
    }

    // Goal: a write of a block's values that the disk refuses ends the output time with the
    // container's error, not a panic, and puts no output time in place. Method: the last write
    // goes to a stand-in for a full disk, since the container sizes its files before the first.
    #[test]
    fn a_refused_write_of_a_block_is_the_container_s_error() {
        let scratch = Scratch::new("refused-write");
        let full = || {
            let place = Place { path: Path::new("data-000"), line: None };
            Error::new(Reason::System, place, "no space is left", "free some")
        };
        let last = (BlockNumber::new(1), VariableNumber::new(1));
        let mut writer = writer(&scratch.output(), &made_up_build());
        let time = OutputTime { number: 0, moment: MOMENT };
        let written = writer.write_through(time, gather, |output, place, values| {
            if place == last {
                return Err(full());
            }
            output.write(place.0, place.1, values)
        });
        let refused = written.expect_err("the disk is full");
        let WriteError::Container(error) = refused else {
            panic!("the container refuses the write, not the kind: {refused}");
        };
        assert_eq!(error, full(), "the disk's refusal is passed on");
        assert!(!scratch.time(0).exists(), "a refused output time is not in place");
    }

    // Goal: an output time that was not written is shown as the message of what refused it.
    #[test]
    fn a_write_error_is_shown_as_its_message() {
        let place = Place { path: Path::new("out/restart"), line: None };
        let container = Error::new(Reason::System, place, "no space is left", "free some");
        let shown = WriteError::from(container).to_string();
        assert_eq!(shown, "out/restart: no space is left: free some");
        let refused = WriteError::Refused("output.small.precision: too small".into());
        assert_eq!(refused.to_string(), "output.small.precision: too small");
    }

    // Goal: the mesh of a run covers the unit cube with one block of one level.
    #[test]
    fn the_unit_mesh_is_one_block_over_the_unit_cube() {
        let expected = Mesh {
            coordinates: Coordinates::Cartesian,
            lower: [0.0, 0.0, 0.0],
            upper: [1.0, 1.0, 1.0],
            cells: [4, 3, 1],
            block_cells: [4, 3, 1],
            levels: 1,
        };
        assert_eq!(unit_mesh(CELLS), expected);
    }

    // Goal: a checkpoint of a state with a variable that is not cell-centred is a programmer
    // error, even beside one that is.
    #[test]
    #[should_panic(expected = "a checkpoint holds cell-centred variables in f64")]
    fn a_checkpoint_of_a_face_centred_variable_is_rejected() {
        let mut listed = variables(&["density", "flux"]);
        listed[1].centring = Centring::Face(Axis::AlongX);
        drop(Checkpoint::fields(&listed));
    }

    /// Cuts the records of the output time in `directory` to those of blocks whose first
    /// variable takes 4 bytes a value: 144 bytes each, and changes the table to match.
    fn shorten(directory: &Path) {
        let [first, second] = keys().map(Key::bits);
        let fields = [first, 0, 0, 144, second, 0, 144, 144];
        let mut table = b"NDFBLOCK".to_vec();
        table.extend(fields.into_iter().flat_map(u64::to_le_bytes));
        fs::write(directory.join("blocks"), table).expect("the table is writable");
        let zeros = [0_u8; 288];
        assert_eq!(zeros.len(), 2 * 144, "two records");
        fs::write(directory.join("data-000"), zeros).expect("the data is writable");
    }
}
