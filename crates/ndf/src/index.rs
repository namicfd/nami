//! The index of a `.ndf` output, `index.toml`: what the output holds, in nami's subset of TOML
//! (ADR-20261217-0003, point 2), in version 1.0.
//!
//! Its sections are `[format]`, with the format's name and major and minor version, `[output]`,
//! `[problem]` and `[problem.parameters]`, `[mesh]`, one `[variable.<name>]` per variable,
//! `[blocks]`, `[files]`, `[build]`, and `[requires]` when something is required. It is written
//! with [`crate::toml`]'s values, every float in the shortest form that reads back to the same
//! bits, `{:e}` as the diagnostics write it, and read with [`crate::toml::parse`], leniently: a
//! reader asks for the keys it knows and ignores the others, except the features that
//! `[requires]` names (ADR-20261217-0001, point 6). Version 1.0 knows no feature, so the writer
//! writes no `[requires]` and the reader refuses every feature that one names.
//!
//! `[output]` holds the output's name and kind, the time and the steps, and the parameters of
//! its kind, such as a cast's `precision`, as keys and values that the writer is given: every
//! other key of `[output]` is one, so a new kind needs no change here. `[problem.parameters]`
//! holds the configuration's keys that define the problem, with their values. Where each key is
//! read: `[format]` by [`read`], which refuses another name or major version; the variables,
//! `[mesh]`'s `block_cells`, `[blocks]` and `[files]` by the reader of the records
//! (`crate::read`), which needs them to find each block's values; the rest by whoever reads an
//! output: among others the viewer, which places blocks with `[mesh]`, the solver's restart,
//! which compares `[build]` (ADR-0041, point 7), and the determinism hash, which orders the
//! values with `[mesh]` (`cargo xtask determinism`). In the plans, the viewer also picks an
//! exact solution with `[problem]`, which it does not do yet.

use core::fmt::{self, Write as _};

use crate::blocks::{RECORD_BYTES, TableShape};
use crate::error::{Problem, Reason};
use crate::names::{RECORD_FILES_MAX, output_name_holds};
use crate::toml::{self, Document, Entry, Source, Value};

/// The format's name, in `[format]`.
pub const FORMAT_NAME: &str = "ndf";

/// The major version that this build writes and reads: a reader refuses any other.
pub const MAJOR: u32 = 1;

/// The minor version that this build writes. A reader reads any minor version of its major one.
pub const MINOR: u32 = 0;

/// The features of `[requires]` that this build understands: none in version 1.0.
pub const FEATURES: [&str; 0] = [];

/// The most variables an output may hold: a bound on the reader's loop.
pub const VARIABLES_MAX: u32 = 1024;

/// The bytes of the index's `time` and `steps` lines, at most: the writer formats them on the
/// stack. The longest time, such as `1.2345678901234567e-308`, takes 23 bytes, and the largest
/// step count 19.
pub const MOMENT_BYTES_MAX: u32 = 64;

/// The keys of `[output]` that are not its kind's parameters.
const OUTPUT_KEYS: [&str; 4] = ["name", "kind", "time", "steps"];

/// The axes, in the order of a `[u32; 3]` or `[f64; 3]` of `[mesh]`.
const AXES: [Axis; 3] = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];

/// The centrings a variable may have.
const CENTRINGS: [Centring; 4] = [
    Centring::Centre,
    Centring::Face(Axis::AlongX),
    Centring::Face(Axis::AlongY),
    Centring::Face(Axis::AlongZ),
];

/// The types a variable may be stored as.
const VALUE_TYPES: [ValueType; 2] = [ValueType::F64, ValueType::F32];

/// What an output's index says, but the time and the steps: what every output time of one
/// output shares, given to the writer at init.
#[derive(Clone, Debug, PartialEq)]
pub struct Description {
    /// `[output]`, but the time and the steps.
    pub output: OutputSection,
    /// `[problem]` and `[problem.parameters]`.
    pub problem: ProblemSection,
    /// `[mesh]`.
    pub mesh: Mesh,
    /// One `[variable.<name>]` each, in the order of their `position` in a block's record.
    pub variables: Box<[Variable]>,
    /// `[build]`.
    pub build: BuildFields,
}

/// An index as read back.
#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    /// The minor version of the format, of major version [`MAJOR`].
    pub minor: u32,
    /// The simulation's time and steps.
    pub moment: Moment,
    /// The rest of what the index says.
    pub description: Description,
    /// `[blocks]`: the table's records and their size.
    pub table: TableShape,
    /// `[files]`: the record files.
    pub file_count: u32,
}

/// `[output]`: the output's name and kind, and its kind's parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputSection {
    /// The output's name in the configuration, `[output.<name>]`.
    pub name: Box<str>,
    /// Its kind, such as `checkpoint` or `cast`.
    pub kind: Box<str>,
    /// Its kind's own keys and values, such as a cast's `precision`, in the order written.
    pub parameters: Box<[Parameter]>,
}

/// `[problem]` and `[problem.parameters]`: the problem's definition (ADR-20261217-0001,
/// point 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemSection {
    /// The name that the problem crate declares.
    pub name: Box<str>,
    /// The equation system.
    pub system: Box<str>,
    /// The configuration's keys that define the problem, and their values, in the order
    /// written.
    pub parameters: Box<[Parameter]>,
}

/// A key of a section and its value: a dotted key, such as `advection.speed`, relative to its
/// section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    /// The key, its bare segments joined by dots.
    pub name: Box<str>,
    /// The value.
    pub value: Value,
}

/// The simulation's time and steps that an output time records.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The simulation time, finite and not negative.
    pub time: f64,
    /// The steps taken, at most `i64::MAX`, the subset's largest integer.
    pub steps: u64,
}

/// `[mesh]`: the domain, its root grid, its blocks and its levels.
#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    /// The coordinate system.
    pub coordinates: Coordinates,
    /// The domain's lower bound along x, y and z.
    pub lower: [f64; 3],
    /// The domain's upper bound along x, y and z.
    pub upper: [f64; 3],
    /// The root grid's cells along x, y and z.
    pub cells: [u32; 3],
    /// A block's interior cells along x, y and z.
    pub block_cells: [u32; 3],
    /// The levels of refinement: 1 until refinement.
    pub levels: u32,
}

/// The coordinate system of a mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coordinates {
    /// `"cartesian"`.
    Cartesian,
}

/// `[variable.<name>]`: one variable of every block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    /// The name, one bare key.
    pub name: Box<str>,
    /// Where its values lie in a cell.
    pub centring: Centring,
    /// The type its values are stored in.
    pub value_type: ValueType,
    /// The axis of a vector's component, which `component` names, if it is one.
    pub component: Option<Axis>,
}

/// Where a variable's values lie: at cell centres, or on the faces normal to an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Centring {
    /// `"cell"`: one value per cell, at its centre.
    Centre,
    /// `"face_x"`, `"face_y"` or `"face_z"`: one value per face, so one more than the cells
    /// along that axis.
    Face(Axis),
}

/// An axis of the mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// `"x"`.
    AlongX,
    /// `"y"`.
    AlongY,
    /// `"z"`.
    AlongZ,
}

/// The type a variable's values are stored in, little-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    /// `"f64"`.
    F64,
    /// `"f32"`.
    F32,
}

/// A variable's place in a block's record, its `position`, counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VariableNumber(u32);

/// `[build]`: the build that wrote the output (ADR-0041, points 6 and 7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildFields {
    /// The version of the results.
    pub results_version: u32,
    /// The commit.
    pub commit: Box<str>,
    /// Whether the tree was clean.
    pub tree: Box<str>,
    /// The compiler.
    pub rustc: Box<str>,
    /// The hash of `Cargo.lock`.
    pub cargo_lock: Box<str>,
    /// The target.
    pub target: Box<str>,
    /// The target's CPU features.
    pub cpu_flags: Box<str>,
    /// The type names of the compiled combination (ADR-0037).
    pub combination: Box<str>,
    /// The fields that a restart let differ, separated by commas: empty if none.
    pub different_build: Box<str>,
}

impl Axis {
    /// The axis's name: `x`, `y` or `z`.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::AlongX => "x",
            Self::AlongY => "y",
            Self::AlongZ => "z",
        };
        assert_eq!(name.len(), 1, "an axis is one letter");
        assert!(name.bytes().all(|byte| byte.is_ascii_lowercase()), "a lowercase letter");
        name
    }

    /// The axis's place in a `[u32; 3]` or `[f64; 3]`: 0, 1 or 2.
    #[must_use]
    pub fn position(self) -> u32 {
        let position = match self {
            Self::AlongX => 0,
            Self::AlongY => 1,
            Self::AlongZ => 2,
        };
        assert!(position < 3, "three axes");
        let place = usize::try_from(position).expect("a u32 fits in usize");
        assert_eq!(AXES.get(place), Some(&self), "the axes are listed in their order");
        position
    }
}

impl Coordinates {
    /// The coordinate system's name in the index.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::Cartesian => "cartesian",
        };
        assert!(!name.is_empty(), "a coordinate system has a name");
        assert!(name.bytes().all(|byte| byte.is_ascii_lowercase()), "a lowercase name");
        name
    }
}

impl Centring {
    /// The centring's name in the index.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::Centre => "cell",
            Self::Face(Axis::AlongX) => "face_x",
            Self::Face(Axis::AlongY) => "face_y",
            Self::Face(Axis::AlongZ) => "face_z",
        };
        assert!(name == "cell" || name.starts_with("face_"), "a centring is a cell or a face");
        assert!(toml::bare_key_holds(name), "a centring's name is a bare key");
        name
    }
}

impl ValueType {
    /// The type's name in the index.
    #[must_use]
    pub fn name(self) -> &'static str {
        let name = match self {
            Self::F64 => "f64",
            Self::F32 => "f32",
        };
        assert!(name.starts_with('f'), "a stored type is a float");
        assert_eq!(name.len(), 3, "`f32` or `f64`");
        name
    }

    /// The bytes of one value.
    #[must_use]
    pub fn bytes(self) -> u64 {
        let bytes = match self {
            Self::F64 => 8,
            Self::F32 => 4,
        };
        assert!(bytes == 4 || bytes == 8, "a float takes four or eight bytes");
        assert_eq!(self.name().ends_with("64"), bytes == 8, "an f64 takes eight bytes");
        bytes
    }
}

/// The choice among `choices` whose name, as `name_of` gives it, is `name`, if one is.
fn named<Choice, NameOf>(choices: &[Choice], name: &str, name_of: NameOf) -> Option<Choice>
where
    Choice: Copy,
    NameOf: Fn(Choice) -> &'static str,
{
    assert!(!choices.is_empty(), "a key has choices");
    let found = choices.iter().copied().find(|&choice| name_of(choice) == name);
    if let Some(choice) = found {
        assert_eq!(name_of(choice), name, "the choice has the name");
    }
    found
}

impl VariableNumber {
    /// The variable number of raw value `value`.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// The raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

impl Mesh {
    /// The values of a variable of `centring` in one block: its interior cells, with one more
    /// along the axis of a face-centred variable. Their count must fit in `u64`, which [`read`]
    /// checks of every index it reads.
    #[must_use]
    pub fn values(&self, centring: Centring) -> u64 {
        let values = self.values_counted(centring).expect("a block's values fit in u64");
        assert!(values > 0, "a block holds values");
        values
    }

    /// The count of [`Mesh::values`], or `None` when it does not fit in `u64`.
    fn values_counted(&self, centring: Centring) -> Option<u64> {
        let mut values = 1_u64;
        for (axis, cells) in AXES.into_iter().zip(self.block_cells) {
            assert!(cells > 0, "a block has cells along {}", axis.name());
            let faces = centring == Centring::Face(axis);
            let along = u64::from(cells) + u64::from(faces);
            values = values.checked_mul(along)?;
        }
        assert!(values > 0, "a block holds values");
        Some(values)
    }
}

impl Description {
    /// The bytes of one block's record: the sum of its variables' sizes (ADR-20261217-0003,
    /// point 4). They must fit in `u64`, which [`read`] checks of every index it reads.
    #[must_use]
    pub fn record_length(&self) -> u64 {
        let length = self.record_length_counted().expect("a record's length fits in u64");
        assert!(length > 0, "a record holds bytes");
        length
    }

    /// The count of [`Description::record_length`], or `None` when it, or the values of one of
    /// its variables, do not fit in `u64`.
    fn record_length_counted(&self) -> Option<u64> {
        assert!(!self.variables.is_empty(), "an output holds a variable");
        let mut length = 0_u64;
        for variable in &self.variables {
            let values = self.mesh.values_counted(variable.centring)?;
            let bytes = values.checked_mul(variable.value_type.bytes())?;
            length = length.checked_add(bytes)?;
        }
        assert!(length > 0, "a record holds bytes");
        Some(length)
    }

    /// Where the values of `variable` start in a block's record, in bytes, and how many there
    /// are.
    #[must_use]
    pub fn variable_extent(&self, variable: VariableNumber) -> (u64, u64) {
        let position = usize::try_from(variable.0).expect("a u32 fits in usize");
        let before = self.variables.get(..position).expect("the variable is the output's");
        let found = self.variables.get(position).expect("the variable is the output's");
        let start = before.iter().fold(0_u64, |sum, other| {
            sum + self.mesh.values(other.centring) * other.value_type.bytes()
        });
        let values = self.mesh.values(found.centring);
        let end = start + values * found.value_type.bytes();
        assert!(start < end, "the variable holds values");
        assert!(end <= self.record_length(), "the variable ends inside the record");
        (start, values)
    }

    /// The number of the variable named `name`, if the output holds it.
    #[must_use]
    pub fn variable(&self, name: &str) -> Option<VariableNumber> {
        let position = self.variables.iter().position(|variable| &*variable.name == name)?;
        let number = u32::try_from(position).expect("an output holds at most 1024 variables");
        assert!(number < VARIABLES_MAX, "an output holds at most {VARIABLES_MAX} variables");
        let found = self.variables.get(position).map(|variable| &*variable.name);
        assert_eq!(found, Some(name), "the number is that of the variable named");
        Some(VariableNumber(number))
    }
}

/// Writes `value` as the index writes it: a float in `{:e}`, the shortest form that reads back
/// to the same bits, as the diagnostics write it; any other value as the subset reads it back.
fn value_write(text: &mut String, value: &Value) {
    let before = text.len();
    let written = match value {
        Value::Float(float) => {
            assert!(float.is_finite(), "an index holds finite floats: {float}");
            write!(text, "{float:e}")
        }
        Value::Text(_) | Value::Integer(_) | Value::Boolean(_) => write!(text, "{value}"),
    };
    // #[gamma::skip(stmt.delete_call, reason = "writing to a String cannot fail")]
    written.expect("writing to a String cannot fail");
    assert!(text.len() > before, "a value takes text");
}

/// Writes the line `key = value`.
fn line_write(text: &mut String, key: &str, value: &Value) {
    assert!(key.split('.').all(toml::bare_key_holds), "a key is bare keys and dots: {key}");
    assert!(text.is_empty() || text.ends_with('\n'), "a line starts where the last one ended");
    text.push_str(key);
    text.push_str(" = ");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    value_write(text, value);
    text.push('\n');
}

/// The value of the string `text`.
fn text_value(text: &str) -> Value {
    assert!(toml::text_holds(text), "the subset can hold the string {text:?}");
    Value::Text(text.into())
}

/// The value of the integer `integer`, which must fit in `i64`.
fn integer_value(integer: u64) -> Value {
    let Ok(signed) = i64::try_from(integer) else {
        panic!("the subset's integers fit in i64: {integer}");
    };
    assert!(signed >= 0, "an unsigned integer is not negative");
    assert_eq!(signed.unsigned_abs(), integer, "the conversion keeps the value");
    Value::Integer(signed)
}

/// Writes `parameters` as lines, asserting that each is a dotted key that no other line of
/// `reserved` uses, and that none lies below another, which the parser would refuse.
fn parameters_write(text: &mut String, parameters: &[Parameter], reserved: &[&str]) {
    for parameter in parameters {
        let first = parameter.name.split('.').next().expect("a split yields a segment");
        assert!(!reserved.contains(&first), "`{}` is a key of its section", parameter.name);
        let named = parameters.iter().filter(|other| other.name == parameter.name).count();
        assert_eq!(named, 1, "the parameter `{}` is named once", parameter.name);
        let table = toml::Table(&parameter.name);
        let outer = parameters.iter().any(|other| table.holds(&other.name));
        assert!(!outer, "the parameter `{}` has a value and is no table", parameter.name);
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        line_write(text, &parameter.name, &parameter.value);
    }
}

/// The index's text before `time` and after `steps`.
///
/// It is the text of an output whose table holds `table`'s records in `file_count` files. The
/// writer puts [`moment_write`]'s lines between the two parts.
#[must_use]
pub fn text_around_moment(
    description: &Description,
    table: TableShape,
    file_count: u32,
) -> (String, String) {
    let Description { output, problem, mesh, variables, build } = description;
    assert!(output_name_holds(&output.name), "an output's name: {}", output.name);
    assert!(toml::bare_key_holds(&output.kind), "an output's kind is a bare key");
    let mut head = String::new();
    head.push_str("[format]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut head, "name", &text_value(FORMAT_NAME));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut head, "major", &integer_value(MAJOR.into()));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut head, "minor", &integer_value(MINOR.into()));
    head.push_str("\n[output]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut head, "name", &text_value(&output.name));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut head, "kind", &text_value(&output.kind));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    parameters_write(&mut head, &output.parameters, &OUTPUT_KEYS);
    let mut tail = String::new();
    tail.push_str("\n[problem]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut tail, "name", &text_value(&problem.name));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut tail, "system", &text_value(&problem.system));
    if !problem.parameters.is_empty() {
        tail.push_str("\n[problem.parameters]\n");
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        parameters_write(&mut tail, &problem.parameters, &[]);
    }
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    mesh_write(&mut tail, mesh);
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    variables_write(&mut tail, variables);
    tail.push_str("\n[blocks]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut tail, "count", &integer_value(table.count.into()));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut tail, "record_bytes", &integer_value(table.record_bytes.into()));
    tail.push_str("\n[files]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(&mut tail, "count", &integer_value(file_count.into()));
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    build_write(&mut tail, build);
    assert!(head.ends_with('\n'), "the head ends a line");
    assert!(tail.ends_with('\n'), "the tail ends a line");
    (head, tail)
}

/// Writes `[mesh]`.
fn mesh_write(text: &mut String, mesh: &Mesh) {
    let Mesh { coordinates, lower, upper, cells, block_cells, levels } = mesh;
    assert!(*levels >= 1, "a mesh has a level");
    text.push_str("\n[mesh]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(text, "coordinates", &text_value(coordinates.name()));
    for (key, bounds) in [("lower", lower), ("upper", upper)] {
        for (axis, bound) in AXES.into_iter().zip(bounds) {
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
            line_write(text, &format!("{key}.{}", axis.name()), &Value::Float(*bound));
        }
    }
    for (key, counts) in [("cells", cells), ("block_cells", block_cells)] {
        for (axis, &count) in AXES.into_iter().zip(counts) {
            assert!(count > 0, "a mesh has cells along {}", axis.name());
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
            line_write(text, &format!("{key}.{}", axis.name()), &integer_value(count.into()));
        }
    }
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(text, "levels", &integer_value((*levels).into()));
}

/// Writes one `[variable.<name>]` per variable, in the order of their positions.
fn variables_write(text: &mut String, variables: &[Variable]) {
    assert!(!variables.is_empty(), "an output holds a variable");
    let count = u32::try_from(variables.len()).ok().filter(|&count| count <= VARIABLES_MAX);
    assert!(count.is_some(), "an output holds at most {VARIABLES_MAX} variables");
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "variables end first")]
    let positions = 0..VARIABLES_MAX;
    for (position, variable) in positions.zip(variables) {
        assert!(toml::bare_key_holds(&variable.name), "a variable's name is a bare key");
        let named = variables.iter().filter(|other| other.name == variable.name).count();
        assert_eq!(named, 1, "the variable `{}` is named once", variable.name);
        writeln!(text, "\n[variable.{}]", variable.name).expect("writing to a String cannot fail");
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        line_write(text, "position", &integer_value(position.into()));
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        line_write(text, "centring", &text_value(variable.centring.name()));
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        line_write(text, "type", &text_value(variable.value_type.name()));
        if let Some(axis) = variable.component {
            // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
            line_write(text, "component", &text_value(axis.name()));
        }
    }
}

/// Writes `[build]`.
fn build_write(text: &mut String, build: &BuildFields) {
    assert!(text.ends_with('\n'), "the section starts on a line of its own");
    text.push_str("\n[build]\n");
    // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
    line_write(text, "results_version", &integer_value(build.results_version.into()));
    for (key, value) in build_texts(build) {
        assert!(!value.contains('\n'), "a build field is one line: {key}");
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        line_write(text, key, &text_value(value));
    }
}

/// The string fields of `[build]`, each with its key, in the order written.
fn build_texts(build: &BuildFields) -> [(&'static str, &str); 8] {
    let BuildFields {
        results_version: _,
        commit,
        tree,
        rustc,
        cargo_lock,
        target,
        cpu_flags,
        combination,
        different_build,
    } = build;
    let texts = [
        ("commit", &**commit),
        ("tree", &**tree),
        ("rustc", &**rustc),
        ("cargo_lock", &**cargo_lock),
        ("target", &**target),
        ("cpu_flags", &**cpu_flags),
        ("combination", &**combination),
        ("different_build", &**different_build),
    ];
    assert!(texts.iter().all(|(key, _)| toml::bare_key_holds(key)), "the keys are bare");
    let held = texts.iter().all(|(_, value)| toml::text_holds(value));
    assert!(held, "the subset holds the build's strings");
    texts
}

/// Writes the index's lines `time = …` and `steps = …`, which go between the parts of
/// [`text_around_moment`], into `out`, which may be a buffer on the stack.
///
/// # Errors
///
/// `out`'s, when it cannot hold the lines.
pub fn moment_write<Out: fmt::Write>(moment: Moment, out: &mut Out) -> fmt::Result {
    let Moment { time, steps } = moment;
    assert!(time.is_finite(), "the time is finite: {time}");
    assert!(time >= 0.0, "the time is not negative: {time}");
    assert!(i64::try_from(steps).is_ok(), "the steps fit in the subset's i64: {steps}");
    write!(out, "time = {time:e}\nsteps = {steps}\n")
}

/// Reads an index from `source`, leniently: it asks for the keys it knows and ignores the
/// others.
///
/// # Errors
///
/// A [`Problem`] of [`Reason::Version`] for another major version, of [`Reason::Feature`] for a
/// `[requires]` feature that this build does not know, and of [`Reason::Damaged`] for a text
/// outside the subset, a key that is missing or of the wrong type, or a value out of range.
pub fn read(source: Source<'_>) -> Result<Index, Problem> {
    let document = toml::parse(source).map_err(|error| Problem {
        reason: Reason::Damaged,
        line: error.line,
        text: error.problem.into_string(),
    })?;
    let keys = Keys { document: &document };
    let minor = version_check(keys)?;
    features_check(&document)?;
    let description = Description {
        output: OutputSection {
            name: keys.text("output.name")?.into(),
            kind: keys.text("output.kind")?.into(),
            parameters: parameters_read(&document, "output.", &OUTPUT_KEYS),
        },
        problem: ProblemSection {
            name: keys.text("problem.name")?.into(),
            system: keys.text("problem.system")?.into(),
            parameters: parameters_read(&document, "problem.parameters.", &[]),
        },
        mesh: mesh_read(keys)?,
        variables: variables_read(&document)?,
        build: build_read(keys)?,
    };
    let moment = Moment { time: keys.time()?, steps: keys.unsigned("output.steps")? };
    let table = TableShape {
        count: keys.count("blocks.count")?,
        record_bytes: keys.u32("blocks.record_bytes")?,
    };
    if table.record_bytes < RECORD_BYTES {
        let text = format!(
            "`blocks.record_bytes` is {}, fewer than the {RECORD_BYTES} of version 1.0",
            table.record_bytes
        );
        return Err(keys.problem("blocks.record_bytes", text));
    }
    let file_count = keys.count("files.count")?;
    if file_count > RECORD_FILES_MAX {
        let text = format!("`files.count` is {file_count}, more than {RECORD_FILES_MAX}");
        return Err(keys.problem("files.count", text));
    }
    lengths_check(keys, &description, table.count)?;
    assert!(!description.variables.is_empty(), "an index read holds a variable");
    assert!(table.count >= 1, "an index read holds a block");
    Ok(Index { minor, moment, description, table, file_count })
}

/// Whether the values of each variable of a block, the bytes of a block's record and those of
/// all `blocks` records fit in `u64`, as a reader counts them: a damaged `[mesh]` can give each
/// block more cells than that.
fn lengths_check(keys: Keys<'_>, description: &Description, blocks: u32) -> Result<(), Problem> {
    let [along_x, along_y, along_z] = description.mesh.block_cells;
    let cells =
        format!("`mesh.block_cells` gives each block {along_x} × {along_y} × {along_z} cells");
    let overflow = "more than a 64-bit count holds";
    let variables = description.variables.iter();
    let unfit = variables
        .clone()
        .find(|variable| description.mesh.values_counted(variable.centring).is_none());
    if let Some(variable) = unfit {
        let text = format!("{cells}: its values of `{}` are {overflow}", variable.name);
        return Err(keys.problem("mesh.block_cells.x", text));
    }
    let Some(length) = description.record_length_counted() else {
        let text = format!("{cells}: the bytes of its record are {overflow}");
        return Err(keys.problem("mesh.block_cells.x", text));
    };
    if length.checked_mul(u64::from(blocks)).is_none() {
        let text = format!(
            "`blocks.count` is {blocks}, of records of {length} bytes: their bytes in all are \
             {overflow}"
        );
        return Err(keys.problem("blocks.count", text));
    }
    assert!(variables.count() > 0, "an index holds a variable");
    assert_eq!(length, description.record_length(), "the counted length is the record's");
    Ok(())
}

/// The format's minor version, after checking its name and its major version.
fn version_check(keys: Keys<'_>) -> Result<u32, Problem> {
    let name = keys.text("format.name")?;
    if name != FORMAT_NAME {
        let text = format!(
            "`format.name` is \"{}\", not \"ndf\": the file is not an ndf index",
            toml::echo(name)
        );
        return Err(keys.problem("format.name", text));
    }
    let major = keys.u32("format.major")?;
    if major != MAJOR {
        let text = format!(
            "the output is of ndf major version {major}, and this build reads major version \
             {MAJOR} only"
        );
        let line = keys.document.entry("format.major").map(|entry| entry.line);
        assert!(line.is_some(), "the major version was read from a line of the index");
        return Err(Problem { reason: Reason::Version, line, text });
    }
    let minor = keys.u32("format.minor")?;
    Ok(minor)
}

/// Whether `[requires]` names only features of [`FEATURES`].
fn features_check(document: &Document) -> Result<(), Problem> {
    let required = document.entries.iter().find_map(|entry| {
        let feature = entry.name.strip_prefix("requires.")?;
        (!FEATURES.contains(&feature)).then_some((feature, entry.line))
    });
    if let Some((feature, line)) = required {
        assert!(!feature.is_empty(), "a key under `[requires]` names a feature");
        let text =
            format!("the output requires the feature `{feature}`, which this build does not know");
        return Err(Problem { reason: Reason::Feature, line: Some(line), text });
    }
    assert!(FEATURES.is_empty(), "version 1.0 knows no feature");
    Ok(())
}

/// The keys under `prefix`, a section's dotted path and a dot, but those of `reserved`, as
/// parameters, in file order.
fn parameters_read(document: &Document, prefix: &str, reserved: &[&str]) -> Box<[Parameter]> {
    assert!(prefix.ends_with('.'), "a prefix is a section and a dot");
    let parameters: Box<[Parameter]> = document
        .entries
        .iter()
        .filter_map(|entry| {
            let name = entry.name.strip_prefix(prefix)?;
            (!reserved.contains(&name))
                .then(|| Parameter { name: name.into(), value: entry.value.clone() })
        })
        .collect();
    assert!(parameters.iter().all(|parameter| !parameter.name.is_empty()), "named parameters");
    parameters
}

/// Reads `[mesh]`.
fn mesh_read(keys: Keys<'_>) -> Result<Mesh, Problem> {
    let coordinates =
        keys.choice("mesh.coordinates", &[Coordinates::Cartesian], Coordinates::name)?;
    // #[gamma::skip(literal.float_to_one, literal.int_increment, reason = "the loop sets all")]
    let mut mesh = Mesh {
        coordinates,
        lower: [0.0; 3],
        upper: [0.0; 3],
        cells: [0; 3],
        block_cells: [0; 3],
        levels: keys.count("mesh.levels")?,
    };
    for (position, axis) in AXES.into_iter().enumerate() {
        let name = axis.name();
        let slots = (
            mesh.lower.get_mut(position),
            mesh.upper.get_mut(position),
            mesh.cells.get_mut(position),
            mesh.block_cells.get_mut(position),
        );
        let (Some(lower), Some(upper), Some(cells), Some(block_cells)) = slots else {
            panic!("three axes, three slots");
        };
        *lower = keys.float(&format!("mesh.lower.{name}"))?;
        *upper = keys.float(&format!("mesh.upper.{name}"))?;
        *cells = keys.count(&format!("mesh.cells.{name}"))?;
        *block_cells = keys.count(&format!("mesh.block_cells.{name}"))?;
    }
    assert!(mesh.block_cells.iter().all(|&cells| cells > 0), "blocks have cells");
    let bounds = mesh.lower.iter().chain(&mesh.upper);
    assert!(bounds.copied().all(f64::is_finite), "the bounds are finite");
    Ok(mesh)
}

/// Reads the `[variable.<name>]` sections, in the order of their positions, which must be 0, 1,
/// 2 and so on, each once.
fn variables_read(document: &Document) -> Result<Box<[Variable]>, Problem> {
    let mut names: Vec<&str> = Vec::new();
    for entry in &document.entries {
        let Some(rest) = entry.name.strip_prefix("variable.") else { continue };
        let name = rest.split('.').next().expect("a split yields a segment");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let bounded =
        u32::try_from(names.len()).ok().filter(|&count| (1..=VARIABLES_MAX).contains(&count));
    let Some(count) = bounded else {
        let text = format!("the index names {} variables, not 1 to {VARIABLES_MAX}", names.len());
        return Err(Problem { reason: Reason::Damaged, line: None, text });
    };
    let keys = Keys { document };
    let mut placed: Vec<(u32, Variable)> = Vec::with_capacity(names.len());
    for name in &names {
        placed.push(variable_read(keys, name)?);
    }
    placed.sort_by_key(|(position, _)| *position);
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "placed ends first")]
    let numbers = 0..count;
    for ((position, variable), expected) in placed.iter().zip(numbers) {
        if *position != expected {
            let last = count - 1;
            let text = format!(
                "the variables' positions are not 0 to {last}, each once: `{}` has {position}",
                variable.name
            );
            return Err(keys.problem(&format!("variable.{}.position", variable.name), text));
        }
    }
    assert_eq!(placed.len(), names.len(), "one variable per name");
    let positions = placed.iter().map(|(position, _)| *position);
    assert!(positions.eq(0..count), "the positions are 0, 1, 2 and so on");
    Ok(placed.into_iter().map(|(_, variable)| variable).collect())
}

/// Reads `[variable.<name>]`, and its position.
fn variable_read(keys: Keys<'_>, name: &str) -> Result<(u32, Variable), Problem> {
    assert!(!name.is_empty(), "a variable has a name");
    let key = |leaf: &str| format!("variable.{name}.{leaf}");
    let position = keys.u32(&key("position"))?;
    let centring = keys.choice(&key("centring"), &CENTRINGS, Centring::name)?;
    let value_type = keys.choice(&key("type"), &VALUE_TYPES, ValueType::name)?;
    let component_key = key("component");
    let component = match keys.document.entry(&component_key) {
        None => None,
        Some(_) => Some(keys.choice(&component_key, &AXES, Axis::name)?),
    };
    let variable = Variable { name: name.into(), centring, value_type, component };
    assert_eq!(&*variable.name, name, "the variable keeps its name");
    Ok((position, variable))
}

/// Reads `[build]`.
fn build_read(keys: Keys<'_>) -> Result<BuildFields, Problem> {
    let text = |key: &str| keys.text(&format!("build.{key}")).map(Box::from);
    let build = BuildFields {
        results_version: keys.u32("build.results_version")?,
        commit: text("commit")?,
        tree: text("tree")?,
        rustc: text("rustc")?,
        cargo_lock: text("cargo_lock")?,
        target: text("target")?,
        cpu_flags: text("cpu_flags")?,
        combination: text("combination")?,
        different_build: text("different_build")?,
    };
    // #[gamma::skip(iter.all_to_any, reason = "build_texts asserts it of each string")]
    let held = build_texts(&build).iter().all(|(_, value)| toml::text_holds(value));
    assert!(held, "the subset holds the strings it read");
    Ok(build)
}

/// The keys of a parsed index, each read as the type it must have.
#[derive(Clone, Copy, Debug)]
struct Keys<'document> {
    /// The parsed text.
    document: &'document Document,
}

impl<'document> Keys<'document> {
    /// The entry of `name`, or the problem that it is missing.
    fn entry(self, name: &str) -> Result<&'document Entry, Problem> {
        assert!(!name.is_empty(), "a key has a name");
        let found = self.document.entry(name);
        let Some(entry) = found else {
            let text = format!("`{name}` is missing");
            return Err(Problem { reason: Reason::Damaged, line: None, text });
        };
        assert_eq!(entry.name, name, "the entry is the key's");
        Ok(entry)
    }

    /// A damaged index's problem `text`, on the line of `name`'s entry if there is one.
    fn problem(self, name: &str, text: String) -> Problem {
        assert!(!name.is_empty(), "a key has a name");
        let line = self.document.entry(name).map(|entry| entry.line);
        assert!(!text.is_empty(), "a problem says what is wrong");
        Problem { reason: Reason::Damaged, line, text }
    }

    /// The problem that `entry`'s value is not `expected`.
    fn mistyped(entry: &Entry, expected: &str) -> Problem {
        assert!(!entry.name.is_empty(), "an entry has a name");
        let found = entry.value.description();
        let text = format!("`{}` is {found}, but must be {expected}", entry.name);
        assert!(expected.starts_with('a'), "an expectation is a noun phrase with an article");
        Problem { reason: Reason::Damaged, line: Some(entry.line), text }
    }

    /// The string of `name`.
    fn text(self, name: &str) -> Result<&'document str, Problem> {
        let entry = self.entry(name)?;
        assert_eq!(entry.name, name, "the entry is the key's");
        let Value::Text(text) = &entry.value else {
            return Err(Self::mistyped(entry, "a string"));
        };
        assert!(toml::text_holds(text), "the parser gives strings that the subset holds");
        Ok(text)
    }

    /// The integer of `name`, which must not be negative.
    fn unsigned(self, name: &str) -> Result<u64, Problem> {
        let entry = self.entry(name)?;
        let Value::Integer(integer) = entry.value else {
            return Err(Self::mistyped(entry, "an integer"));
        };
        let unsigned = u64::try_from(integer)
            .map_err(|_| Self::mistyped(entry, "an integer that is not negative"))?;
        assert!(i64::try_from(unsigned).is_ok(), "it came from an i64");
        assert_eq!(entry.name, name, "the entry is the key's");
        Ok(unsigned)
    }

    /// The integer of `name`, which must fit in `u32`.
    fn u32(self, name: &str) -> Result<u32, Problem> {
        let unsigned = self.unsigned(name)?;
        // #[gamma::skip(try.propagate_to_unwrap, reason = "unsigned has found the entry")]
        let entry = self.entry(name)?;
        let narrow = u32::try_from(unsigned)
            .map_err(|_| Self::mistyped(entry, "an integer that fits in 32 bits"))?;
        assert_eq!(u64::from(narrow), unsigned, "the conversion keeps the value");
        assert_eq!(entry.name, name, "the entry is the key's");
        Ok(narrow)
    }

    /// The count of `name`: an integer from 1 that fits in `u32`.
    fn count(self, name: &str) -> Result<u32, Problem> {
        let count = self.u32(name)?;
        if count == 0 {
            // #[gamma::skip(try.propagate_to_unwrap, reason = "u32 has found the entry")]
            let entry = self.entry(name)?;
            return Err(Self::mistyped(entry, "a count of at least 1"));
        }
        assert!(count >= 1, "a count is at least 1");
        assert!(!name.is_empty(), "a key has a name");
        Ok(count)
    }

    /// The float of `name`, which must be finite.
    fn float(self, name: &str) -> Result<f64, Problem> {
        let entry = self.entry(name)?;
        let Value::Float(float) = entry.value else {
            return Err(Self::mistyped(entry, "a float"));
        };
        if !float.is_finite() {
            return Err(Self::mistyped(entry, "a finite float"));
        }
        assert_eq!(entry.name, name, "the entry is the key's");
        Ok(float)
    }

    /// The string of `name`, which must be the name of one of `choices`, as `name_of` gives it.
    fn choice<Choice, NameOf>(
        self,
        name: &str,
        choices: &[Choice],
        name_of: NameOf,
    ) -> Result<Choice, Problem>
    where
        Choice: Copy,
        NameOf: Fn(Choice) -> &'static str,
    {
        let text = self.text(name)?;
        let Some(choice) = named(choices, text, &name_of) else {
            let shown = toml::echo(text);
            let problem = format!("`{name}` is \"{shown}\", which this build does not know");
            return Err(self.problem(name, problem));
        };
        assert!(!text.is_empty(), "a choice has a name");
        assert_eq!(name_of(choice), text, "the choice is the one the text names");
        Ok(choice)
    }

    /// The time of `[output]`: a finite float that is not negative.
    fn time(self) -> Result<f64, Problem> {
        let time = self.float("output.time")?;
        if time < 0.0 {
            // #[gamma::skip(try.propagate_to_unwrap, reason = "float has found the entry")]
            let entry = self.entry("output.time")?;
            return Err(Self::mistyped(entry, "a float that is not negative"));
        }
        assert!(time >= 0.0, "the time is not negative");
        assert!(time.is_finite(), "the time is finite");
        Ok(time)
    }
}
