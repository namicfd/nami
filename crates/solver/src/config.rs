//! The run's configuration: a strict subset of TOML, with no defaults (ADR-0041).
//!
//! A problem lists the keys it reads in a schema, a slice of [`Key`]s, and [`Config::parse`]
//! reads a file and the command line's `--set key=value` overrides against it. Every key of the
//! schema must be present, no other key may be, and each value must have its key's [`Kind`].
//! Any other input is a [`ConfigError`]: one line that names the file, and the line when one
//! line holds the problem, or the `--set` that does; then what is wrong and the fix.
//! Nothing has a default (`TIGER_STYLE.md`, External events and control flow).
//!
//! The text is nami's subset of TOML, which [`ndf::toml`] reads for the configuration and for
//! every `.ndf` index alike (ADR-20261217-0003, point 9): it refuses text outside the subset
//! and a key or a table defined twice, and its module doc lists the subset. This module checks
//! the text against the schema: it refuses a table that holds no key of the schema, a key that
//! the schema does not list, a missing key, and a value of the wrong type or outside its range.
//! `ndf::toml` reads `inf` only so that a range error can name it: no [`Kind`] accepts it.
//!
//! **Outputs.** A key of kind [`Kind::Output`], named [`OUTPUT_PATTERN`], is a pattern: it stands
//! for the tables `[output.<name>]`, whose names the user chooses (ADR-20261217-0001, point 1).
//! There is at least one, and each holds `kind`, one of nami's [`OUTPUT_KINDS`] or of the
//! problem's own, which the pattern's kind declares ([`Declaration`]); the interval of that kind,
//! `step_interval` for `scalars` and `time_interval` for every other; and the kind's own keys, such
//! as a `cast`'s `variables` and `precision` (`crate::cast`). A name is lowercase letters, digits
//! and `_`, starts with a letter, and is at most [`OUTPUT_TABLE_NAME_BYTES_MAX`] bytes long, so
//! that every path of the output stays short enough.
//!
//! **The problem's definition.** Each key says whether it defines the problem
//! ([`Key::defines_problem`]). [`Config::problem_parameters`] gives those that do, which every
//! output's index records (ADR-20261217-0003, point 2).
//!
//! [`Config::to_toml`] writes the resolved configuration back in the same subset, for an output's
//! `configuration.toml`, and reading that text again gives the same values, bit for bit.

use core::error::Error;
use core::fmt;
use core::fmt::Write as _;

use base::index::CellCount;
use ndf::index::Parameter;
use ndf::names::{
    DIRECTORY_NAME_BYTES_MAX, FILE_NAME_BYTES_MAX, SCALARS_EXTENSION, output_name_holds,
};
/// The parser's quoting of the user's text in a message, which `cli` and `restart` use
/// too, so that every message escapes alike.
pub(crate) use ndf::toml::echo;
use ndf::toml::{self, BLANKS, Header, LINES_MAX, Table, Value};

use crate::cast;
use crate::time_loop::OUTPUT_NAME_BYTES_MAX;

/// The name of the key that stands for every table `[output.<name>]`: a pattern, in which the
/// user chooses `<name>`.
pub const OUTPUT_PATTERN: &str = "output.<name>";

/// The table that holds the tables of the outputs.
const OUTPUT_TABLE: &str = "output";

/// The kinds that nami itself gives an output, as the configuration spells them.
///
/// A problem may declare more ([`Kind::Output`]).
pub const OUTPUT_KINDS: [&str; 3] = [KIND_CHECKPOINT, KIND_CAST, KIND_SCALARS];

/// The kind of an output that holds the full state, from which a run restarts.
pub const KIND_CHECKPOINT: &str = "checkpoint";

/// The kind of an output that holds chosen variables, each cast to `f32` or `f64`.
pub const KIND_CAST: &str = "cast";

/// The kind of an output that holds global numbers every few steps.
pub const KIND_SCALARS: &str = "scalars";

/// The key of an output that names its kind.
const OUTPUT_KIND: &str = "kind";

/// The key of the interval of an output of any kind but [`KIND_SCALARS`], in simulation time.
pub const TIME_INTERVAL: &str = "time_interval";

/// The key of the interval of a [`KIND_SCALARS`] output, in steps.
pub const STEP_INTERVAL: &str = "step_interval";

/// The bytes that the name of an output may have: what [`OUTPUT_NAME_BYTES_MAX`] leaves.
///
/// Of the bytes after the run's directory and its separator, the longest path of an output,
/// `<name>/NNNNNN.ndf.partial/configuration.toml`, takes two separators, a directory's name and a
/// file's name besides `<name>`.
pub const OUTPUT_TABLE_NAME_BYTES_MAX: u32 = 25;
const _: () = assert!(
    OUTPUT_TABLE_NAME_BYTES_MAX + 1 + DIRECTORY_NAME_BYTES_MAX + 1 + FILE_NAME_BYTES_MAX
        == OUTPUT_NAME_BYTES_MAX,
    "the longest path of an output takes the bytes that the run's directory leaves",
);
const _: () = assert!(
    SCALARS_EXTENSION.len() < "/NNNNNN.ndf.partial/configuration.toml".len(),
    "a scalars file, `<name>.jsonl`, is shorter than an output's longest path",
);

/// One key that a problem's configuration must hold, and what its value must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// The dotted path of the key, as in `time.courant`: its tables, then its own name.
    pub name: &'static str,
    /// The type and range its value must have.
    pub kind: Kind,
    /// What the value means, in a few words, for the error that reports the key missing.
    pub meaning: &'static str,
    /// Whether the key defines the problem, so that every output's index records its value: a
    /// key of the equation system, of the boundaries or of the problem's own settings does, and
    /// one of the numerics, such as the Courant number, does not (ADR-20261217-0003, point 2).
    pub defines_problem: bool,
}

/// What a key's value must be: its TOML type and, for a physical quantity, its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A string.
    Text,
    /// An integer that fits in `i64`.
    Integer,
    /// A finite float.
    Float,
    /// `true` or `false`.
    Boolean,
    /// A Courant number ν in (0, 1]: upwind with forward Euler is stable and monotone for
    /// ν ≤ 1, and ν ≤ 0 would never advance the run.
    Courant,
    /// A signal speed: a finite float that is not zero, of either sign. At zero the time step
    /// ν Δx / |a| is infinite; a speed so small that the step overflows to infinity is for the
    /// code that computes the step to refuse.
    Speed,
    /// A number of cells: an integer from 1 to `u32::MAX`, since counts are `u32` (ADR-0002).
    Cells,
    /// The tables `[output.<name>]`, of the one key named [`OUTPUT_PATTERN`]: no single value,
    /// but the [`OutputTable`]s that [`Config::outputs`] gives. It holds the kinds that the
    /// problem adds to [`OUTPUT_KINDS`]: none for most problems.
    Output(&'static [Declaration]),
}

/// A kind of output that writes a reduction of the state, as the configuration spells it.
///
/// It is a `cast`, or a kind of the problem's own, which the problem's schema lists
/// (`crate::cli::key_outputs`) and `crate::problem::Problem::own_outputs` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Declaration {
    /// The kind's name: lowercase letters, digits and `_`, starting with a letter.
    pub name: &'static str,
    /// The keys that a table of this kind holds, all of them, besides `kind` and
    /// `time_interval`.
    pub keys: &'static [OutputKey],
}

/// A key of an output's table that its kind declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputKey {
    /// The key's own name, one bare word, such as `precision`.
    pub name: &'static str,
    /// The type of its value. A value's range is for the kind to check, at init.
    pub value: OutputValue,
    /// What the value means, in a few words, for the error that reports the key missing.
    pub meaning: &'static str,
}

/// The type of the value of an [`OutputKey`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputValue {
    /// A string.
    Text,
    /// An integer that fits in `i64`.
    Integer,
    /// A finite float.
    Float,
    /// `true` or `false`.
    Boolean,
}

/// One output of a run: a table `[output.<name>]` of the configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputTable {
    /// The name that the user chose.
    pub name: Box<str>,
    /// Its kind, with the interval that the kind takes.
    pub kind: OutputKind,
}

/// The kind of an output, with its interval as the configuration gives it: `crate::cli` checks
/// the interval's range, which depends on the end time.
#[derive(Clone, Debug, PartialEq)]
pub enum OutputKind {
    /// The full state, every `time_interval` of simulation time.
    Checkpoint {
        /// The simulation time between checkpoints: finite.
        time_interval: f64,
    },
    /// Global numbers, every `step_interval` steps.
    Scalars {
        /// The steps between records.
        step_interval: i64,
    },
    /// A reduction of the state, such as a `cast`, every so much simulation time.
    Reduction(Reduction),
}

/// An output of a declared kind, as the configuration gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reduction {
    /// The kind, as nami or the problem declares it.
    pub declaration: Declaration,
    /// The simulation time between output times: finite.
    pub time_interval: f64,
    /// The value of each key that the kind declares, in their order, each of its key's type.
    pub settings: Box<[Value]>,
}

/// A configuration that holds every key of its schema, each with a value of the key's kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The keys, in the order the problem listed them.
    schema: &'static [Key],
    /// The value of each key of `schema` but the pattern of the outputs ([`keys_single`]), in
    /// their order.
    values: Box<[Value]>,
    /// The outputs, sorted by name: at least one when `schema` holds their pattern, else none.
    outputs: Box<[OutputTable]>,
}

/// The text a configuration is read from: a file, and the overrides of the command line.
#[derive(Clone, Copy, Debug)]
pub struct Input<'input> {
    /// The file's name, as the errors print it.
    pub file: &'input str,
    /// The file's contents.
    pub text: &'input str,
    /// The `key=value` text of each `--set`, in command-line order.
    pub overrides: &'input [&'input str],
}

/// A configuration that nami refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    /// What is wrong, for code that reacts to it.
    pub reason: Reason,
    /// One line that names the file, and the line when one line holds the problem, or the
    /// `--set` that does; then what is wrong and the fix.
    pub message: Box<str>,
}

/// What is wrong with a refused configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The text is not in nami's subset of TOML.
    Syntax,
    /// A key or a table is written twice, or a key is set twice with `--set`.
    ///
    /// A table that both a header and dotted keys define counts as written twice, and so does a
    /// name to which the file gives both a value and a table.
    Duplicate,
    /// A key that the schema does not list, or a table that holds none of its keys.
    Unknown,
    /// A key of the schema that has no value.
    Missing,
    /// A value of another type than its key's kind.
    WrongType,
    /// A value of the right type outside its key's range.
    OutOfRange,
}

/// Where a value was written: a line of the file, or a `--set` of the command line.
#[derive(Clone, Copy, Debug)]
enum Place<'input> {
    /// The file as a whole, for what no line holds.
    File {
        /// The file's name.
        file: &'input str,
    },
    /// A line of the file, counted from one.
    Line {
        /// The file's name.
        file: &'input str,
        /// The line's number.
        line: u32,
    },
    /// A `--set` override, by its `key=value` text.
    Set {
        /// The override's text.
        text: &'input str,
    },
}

/// A `key = value` as the text wrote it, before the schema checks it.
#[derive(Debug)]
struct Entry<'input> {
    /// The full dotted path: the table, then the key.
    name: String,
    /// The value.
    value: Value,
    /// Where it was written.
    place: Place<'input>,
    /// The table of the header it was written below: empty outside any table and for an
    /// override. The rest of its dotted key defines tables the way dotted keys do in TOML.
    table: String,
}

/// How to fix a refused configuration, as a type of its own so that it cannot be mixed up with
/// the description of the problem.
#[derive(Clone, Copy, Debug)]
struct Fix<'text>(&'text str);

impl Config {
    /// Reads a configuration from `input` against `schema`.
    ///
    /// The overrides replace the file's values, or supply a key the file lacks. The schema is
    /// the problem's code, so a malformed schema is a programmer error and panics.
    ///
    /// # Errors
    ///
    /// A [`ConfigError`] for the first problem found: text outside the subset, a key written
    /// twice, an unknown or a missing key, a value of the wrong type or outside its range, or
    /// an output that is named, or whose table is filled in, against the rule.
    pub fn parse(input: Input<'_>, schema: &'static [Key]) -> Result<Self, ConfigError> {
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        schema_assert(schema);
        assert!(!input.file.is_empty(), "the file needs a name for the errors to print");
        let (mut entries, headers) = parse_file(input)?;
        for text in input.overrides {
            override_apply(&mut entries, text)?;
        }
        assert!(names_unique(&entries), "each key has one entry, so one value");
        let own_kinds = own_kinds_of(schema);
        let patterned = own_kinds.is_some();
        for header in &headers {
            let of_output =
                patterned && output_of(&header.table).is_some_and(|(_, leaf)| leaf.is_none());
            if !of_output && !schema.iter().any(|key| Table(&header.table).holds(key.name)) {
                return Err(unknown_table_error(input.file, header, schema));
            }
        }
        for entry in &entries {
            let of_output =
                patterned && output_of(&entry.name).is_some_and(|(_, leaf)| leaf.is_some());
            if !of_output && !keys_single(schema).any(|key| key.name == entry.name) {
                return Err(unknown_error(entry, schema));
            }
        }
        let mut values = Vec::with_capacity(schema.len());
        for key in keys_single(schema) {
            let Some(entry) = entries.iter().find(|entry| entry.name == key.name) else {
                let Wording { expectation, .. } = key.kind.wording();
                let missing = Missing { name: key.name, meaning: key.meaning, expectation };
                return Err(missing_error(input.file, missing, &headers, &entries));
            };
            values.push(resolve(key, entry)?);
        }
        assert_eq!(values.len(), keys_single(schema).count(), "every single key has a value");
        assert!(
            keys_single(schema).zip(&values).all(|(key, value)| key.kind.range_holds(value)),
            "every value must lie in its key's range",
        );
        let outputs = match own_kinds {
            Some(own) => outputs_read(own, input.file, &headers, &entries)?,
            None => Box::default(),
        };
        assert_eq!(outputs.is_empty(), !patterned, "a schema with the pattern has an output");
        Ok(Self { schema, values: values.into_boxed_slice(), outputs })
    }

    /// The outputs, sorted by name: at least one when the schema lists [`OUTPUT_PATTERN`], and
    /// none otherwise.
    #[must_use]
    pub fn outputs(&self) -> &[OutputTable] {
        let names = self.outputs.iter().map(|output| &output.name);
        assert!(names.is_sorted_by(|before, after| before < after), "sorted, each name once");
        let patterned = own_kinds_of(self.schema).is_some();
        assert_eq!(patterned, !self.outputs.is_empty(), "Config::parse asks for an output");
        &self.outputs
    }

    /// The keys that define the problem ([`Key::defines_problem`]), in the schema's order, each
    /// with its value: what `[problem.parameters]` of an output's index records.
    #[must_use]
    pub fn problem_parameters(&self) -> Box<[Parameter]> {
        assert_eq!(self.values.len(), keys_single(self.schema).count(), "a value for each key");
        let parameters: Box<[Parameter]> = keys_single(self.schema)
            .zip(&self.values)
            .filter(|(key, _)| key.defines_problem)
            .map(|(key, value)| Parameter { name: key.name.into(), value: value.clone() })
            .collect();
        let marked = self.schema.iter().filter(|key| key.defines_problem).count();
        assert_eq!(parameters.len(), marked, "every marked key is a single key, with a value");
        parameters
    }

    /// The value of the string key `name`.
    #[must_use]
    pub fn text(&self, name: &str) -> &str {
        let (kind, value) = self.lookup(name);
        assert_eq!(kind, Kind::Text, "`{name}` must be a string key of the schema");
        let Value::Text(text) = value else {
            panic!("`{name}` must hold a string: Config::parse checked its type");
        };
        assert!(
            toml::text_holds(text),
            "`{name}` holds no control character but tab and line break"
        );
        text
    }

    /// The value of the integer key `name`.
    #[must_use]
    pub fn integer(&self, name: &str) -> i64 {
        let (kind, value) = self.lookup(name);
        assert_eq!(kind, Kind::Integer, "`{name}` must be an integer key of the schema");
        let Value::Integer(integer) = *value else {
            panic!("`{name}` must hold an integer: Config::parse checked its type");
        };
        integer
    }

    /// The value of the float key `name`: a [`Kind::Float`], [`Kind::Courant`] or
    /// [`Kind::Speed`], within its range.
    #[must_use]
    pub fn float(&self, name: &str) -> f64 {
        let (kind, value) = self.lookup(name);
        assert!(
            matches!(kind, Kind::Float | Kind::Courant | Kind::Speed),
            "`{name}` must be a float key of the schema, not {kind:?}",
        );
        assert!(
            kind.range_holds(value),
            "`{name}` must lie in its range: Config::parse checked it"
        );
        let Value::Float(float) = *value else {
            panic!("`{name}` must hold a float: Config::parse checked its type");
        };
        float
    }

    /// The value of the boolean key `name`.
    #[must_use]
    pub fn boolean(&self, name: &str) -> bool {
        let (kind, value) = self.lookup(name);
        assert_eq!(kind, Kind::Boolean, "`{name}` must be a boolean key of the schema");
        let Value::Boolean(boolean) = *value else {
            panic!("`{name}` must hold a boolean: Config::parse checked its type");
        };
        boolean
    }

    /// The value of the cell-count key `name`, at least one.
    #[must_use]
    pub fn cells(&self, name: &str) -> CellCount {
        let (kind, value) = self.lookup(name);
        assert_eq!(kind, Kind::Cells, "`{name}` must be a cell-count key of the schema");
        let Value::Integer(integer) = *value else {
            panic!("`{name}` must hold an integer: Config::parse checked its type");
        };
        let cells =
            u32::try_from(integer).expect("a cell count fits in u32: Config::parse checked");
        assert!(cells > 0, "`{name}` must be at least one cell: Config::parse checked it");
        CellCount::new(cells)
    }

    /// Writes the configuration in nami's subset of TOML, for an output's `configuration.toml`.
    ///
    /// Tables and keys are sorted by name, so the text depends only on the values, and every
    /// float is written with the fewest digits that read back to the same bits.
    #[must_use]
    pub fn to_toml(&self) -> String {
        assert_eq!(self.values.len(), keys_single(self.schema).count(), "a value for each key");
        let mut lines: Vec<(String, &str, Value)> = keys_single(self.schema)
            .zip(&self.values)
            .map(|(key, value)| {
                let (table, leaf) = toml::name_split(key.name);
                (table.to_owned(), leaf, value.clone())
            })
            .collect();
        for output in &self.outputs {
            let table = format!("{OUTPUT_TABLE}.{}", output.name);
            let (leaf, interval) = output.kind.interval();
            lines.push((table.clone(), OUTPUT_KIND, Value::Text(output.kind.name().into())));
            if let OutputKind::Reduction(reduction) = &output.kind {
                let settings = reduction.declaration.keys.iter().zip(&reduction.settings);
                lines.extend(settings.map(|(key, value)| (table.clone(), key.name, value.clone())));
            }
            lines.push((table, leaf, interval));
        }
        lines.sort_by(|left, right| (&left.0, left.1).cmp(&(&right.0, right.1)));
        let mut text = String::new();
        let mut table_current = String::new();
        for (table, leaf, value) in lines {
            // A blank line separates each table from what precedes it.
            let separator = if text.is_empty() { "" } else { "\n" };
            if table != table_current {
                assert!(!table.is_empty(), "the keys outside any table must sort first");
                writeln!(text, "{separator}[{table}]").expect("writing to a String cannot fail");
                table_current = table;
            }
            writeln!(text, "{leaf} = {value}").expect("writing to a String cannot fail");
        }
        assert!(text.ends_with('\n'), "a schema has a key, so the text has a line");
        text
    }

    /// The kind and value of the key `name`, which must be in the schema.
    fn lookup(&self, name: &str) -> (Kind, &Value) {
        assert_eq!(self.values.len(), keys_single(self.schema).count(), "a value for each key");
        let found = keys_single(self.schema).zip(&self.values).find(|(key, _)| key.name == name);
        let (key, value) = found.expect("the key must be in the schema: a programmer error");
        assert!(key.kind.type_holds(value), "`{name}` must hold its kind's type");
        (key.kind, value)
    }
}

impl OutputKind {
    /// The kind's name: one of [`OUTPUT_KINDS`] or of the problem's own.
    #[must_use]
    pub fn name(&self) -> &'static str {
        let name = match self {
            Self::Checkpoint { .. } => KIND_CHECKPOINT,
            Self::Scalars { .. } => KIND_SCALARS,
            Self::Reduction(reduction) => reduction.declaration.name,
        };
        assert!(output_name_holds(name), "a kind is named by the outputs' rule: {name}");
        assert!(toml::bare_key_holds(name), "a kind's name is a bare word: {name}");
        name
    }

    /// The key of the kind's interval and the interval's value.
    fn interval(&self) -> (&'static str, Value) {
        let (key, value) = match *self {
            Self::Checkpoint { time_interval }
            | Self::Reduction(Reduction { time_interval, .. }) => {
                (TIME_INTERVAL, Value::Float(time_interval))
            }
            Self::Scalars { step_interval } => (STEP_INTERVAL, Value::Integer(step_interval)),
        };
        assert_eq!(key, interval_of(self.name()).0, "the kind takes this interval");
        assert!(interval_of(self.name()).1.type_holds(&value), "the interval has its type");
        (key, value)
    }
}

impl Reduction {
    /// The value of the key `name`, which the kind declares, of the type it declares.
    #[must_use]
    pub fn setting(&self, name: &str) -> &Value {
        let Self { declaration, settings, .. } = self;
        assert_eq!(declaration.keys.len(), settings.len(), "a value for each declared key");
        let mut values = declaration.keys.iter().zip(settings);
        let found = values.find(|(key, _)| key.name == name);
        let (key, value) = found.expect("the kind declares the key: a programmer error");
        assert!(key.value.kind().type_holds(value), "`{name}` holds its declared type");
        value
    }

    /// The value of the key `name`, which the kind declares as a string.
    #[must_use]
    pub fn text(&self, name: &str) -> &str {
        let Value::Text(text) = self.setting(name) else {
            panic!("the kind `{}` declares `{name}` as a string", self.declaration.name);
        };
        assert!(toml::text_holds(text), "`{name}` holds a string that the parser reads");
        text
    }
}

impl OutputValue {
    /// The kind of a schema's key that takes any value of this type.
    fn kind(self) -> Kind {
        let kind = match self {
            Self::Text => Kind::Text,
            Self::Integer => Kind::Integer,
            Self::Float => Kind::Float,
            Self::Boolean => Kind::Boolean,
        };
        assert!(kind.wording().expectation.starts_with('a'), "a missing key's error can name it");
        kind
    }
}

impl Kind {
    /// Whether `value` has this kind's TOML type.
    fn type_holds(self, value: &Value) -> bool {
        match self {
            Self::Text => matches!(value, Value::Text(_)),
            Self::Integer | Self::Cells => matches!(value, Value::Integer(_)),
            Self::Float | Self::Courant | Self::Speed => matches!(value, Value::Float(_)),
            Self::Boolean => matches!(value, Value::Boolean(_)),
            Self::Output(_) => unreachable!("the pattern of the outputs has no single value"),
        }
    }

    /// Whether `value`, of this kind's type, lies in this kind's range.
    fn range_holds(self, value: &Value) -> bool {
        assert!(self.type_holds(value), "the range of a value of another type is not defined");
        let holds = match (self, value) {
            (Self::Float, &Value::Float(float)) => float.is_finite(),
            // Upwind with forward Euler is stable and monotone for ν ≤ 1 (LeVeque, Finite Volume
            // Methods for Hyperbolic Problems, §4.4; the M0 plan, Discretisation).
            (Self::Courant, &Value::Float(courant)) => courant > 0.0 && courant <= 1.0,
            (Self::Speed, &Value::Float(speed)) => speed.is_finite() && speed.abs() > 0.0,
            (Self::Cells, &Value::Integer(cells)) => {
                u32::try_from(cells).is_ok_and(|count| count > 0)
            }
            (Self::Text | Self::Integer | Self::Boolean, _) => true,
            (Self::Float | Self::Courant | Self::Speed | Self::Cells | Self::Output(_), _) => {
                unreachable!("type_holds checked the type")
            }
        };
        if let (true, &Value::Float(float)) = (holds, value) {
            assert!(float.is_finite(), "the range of every float kind holds only finite floats");
        }
        holds
    }

    /// What a value of this kind must be, in words, and how to write one, as errors print them.
    fn wording(self) -> Wording {
        let (expectation, fix) = match self {
            Self::Text => ("a string", "write a string in double quotes, as in `\"name\"`"),
            Self::Integer => {
                ("an integer", "write a whole number without a decimal point, as in `10`")
            }
            Self::Float => {
                ("a finite float", "write a finite float with a decimal point, as in `0.5`")
            }
            Self::Boolean => ("a boolean", "write `true` or `false`"),
            Self::Courant => (
                "a float in (0, 1]",
                "write a Courant number ν with 0 < ν ≤ 1, with a decimal point",
            ),
            Self::Speed => (
                "a finite float that is not zero",
                "write a finite speed that is not zero, with a decimal point",
            ),
            Self::Cells => (
                "an integer from 1 to 4294967295",
                "write a whole number of cells from 1 to 4294967295",
            ),
            Self::Output(_) => unreachable!("the pattern of the outputs has no single value"),
        };
        // The errors print "is not {expectation}", "but must be {expectation}" and
        // "add `key = ` and {expectation}".
        assert!(expectation.starts_with('a'), "an expectation is a noun phrase with an article");
        assert!(fix.starts_with("write "), "a fix is an instruction to the user");
        Wording { expectation, fix }
    }
}

/// How errors describe a [`Kind`].
#[derive(Clone, Copy, Debug)]
struct Wording {
    /// What a value of the kind must be, as in "a float in (0, 1]".
    expectation: &'static str,
    /// How to write one, as in "write `true` or `false`".
    fix: &'static str,
}

impl fmt::Display for Place<'_> {
    /// Writes the place as `file:line`, `file` or `--set key=value`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Line { line, .. } = *self {
            assert!(line >= 1, "lines count from one");
            assert!(line <= LINES_MAX, "the parser stops at the line limit");
        }
        match *self {
            Self::File { file } => write!(f, "{}", echo(file)),
            Self::Line { file, line } => write!(f, "{}:{line}", echo(file)),
            Self::Set { text } => write!(f, "--set {}", echo(text)),
        }
    }
}

impl ConfigError {
    /// An error for `reason` whose message is `place: problem: fix`.
    fn new(reason: Reason, place: Place<'_>, problem: &str, fix: Fix<'_>) -> Self {
        assert!(!problem.is_empty(), "an error says what is wrong");
        assert!(!fix.0.is_empty(), "an error names the fix (ADR-0041)");
        let message = format!("{place}: {problem}: {}", fix.0);
        assert!(!message.contains('\n'), "an error is one line (ADR-0041)");
        Self { reason, message: message.into_boxed_str() }
    }
}

impl fmt::Display for ConfigError {
    /// Writes the one-line message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ConfigError {}

/// The keys of `schema` that have one value each: all but the pattern of the outputs.
fn keys_single(schema: &'static [Key]) -> impl Iterator<Item = &'static Key> {
    assert!(!schema.is_empty(), "a schema lists at least one key");
    schema.iter().filter(|key| !matches!(key.kind, Kind::Output(_)))
}

/// The kinds that the problem of `schema` adds to [`OUTPUT_KINDS`], or `None` when `schema` has no
/// pattern of the outputs.
fn own_kinds_of(schema: &[Key]) -> Option<&'static [Declaration]> {
    assert!(!schema.is_empty(), "a schema lists at least one key");
    schema.iter().find_map(|key| match key.kind {
        Kind::Output(own) => Some(own),
        Kind::Text
        | Kind::Integer
        | Kind::Float
        | Kind::Boolean
        | Kind::Courant
        | Kind::Speed
        | Kind::Cells => None,
    })
}

/// The output that `name`, the dotted name of a table or a key, belongs to, and what follows
/// the output's name: `output.restart.kind` gives `restart` and `kind`, and `output.restart`
/// gives `restart` alone. `None` for the name of anything else, and for a longer one.
fn output_of(name: &str) -> Option<(&str, Option<&str>)> {
    assert!(!name.is_empty(), "a table and a key have a name");
    let mut segments = name.split('.');
    let found = (segments.next(), segments.next(), segments.next(), segments.next());
    let (Some(OUTPUT_TABLE), Some(output), leaf, None) = found else {
        return None;
    };
    assert!(toml::bare_key_holds(output), "the parser reads bare words joined by dots: {name}");
    Some((output, leaf))
}

/// The key of the interval that an output of `kind` takes, and the interval's kind: steps for
/// [`KIND_SCALARS`], simulation time for every other.
fn interval_of(kind: &str) -> (&'static str, Kind) {
    assert!(output_name_holds(kind), "a kind is named by the outputs' rule: {kind}");
    let interval = if kind == KIND_SCALARS {
        (STEP_INTERVAL, Kind::Integer)
    } else {
        (TIME_INTERVAL, Kind::Float)
    };
    assert!(toml::bare_key_holds(interval.0), "the interval's key is a bare word");
    interval
}

/// Reads the outputs that `entries` and `headers`, of the file `file`, define: one per name, in
/// the order of their names, each of one of nami's kinds or of `own`, the problem's.
fn outputs_read(
    own: &'static [Declaration],
    file: &str,
    headers: &[Header],
    entries: &[Entry<'_>],
) -> Result<Box<[OutputTable]>, ConfigError> {
    let headed = headers.iter().filter_map(|header| {
        let place = Place::Line { file, line: header.line };
        output_of(&header.table).map(|(name, _)| (name, place))
    });
    let keyed = entries
        .iter()
        .filter_map(|entry| output_of(&entry.name).map(|(name, _)| (name, entry.place)));
    let mut names: Vec<&str> = Vec::new();
    for (name, place) in headed.chain(keyed) {
        output_name_check(name, place)?;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        let problem = "the run has no output, a table `[output.<name>]`";
        let fix = "add a table such as `[output.restart]` at the end of the file, with \
                   `kind = \"checkpoint\"` and a `time_interval`";
        return Err(ConfigError::new(Reason::Missing, Place::File { file }, problem, Fix(fix)));
    }
    names.sort_unstable();
    let outputs: Result<Box<[OutputTable]>, ConfigError> = names
        .iter()
        .map(|name| output_read(own, OutputText { file, name, headers, entries }))
        .collect();
    if let Ok(read) = &outputs {
        assert_eq!(read.len(), names.len(), "one output per name");
    }
    outputs
}

/// Refuses the name `name` of an output, written at `place`, that is not lowercase letters,
/// digits and `_` starting with a letter (ADR-20261217-0001, point 1), or that is longer than
/// [`OUTPUT_TABLE_NAME_BYTES_MAX`].
fn output_name_check(name: &str, place: Place<'_>) -> Result<(), ConfigError> {
    assert!(!name.is_empty(), "the parser refuses an empty name");
    if !output_name_holds(name) {
        let problem = format!("`{name}` is not a name for an output");
        let fix = "name it with lowercase letters, digits and `_`, starting with a letter, as in \
                   `[output.restart]`";
        return Err(ConfigError::new(Reason::Unknown, place, &problem, Fix(fix)));
    }
    let limit = usize::try_from(OUTPUT_TABLE_NAME_BYTES_MAX).expect("a u32 fits in usize");
    if name.len() > limit {
        let problem = format!("the output's name `{name}` is {} bytes long", name.len());
        let fix = format!("choose a name of at most {limit} bytes, which keeps its paths short");
        return Err(ConfigError::new(Reason::Unknown, place, &problem, Fix(&fix)));
    }
    assert!(toml::bare_key_holds(name), "an output's name is a bare word");
    Ok(())
}

/// The table of one output in the text, for [`output_read`].
#[derive(Clone, Copy, Debug)]
struct OutputText<'text, 'input> {
    /// The file's name.
    file: &'text str,
    /// The output's name.
    name: &'text str,
    /// The headers of the file.
    headers: &'text [Header],
    /// The entries of the file and of the `--set`s.
    entries: &'text [Entry<'input>],
}

/// What the error for a key of an output without a value says of the key.
#[derive(Clone, Copy, Debug)]
struct Absent<'text> {
    /// What its value means.
    meaning: &'text str,
    /// What its value must be, as in "a string".
    expectation: &'text str,
}

impl<'text, 'input> OutputText<'text, 'input> {
    /// The value of the output's key `leaf`, of `kind`, and the entry that holds it, or the error
    /// for a missing key, which says `absent` of it.
    fn value(
        self,
        leaf: &str,
        kind: Kind,
        absent: Absent<'_>,
    ) -> Result<(Value, &'text Entry<'input>), ConfigError> {
        let Self { file, name, headers, entries } = self;
        let key = format!("{OUTPUT_TABLE}.{name}.{leaf}");
        assert!(toml::bare_key_holds(leaf), "an output's key is one bare word: {leaf}");
        let Some(entry) = entries.iter().find(|entry| entry.name == key) else {
            let Absent { meaning, expectation } = absent;
            let missing = Missing { name: &key, meaning, expectation };
            return Err(missing_error(file, missing, headers, entries));
        };
        let value = value_resolve(&key, kind, entry)?;
        assert!(kind.type_holds(&value), "value_resolve checked the type");
        Ok((value, entry))
    }

    /// The first key of the output's table that is not one of `allowed`.
    fn other_key(self, allowed: &[&str]) -> Option<&'text Entry<'input>> {
        assert!(allowed.contains(&OUTPUT_KIND), "every output has a kind");
        assert!(output_name_holds(self.name), "output_name_check accepted it: {}", self.name);
        self.entries.iter().find(|entry| {
            let leaf = output_of(&entry.name).filter(|(output, _)| *output == self.name);
            leaf.is_some_and(|(_, key)| key.is_some_and(|key_name| !allowed.contains(&key_name)))
        })
    }
}

/// Reads an output from its table: its kind, one of nami's or of `own`, then the interval that the
/// kind takes and the keys that the kind declares, and no other key.
fn output_read(
    own: &'static [Declaration],
    text: OutputText<'_, '_>,
) -> Result<OutputTable, ConfigError> {
    let name = text.name;
    assert!(output_name_holds(name), "output_name_check accepted the name: {name}");
    let table = format!("{OUTPUT_TABLE}.{name}");
    let own_names = own.iter().map(|declaration| declaration.name);
    let names: Vec<&str> = OUTPUT_KINDS.into_iter().chain(own_names).collect();
    let kinds = alternatives(&names);
    let absent = Absent { meaning: "the output's kind", expectation: &kinds };
    let (chosen, kind_entry) = text.value(OUTPUT_KIND, Kind::Text, absent)?;
    let Value::Text(kind) = chosen else { panic!("value_resolve checked the kind's type") };
    if !names.contains(&&*kind) {
        let problem = format!("`{table}.{OUTPUT_KIND}` = {kind:?} is not a kind of output");
        let fix = format!("set it to {kinds}");
        let place = kind_entry.place;
        return Err(ConfigError::new(Reason::OutOfRange, place, &problem, Fix(&fix)));
    }
    let mut declarations = own.iter().copied().chain([cast::DECLARATION]);
    let declaration = declarations.find(|declared| declared.name == &*kind);
    let (interval_key, interval_kind) = interval_of(&kind);
    let mut allowed = vec![OUTPUT_KIND, interval_key];
    allowed.extend(declaration.iter().flat_map(|declared| declared.keys).map(|key| key.name));
    if let Some(other) = text.other_key(&allowed) {
        let problem = format!("`{}` is not a key of a `{kind}` output", other.name);
        let fix = format!("remove it; the keys of `[{table}]` are {}", listed(&allowed));
        return Err(ConfigError::new(Reason::Unknown, other.place, &problem, Fix(&fix)));
    }
    let Wording { expectation, .. } = interval_kind.wording();
    let meaning = format!("the interval of a `{kind}` output");
    let absent_interval = Absent { meaning: &meaning, expectation };
    let (interval, _) = text.value(interval_key, interval_kind, absent_interval)?;
    let output_kind = match (interval, declaration) {
        (Value::Float(time_interval), None) => OutputKind::Checkpoint { time_interval },
        (Value::Integer(step_interval), None) => OutputKind::Scalars { step_interval },
        (Value::Float(time_interval), Some(declared)) => {
            let settings = settings_read(declared, text)?;
            OutputKind::Reduction(Reduction { declaration: declared, time_interval, settings })
        }
        (Value::Text(_) | Value::Boolean(_) | Value::Integer(_), _) => {
            panic!("value_resolve checked the interval's type")
        }
    };
    assert_eq!(output_kind.name(), &*kind, "the output has the kind that its table names");
    Ok(OutputTable { name: name.into(), kind: output_kind })
}

/// Reads the value of each key that `declaration` declares from the output's table `text`.
fn settings_read(
    declaration: Declaration,
    text: OutputText<'_, '_>,
) -> Result<Box<[Value]>, ConfigError> {
    let Declaration { name, keys } = declaration;
    assert_eq!(interval_of(name).0, TIME_INTERVAL, "a declared kind takes a time interval");
    let read = |key: &OutputKey| {
        let kind = key.value.kind();
        let Wording { expectation, .. } = kind.wording();
        text.value(key.name, kind, Absent { meaning: key.meaning, expectation })
    };
    let settings: Result<Box<[Value]>, ConfigError> =
        keys.iter().map(|key| read(key).map(|(value, _)| value)).collect();
    if let Ok(values) = &settings {
        assert_eq!(values.len(), keys.len(), "a value for each key of the kind `{name}`");
    }
    settings
}

/// `names`, each in backticks, as a list: `` `a` ``, `` `a` and `b` ``, `` `a`, `b` and `c` ``.
fn listed(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    assert!(names.iter().all(|name| !name.is_empty()), "every key has a name");
    let (last, rest) = quoted.split_last().expect("there is at least one name");
    let text =
        if rest.is_empty() { last.clone() } else { format!("{} and {last}", rest.join(", ")) };
    assert!(!text.contains('\n'), "the names are shown on one line");
    text
}

/// `values`, each quoted, as alternatives: `"a"`, `"a" or "b"`, `"a", "b" or "c"`.
pub(crate) fn alternatives(values: &[&str]) -> String {
    assert!(!values.is_empty(), "there is at least one alternative");
    let quoted: Vec<String> = values.iter().map(|value| format!("{value:?}")).collect();
    let (last, rest) = quoted.split_last().expect("there is at least one alternative");
    let text =
        if rest.is_empty() { last.clone() } else { format!("{} or {last}", rest.join(", ")) };
    assert!(!text.contains('\n'), "the alternatives are shown on one line");
    text
}

/// Asserts that a schema lists at least one key, with well-formed, distinct names, none of
/// which names a table that holds another. The name of the one key of kind [`Kind::Output`] is
/// [`OUTPUT_PATTERN`], and no other key lies in the table `output` beside it.
fn schema_assert(schema: &[Key]) {
    assert!(!schema.is_empty(), "a schema lists at least one key");
    for (position, key) in schema.iter().enumerate() {
        let pattern = matches!(key.kind, Kind::Output(_));
        assert!(
            if pattern {
                key.name == OUTPUT_PATTERN
            } else {
                key.name.split('.').all(toml::bare_key_holds)
            },
            "schema key `{}` must be bare words joined by dots",
            key.name,
        );
        assert!(!pattern || !key.defines_problem, "an output does not define the problem");
        assert!(
            !pattern
                || schema.iter().filter(|other| Table(OUTPUT_TABLE).holds(other.name)).count() == 1,
            "the outputs' tables are the only keys of the table `{OUTPUT_TABLE}`",
        );
        assert!(!key.meaning.is_empty(), "schema key `{}` must say what it means", key.name);
        for other in schema.iter().skip(position + 1) {
            assert_ne!(key.name, other.name, "a schema lists each key once");
            assert!(!Table(key.name).holds(other.name), "`{}` cannot be a table", key.name);
            assert!(!Table(other.name).holds(key.name), "`{}` cannot be a table", other.name);
        }
    }
    if let Some(own) = own_kinds_of(schema) {
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        own_kinds_assert(own);
    }
}

/// Asserts that the kinds of output that a problem declares have names of their own, each once,
/// and that the keys of each are bare words, each once, none of them a key that every output has.
fn own_kinds_assert(own: &[Declaration]) {
    for (position, Declaration { name, keys }) in own.iter().enumerate() {
        assert!(output_name_holds(name), "a kind is named by the outputs' rule: `{name}`");
        assert!(!OUTPUT_KINDS.contains(name), "nami has the kind `{name}` already");
        let once = own.iter().skip(position + 1).all(|other| other.name != *name);
        assert!(once, "a problem declares the kind `{name}` once");
        for (place, key) in keys.iter().enumerate() {
            assert!(toml::bare_key_holds(key.name), "`{}` is not one bare word", key.name);
            // #[gamma::skip(collection.reverse_array, reason = "contains ignores the order")]
            let taken = [OUTPUT_KIND, TIME_INTERVAL, STEP_INTERVAL].contains(&key.name);
            assert!(!taken, "`{}` is not the kind's to declare: nami reads it", key.name);
            assert!(!key.meaning.is_empty(), "the key `{}` must say what it means", key.name);
            let single = keys.iter().skip(place + 1).all(|other| other.name != key.name);
            assert!(single, "the kind `{name}` declares `{}` once", key.name);
        }
    }
}

/// Reads the file's lines into entries and table headers with [`toml::parse`], which refuses
/// text outside the subset and duplicates.
fn parse_file(input: Input<'_>) -> Result<(Vec<Entry<'_>>, Box<[Header]>), ConfigError> {
    let file = input.file;
    let source = toml::Source { file, text: input.text };
    let document = toml::parse(source).map_err(|error| {
        let place = error.line.map_or(Place::File { file }, |line| Place::Line { file, line });
        toml_error(&error, place)
    })?;
    let entries: Vec<Entry<'_>> = document
        .entries
        .into_iter()
        .map(|entry| Entry {
            name: entry.name,
            value: entry.value,
            place: Place::Line { file, line: entry.line },
            table: entry.table,
        })
        .collect();
    assert!(names_unique(&entries), "the parser refuses a key written twice");
    let headers = document.headers;
    assert!(
        headers.iter().all(|header| !header.table.is_empty() && header.line >= 1),
        "every header names its table and lies on a line of the file",
    );
    Ok((entries, headers))
}

/// The error for text that [`toml`] refuses, at `place`: the file, the line the parser names,
/// or the `--set` it read.
fn toml_error(error: &toml::Error, place: Place<'_>) -> ConfigError {
    let reason = match error.kind {
        toml::ErrorKind::Syntax => Reason::Syntax,
        toml::ErrorKind::Duplicate => Reason::Duplicate,
    };
    if let Place::Line { line, .. } = place {
        assert_eq!(error.line, Some(line), "a line of the file is the parser's line");
    }
    ConfigError::new(reason, place, &error.problem, Fix(error.fix))
}

/// Whether no two entries share a name.
fn names_unique(entries: &[Entry<'_>]) -> bool {
    let mut names = entries.iter().enumerate();
    names.all(|(position, entry)| {
        entries.iter().skip(position + 1).all(|other| other.name != entry.name)
    })
}

/// Applies one `--set key=value`: it replaces the file's value or supplies a missing one.
fn override_apply<'input>(
    entries: &mut Vec<Entry<'input>>,
    text: &'input str,
) -> Result<(), ConfigError> {
    assert!(names_unique(entries), "parse_file and earlier overrides keep the names unique");
    let place = Place::Set { text };
    let Some((key_text, value_text)) = text.split_once('=') else {
        let fix = "write `--set key=value`, as in `--set time.end=0.5`";
        return Err(ConfigError::new(Reason::Syntax, place, "an override has no `=`", Fix(fix)));
    };
    let name = toml::parse_key(key_text).map_err(|error| toml_error(&error, place))?;
    let (value, rest) = toml::parse_value(value_text).map_err(|error| toml_error(&error, place))?;
    if !rest.trim_matches(BLANKS).is_empty() {
        let problem = format!("`{}` follows the value", echo(rest));
        let fix = "give one value per `--set`, and quote a string that holds spaces";
        return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
    }
    match entries.iter_mut().find(|entry| entry.name == name) {
        Some(entry) => {
            if let Place::Set { .. } = entry.place {
                let problem = format!("`{name}` is set twice, also by {}", entry.place);
                return Err(ConfigError::new(
                    Reason::Duplicate,
                    place,
                    &problem,
                    Fix("remove one of the two"),
                ));
            }
            entry.value = value;
            entry.place = place;
            entry.table.clear();
        }
        None => entries.push(Entry { name, value, place, table: String::new() }),
    }
    assert!(entries.iter().any(|entry| entry.place.is_set_by(text)), "the override is applied");
    assert!(names_unique(entries), "an override replaces the entry of its key");
    Ok(())
}

impl Place<'_> {
    /// Whether this is the place of the override `text`.
    fn is_set_by(self, text: &str) -> bool {
        matches!(self, Place::Set { text: set_text } if set_text == text)
    }
}

/// Checks the entry's value against its key's kind, and returns it.
fn resolve(key: &Key, entry: &Entry<'_>) -> Result<Value, ConfigError> {
    assert!(!matches!(key.kind, Kind::Output(_)), "the outputs' pattern has no single value");
    assert!(!key.meaning.is_empty(), "schema_assert checked the meaning");
    value_resolve(key.name, key.kind, entry)
}

/// Checks the value of `entry`, of the key `name`, against `kind`, and returns it.
fn value_resolve(name: &str, kind: Kind, entry: &Entry<'_>) -> Result<Value, ConfigError> {
    assert_eq!(name, entry.name, "an entry is resolved against its own key");
    // `toml::parse_value` reads `inf` and `-inf`; any other float it gives is finite.
    if let Value::Float(float) = entry.value
        && !float.is_infinite()
    {
        assert!(float.is_finite(), "the parser refuses NaN (ADR-0005)");
    }
    let Wording { expectation, fix } = kind.wording();
    if !kind.type_holds(&entry.value) {
        let found = entry.value.description();
        let problem = format!("`{name}` is {found}, but must be {expectation}");
        return Err(ConfigError::new(Reason::WrongType, entry.place, &problem, Fix(fix)));
    }
    if !kind.range_holds(&entry.value) {
        let problem = format!("`{name}` = {} is not {expectation}", entry.value);
        return Err(ConfigError::new(Reason::OutOfRange, entry.place, &problem, Fix(fix)));
    }
    Ok(entry.value.clone())
}

/// The error for a header whose table holds no key of the schema.
fn unknown_table_error(file: &str, header: &Header, schema: &[Key]) -> ConfigError {
    assert!(!schema.iter().any(|key| Table(&header.table).holds(key.name)), "the table is unknown");
    let names: Vec<&str> = schema.iter().map(|key| key.name).collect();
    let problem = format!("table `[{}]` holds no key of this problem", header.table);
    let fix = format!("remove it or correct its name; the keys are `{}`", names.join("`, `"));
    assert!(!names.is_empty(), "schema_assert checked that the schema has a key");
    let place = Place::Line { file, line: header.line };
    ConfigError::new(Reason::Unknown, place, &problem, Fix(&fix))
}

/// The error for an entry whose key the schema does not list.
fn unknown_error(entry: &Entry<'_>, schema: &[Key]) -> ConfigError {
    assert!(!schema.iter().any(|key| key.name == entry.name), "the key is unknown");
    let names: Vec<&str> = schema.iter().map(|key| key.name).collect();
    assert!(!names.is_empty(), "schema_assert checked that the schema has a key");
    let problem = format!("`{}` is not a key of this problem", entry.name);
    let fix = format!("remove it or correct its name; the keys are `{}`", names.join("`, `"));
    ConfigError::new(Reason::Unknown, entry.place, &problem, Fix(&fix))
}

/// A key that has no value, for [`missing_error`].
#[derive(Clone, Copy, Debug)]
struct Missing<'text> {
    /// The key's dotted name.
    name: &'text str,
    /// What its value means.
    meaning: &'text str,
    /// What its value must be, as in "a string".
    expectation: &'text str,
}

/// The error for a key that has no value. It names the line to add and where, checked with the
/// table rules that `toml::parse` applies to headers (not its line limit, nor its rule that no key
/// lies below another, which `schema_assert` ensures): below the header of the innermost
/// table that holds the key, or else before the first header; when that line would define a table
/// that a header defines too, a header for the key's own table at the end of the file; and when
/// neither is valid, only the line.
fn missing_error(
    file: &str,
    missing: Missing<'_>,
    headers: &[Header],
    entries: &[Entry<'_>],
) -> ConfigError {
    let Missing { name, meaning, expectation } = missing;
    assert!(!entries.iter().any(|entry| entry.name == name), "the key has no entry");
    let innermost = headers
        .iter()
        .filter(|header| Table(&header.table).holds(name))
        .max_by_key(|header| header.table.len());
    let outer = Table(innermost.map_or("", |header| header.table.as_str()));
    let line_outer = innermost.map_or(0, |header| header.line);
    // The headers above the line come before it in the file, and the others after it.
    let line_valid = headers.iter().all(|header| {
        let table = Table(&header.table);
        // The innermost header itself, on `line_outer`, passes both checks: a key below it
        // defines only tables inside its own.
        // #[gamma::skip(relational.le_to_lt, reason = "that header passes both checks")]
        if header.line <= line_outer {
            !table.reopened_by(name, outer)
        } else {
            !table.defined_by(name, outer)
        }
    });
    let (table, leaf) = toml::name_split(name);
    let header_valid = !table.is_empty()
        && !entries.iter().any(|entry| Table(table).defined_by(&entry.name, Table(&entry.table)));
    let relative = toml::table_relative(outer, name);
    let (place, fix) = match innermost {
        Some(header) if line_valid => {
            let fix = format!("add `{relative} = ` and {expectation} below this header");
            (Place::Line { file, line: header.line }, fix)
        }
        // Without a header that holds the key, only one that names the key or a table inside it
        // would make the line invalid, and no schema has a key there.
        // #[gamma::skip(match_guard.always_true, reason = "the line is always valid here")]
        None if line_valid => {
            let fix =
                format!("add `{relative} = ` and {expectation} before the first table header");
            (Place::File { file }, fix)
        }
        _ if header_valid => {
            let fix = format!(
                "add a `[{table}]` header at the end of the file with `{leaf} = ` and {expectation}"
            );
            (Place::File { file }, fix)
        }
        _ => {
            let fix = format!("add `{name} = ` and {expectation} where TOML allows it");
            (Place::File { file }, fix)
        }
    };
    let problem = format!("`{name}` ({meaning}) is missing");
    assert!(!meaning.is_empty(), "schema_assert checked the meaning");
    assert!(fix.contains(leaf), "the fix names the key to add");
    ConfigError::new(Reason::Missing, place, &problem, Fix(&fix))
}

#[cfg(test)]
mod tests {
    use ndf::index::Parameter;
    use ndf::toml::Value;

    use super::{
        Config, ConfigError, Declaration, Entry, Input, Key, Kind, OUTPUT_PATTERN, OutputKey,
        OutputKind, OutputTable, OutputValue, Place, Reason, alternatives, echo, listed,
        names_unique,
    };
    use crate::time_loop::OUTPUT_NAME_BYTES_MAX;

    /// A problem's schema with a key of every kind.
    const SCHEMA: &[Key] = &[
        Key { name: "name", kind: Kind::Text, meaning: "the run's name", defines_problem: false },
        Key {
            name: "mesh.axis",
            kind: Kind::Text,
            meaning: "the axis of the block",
            defines_problem: false,
        },
        Key {
            name: "mesh.cells",
            kind: Kind::Cells,
            meaning: "cells along the axis",
            defines_problem: false,
        },
        Key {
            name: "advection.speed",
            kind: Kind::Speed,
            meaning: "the advection speed a",
            defines_problem: true,
        },
        Key {
            name: "time.courant",
            kind: Kind::Courant,
            meaning: "the Courant number ν",
            defines_problem: false,
        },
        Key {
            name: "time.end",
            kind: Kind::Float,
            meaning: "the time the run ends at",
            defines_problem: false,
        },
        Key {
            name: "output.steps",
            kind: Kind::Integer,
            meaning: "steps between outputs",
            defines_problem: false,
        },
        Key {
            name: "output.enabled",
            kind: Kind::Boolean,
            meaning: "whether to write outputs",
            defines_problem: false,
        },
    ];

    /// A schema with keys three and four segments deep, for the innermost header of a missing
    /// key and for tables that a header creates on its way.
    const NESTED: &[Key] = &[
        Key { name: "a.b.c", kind: Kind::Integer, meaning: "a nested key", defines_problem: false },
        Key {
            name: "a.d",
            kind: Kind::Integer,
            meaning: "a key beside it",
            defines_problem: false,
        },
        Key {
            name: "a.b.x.k",
            kind: Kind::Integer,
            meaning: "a deeper key",
            defines_problem: false,
        },
    ];

    /// A schema in which dotted keys create the table of a missing key, for the fix that
    /// names its line.
    const DOTTED: &[Key] = &[
        Key { name: "a.b.c", kind: Kind::Integer, meaning: "a nested key", defines_problem: false },
        Key {
            name: "a.b.y",
            kind: Kind::Integer,
            meaning: "a key beside it",
            defines_problem: false,
        },
        Key {
            name: "a.b.x.k",
            kind: Kind::Integer,
            meaning: "a deeper key",
            defines_problem: false,
        },
        Key {
            name: "a.x.k",
            kind: Kind::Integer,
            meaning: "a key in another table",
            defines_problem: false,
        },
    ];

    /// A configuration that `SCHEMA` accepts. The comments give the line numbers.
    const VALID: &str = concat!(
        "# Advection along x.\n", // 1
        "name = \"pulse\"\n",     // 2
        "\n",                     // 3
        "[mesh]\n",               // 4
        "axis = 'x'\n",           // 5
        "cells = 64 # along x\n", // 6
        "\n",                     // 7
        "[advection]\n",          // 8
        "speed = -1.0\n",         // 9
        "\n",                     // 10
        "[time]\n",               // 11
        "courant = 0.45\n",       // 12
        "end = 2.5e-1\n",         // 13
        "\n",                     // 14
        "[output]\n",             // 15
        "steps = 10\n",           // 16
        "enabled = true\n",       // 17
    );

    fn read(text: &str, overrides: &[&str]) -> Result<Config, ConfigError> {
        Config::parse(Input { file: "run.toml", text, overrides }, SCHEMA)
    }

    fn refused(text: &str, overrides: &[&str], reason: Reason) -> String {
        let error = read(text, overrides).expect_err("the configuration must be refused");
        assert_eq!(error.reason, reason, "{error}");
        assert!(!error.message.contains('\n'), "an error is one line: {error}");
        error.message.into()
    }

    fn replaced(line_old: &str, line_new: &str) -> String {
        assert!(VALID.contains(line_old), "`{line_old}` must be in VALID");
        VALID.replacen(line_old, line_new, 1)
    }

    // Goal: every construct of the subset reads to the value it writes. Method: VALID uses
    // comments, tables, both string forms, integers, floats with a fraction and an exponent and
    // booleans; a second text adds dotted keys, escapes, signs, an exponent alone, CRLF and blanks.
    #[test]
    fn parses_the_toml_subset() {
        let config = read(VALID, &[]).expect("VALID is accepted");
        assert_eq!(config.text("name"), "pulse");
        assert_eq!(config.text("mesh.axis"), "x");
        assert_eq!(config.cells("mesh.cells").value(), 64);
        assert_eq!(config.float("advection.speed").to_bits(), (-1.0_f64).to_bits());
        assert_eq!(config.float("time.courant").to_bits(), 0.45_f64.to_bits());
        assert_eq!(config.float("time.end").to_bits(), 0.25_f64.to_bits());
        assert_eq!(config.integer("output.steps"), 10);
        assert!(config.boolean("output.enabled"));

        let text = concat!(
            "name = \"a \\\"quoted\\\" \\\\ name\\twith\\nescapes\" # comment\r\n",
            "  mesh . axis = 'C:\\path'\r\n",
            "mesh.cells = +4294967295\n",
            "advection.speed = -1E+3\n",
            "[time]\n",
            "\tcourant=1.0\n",
            "end = 1e2\n",
            "[output]  # Tables may end in a comment.\n",
            "steps = -0\n",
            "enabled = false",
        );
        let edges = read(text, &[]).expect("the second text is accepted");
        assert_eq!(edges.text("name"), "a \"quoted\" \\ name\twith\nescapes");
        assert_eq!(edges.text("mesh.axis"), "C:\\path");
        assert_eq!(edges.cells("mesh.cells").value(), u32::MAX);
        assert_eq!(edges.float("advection.speed").to_bits(), (-1000.0_f64).to_bits());
        assert_eq!(edges.float("time.courant").to_bits(), 1.0_f64.to_bits());
        assert_eq!(edges.float("time.end").to_bits(), 100.0_f64.to_bits());
        assert_eq!(edges.integer("output.steps"), 0);
        assert!(!edges.boolean("output.enabled"));
    }

    // Goal: a missing key is reported with its name, its meaning, where to add it and what to
    // write. Method: remove a key below an existing header, a key whose innermost header is
    // its table's parent, a whole table, and a key outside any table.
    #[test]
    fn a_missing_key_names_the_key_and_the_fix() {
        let below_header = refused(&replaced("courant = 0.45\n", ""), &[], Reason::Missing);
        assert_eq!(
            below_header,
            "run.toml:11: `time.courant` (the Courant number ν) is missing: add `courant = ` \
             and a float in (0, 1] below this header",
        );

        let table = refused(&replaced("[advection]\nspeed = -1.0\n", ""), &[], Reason::Missing);
        assert_eq!(
            table,
            "run.toml: `advection.speed` (the advection speed a) is missing: add \
             `advection.speed = ` and a finite float that is not zero before the first table \
             header",
        );

        // The error points at the innermost header that holds the key, and the fix says to add
        // the key below that header.
        let nested =
            |text: &str| Config::parse(Input { file: "run.toml", text, overrides: &[] }, NESTED);
        let inner = nested("# Only a.d.\n[a]\nd = 1\n").expect_err("a.b.c is missing");
        assert_eq!(
            &*inner.message,
            "run.toml:2: `a.b.c` (a nested key) is missing: add `b.c = ` and an integer below \
             this header",
        );
        let fixed =
            nested("# Only a.d.\n[a]\nd = 1\nb.c = 2\nb.x.k = 3\n").expect("the line is valid");
        assert_eq!(fixed.integer("a.b.c"), 2);

        // When that line's dots would create a table that a header created, which TOML refuses,
        // the fix names a header for the key's own table instead, which TOML allows.
        let created = "[a.b.x]\nk = 1\n[a]\nd = 1\n";
        let header = nested(created).expect_err("a.b.c is missing");
        assert_eq!(
            &*header.message,
            "run.toml: `a.b.c` (a nested key) is missing: add a `[a.b]` header at the end of \
             the file with `c = ` and an integer",
        );
        let header_fixed =
            nested(&format!("{created}[a.b]\nc = 2\n")).expect("the header is valid");
        assert_eq!(header_fixed.integer("a.b.c"), 2);

        let root = refused(&replaced("name = \"pulse\"\n", ""), &[], Reason::Missing);
        assert!(root.starts_with("run.toml: `name` (the run's name) is missing"), "{root}");
        assert!(root.ends_with("add `name = ` and a string before the first table header"));
    }

    // Goal: a key the schema does not list is refused at its line, from the file or from
    // `--set`, and the message lists the keys. Method: misspell a key, set an unknown one, and
    // add a table the schema does not have.
    #[test]
    fn an_unknown_key_is_rejected() {
        let misspelt =
            refused(&replaced("courant = 0.45", "courrant = 0.45"), &[], Reason::Unknown);
        assert!(
            misspelt.starts_with("run.toml:12: `time.courrant` is not a key of this problem"),
            "{misspelt}",
        );
        assert!(misspelt.contains("remove it or correct its name"), "{misspelt}");
        assert!(misspelt.contains("`time.courant`"), "the keys are listed: {misspelt}");

        let set = refused(VALID, &["time.start=0.0"], Reason::Unknown);
        assert!(set.starts_with("--set time.start=0.0: `time.start` is not a key"), "{set}");

        let table = refused(&format!("{VALID}[extra]\nkey = 1\n"), &[], Reason::Unknown);
        assert!(table.starts_with("run.toml:18: table `[extra]` holds no key of"), "{table}");
        let empty = refused(&format!("{VALID}[time.extra]\n"), &[], Reason::Unknown);
        assert!(empty.starts_with("run.toml:18: table `[time.extra]` holds no key"), "{empty}");
    }

    // Goal: a value of the wrong type is refused at its line, with the type found, the type
    // expected and how to write it. Method: a float where an integer belongs, an integer where a
    // float belongs, a string where a boolean belongs, and a bare word, which is no value.
    #[test]
    fn a_wrong_type_names_the_line() {
        let float = refused(&replaced("cells = 64", "cells = 64.0"), &[], Reason::WrongType);
        assert_eq!(
            float,
            "run.toml:6: `mesh.cells` is a float, but must be an integer from 1 to 4294967295: \
             write a whole number of cells from 1 to 4294967295",
        );

        let integer = refused(&replaced("courant = 0.45", "courant = 1"), &[], Reason::WrongType);
        assert!(integer.starts_with("run.toml:12: `time.courant` is an integer"), "{integer}");
        assert!(integer.contains("with a decimal point"), "{integer}");

        let string =
            refused(&replaced("enabled = true", "enabled = \"true\""), &[], Reason::WrongType);
        assert!(string.starts_with("run.toml:17: `output.enabled` is a string"), "{string}");
        assert!(string.ends_with("write `true` or `false`"), "{string}");

        let bare = refused(&replaced("axis = 'x'", "axis = x"), &[], Reason::Syntax);
        assert!(bare.starts_with("run.toml:5: `x` is not a value nami reads"), "{bare}");
    }

    // Goal: `--set` replaces the file's value, supplies a missing key, and is checked like the
    // file, naming itself as the place. Method: override two keys, supply a removed one, then
    // set one twice, give a non-value and a wrong type, and drop the `=`.
    #[test]
    fn set_overrides_a_value() {
        let overrides = ["time.courant=0.25", "mesh.axis = \"y\""];
        let config = read(VALID, &overrides).expect("the overrides are accepted");
        assert_eq!(config.float("time.courant").to_bits(), 0.25_f64.to_bits());
        assert_eq!(config.text("mesh.axis"), "y");
        assert_eq!(config.cells("mesh.cells").value(), 64, "the other keys keep their values");

        let supplied = read(&replaced("end = 2.5e-1\n", ""), &["time.end=1.5"])
            .expect("a --set supplies a missing key");
        assert_eq!(supplied.float("time.end").to_bits(), 1.5_f64.to_bits());

        let twice = refused(VALID, &["time.end=1.0", "time.end=2.0"], Reason::Duplicate);
        assert!(twice.starts_with("--set time.end=2.0: `time.end` is set twice"), "{twice}");

        let word = refused(VALID, &["mesh.cells=sixty"], Reason::Syntax);
        assert!(word.starts_with("--set mesh.cells=sixty: `sixty`"), "{word}");

        let float = refused(VALID, &["mesh.cells=0.5"], Reason::WrongType);
        assert!(float.starts_with("--set mesh.cells=0.5: `mesh.cells` is a float"), "{float}");

        let no_equals = refused(VALID, &["mesh.cells"], Reason::Syntax);
        assert!(no_equals.contains("write `--set key=value`"), "{no_equals}");
    }

    // Goal: the resolved configuration serialises to text that reads back to the same bits,
    // and serialising that gives the same text. Method: values at the edges of each type,
    // strings that need every escape, negative zero, the smallest subnormal and `f64::MAX`.
    #[test]
    fn resolved_config_round_trips() {
        let overrides = [
            "name=\"tab\\t, newline\\n, quote\\\", backslash\\\\ and ν\"",
            "mesh.axis='literal \\ backslash'",
            "advection.speed=4.9e-324",
            "time.courant=0.1",
            "time.end=-0.0",
            "output.steps=-9223372036854775808",
        ];
        let config = read(VALID, &overrides).expect("the overrides are accepted");
        let text = config.to_toml();
        let reread = read(&text, &[]).expect("the serialised text is accepted");
        assert_eq!(reread, config, "the values read back bit for bit:\n{text}");
        assert_eq!(reread.to_toml(), text, "serialising is stable");
        assert_eq!(reread.float("time.end").to_bits(), (-0.0_f64).to_bits());
        assert_eq!(reread.float("advection.speed").to_bits(), 1_u64, "the smallest subnormal");

        let expected = concat!(
            "name = \"tab\\t, newline\\n, quote\\\", backslash\\\\ and ν\"\n",
            "\n",
            "[advection]\n",
            "speed = 5e-324\n",
            "\n",
            "[mesh]\n",
            "axis = \"literal \\\\ backslash\"\n",
            "cells = 64\n",
            "\n",
            "[output]\n",
            "enabled = true\n",
            "steps = -9223372036854775808\n",
            "\n",
            "[time]\n",
            "courant = 0.1\n",
            "end = -0.0\n",
        );
        assert_eq!(text, expected);

        let largest = read(VALID, &["time.end=1.7976931348623157e308"]).expect("f64::MAX");
        let largest_reread = read(&largest.to_toml(), &[]).expect("the text is accepted");
        assert_eq!(largest_reread.float("time.end").to_bits(), f64::MAX.to_bits());
    }

    // Goal: each physical range refuses the values outside it, at its boundary too, with a
    // message that names the key and the range, and accepts the values just inside. Method: the
    // Courant number at 0, below 0, just above 1 and at infinity; the speed at ±0 and ±inf; the
    // cell count at 0, below 0 and above `u32::MAX`.
    #[test]
    fn an_invalid_courant_speed_or_cell_count_is_rejected() {
        let cases = [
            ("time.courant=0.0", "`time.courant` = 0.0 is not a float in (0, 1]"),
            ("time.courant=-0.5", "`time.courant` = -0.5 is not a float in (0, 1]"),
            ("time.courant=1.0000000000000002", "is not a float in (0, 1]"),
            ("time.courant=inf", "`time.courant` = inf is not a float in (0, 1]"),
            ("advection.speed=0.0", "`advection.speed` = 0.0 is not a finite float that is not"),
            ("advection.speed=-0.0", "`advection.speed` = -0.0 is not a finite float"),
            ("advection.speed=inf", "`advection.speed` = inf is not a finite float"),
            ("advection.speed=-inf", "`advection.speed` = -inf is not a finite float"),
            ("mesh.cells=0", "`mesh.cells` = 0 is not an integer from 1 to 4294967295"),
            ("mesh.cells=-64", "`mesh.cells` = -64 is not an integer from 1 to 4294967295"),
            ("mesh.cells=4294967296", "`mesh.cells` = 4294967296 is not an integer from 1"),
            ("time.end=inf", "`time.end` = inf is not a finite float"),
        ];
        for (set, expected) in cases {
            let message = refused(VALID, &[set], Reason::OutOfRange);
            assert!(message.starts_with(&format!("--set {set}: ")), "{message}");
            assert!(message.contains(expected), "{set}: {message}");
        }

        let file = refused(&replaced("courant = 0.45", "courant = 1.5"), &[], Reason::OutOfRange);
        assert_eq!(
            file,
            "run.toml:12: `time.courant` = 1.5 is not a float in (0, 1]: write a Courant number \
             ν with 0 < ν ≤ 1, with a decimal point",
        );

        let inside = ["time.courant=1.0", "advection.speed=5e-324", "mesh.cells=1"];
        let config = read(VALID, &inside).expect("the values just inside the ranges pass");
        assert_eq!(config.float("time.courant").to_bits(), 1.0_f64.to_bits());
        assert_eq!(config.float("advection.speed").to_bits(), 1_u64);
        assert_eq!(config.cells("mesh.cells").value(), 1);
        let smallest = read(VALID, &["time.courant=5e-324"]).expect("the smallest ν passes");
        assert_eq!(smallest.float("time.courant").to_bits(), 1_u64);
    }

    // Goal: what is outside the subset, or written twice, is refused at its line with a fix.
    // Method: one line per refused construct, each replacing a valid line; then a table and a key
    // written twice, each added after the valid lines.
    #[test]
    fn the_subset_refuses_what_it_does_not_support() {
        let cases = [
            ("steps = 10", "steps = 1_000", "`1_000` is not a value nami reads"),
            ("steps = 10", "steps = 0x10", "`0x10` is not a value nami reads"),
            ("steps = 10", "steps = 010", "`010` is not a value nami reads"),
            ("steps = 10", "steps = 99999999999999999999", "does not fit in a 64-bit integer"),
            ("end = 2.5e-1", "end = 1e400", "range of a 64-bit float: write a float of magnitude"),
            ("end = 2.5e-1", "end = nan", "`nan` is not allowed"),
            ("end = 2.5e-1", "end = .5", "`.5` is not a value nami reads"),
            ("end = 2.5e-1", "end = 5.", "`5.` is not a value nami reads"),
            ("end = 2.5e-1", "end = 1979-05-27", "`1979-05-27` is not a value nami reads"),
            ("end = 2.5e-1", "end = [1.0]", "arrays and inline tables are not in"),
            ("end = 2.5e-1", "end = { a = 1 }", "arrays and inline tables are not in"),
            ("end = 2.5e-1", "end = 0.25 0.5", "`0.5` is left over at the end of the line"),
            ("end = 2.5e-1", "end = 1e-400", "below the smallest 64-bit float"),
            ("end = 2.5e-1", "end = -0.1e-330", "below the smallest 64-bit float"),
            ("end = 2.5e-1", "end =", "`` is not a value nami reads"),
            ("end = 2.5e-1", "\"end\" = 0.25", "`\"end\"` is not a key nami reads"),
            ("end = 2.5e-1", "end 0.25", "`end 0.25` is not a line nami reads"),
            ("axis = 'x'", "axis = \"x", "a string has no closing `\"`"),
            ("axis = 'x'", "axis = 'x", "a string has no closing `'`"),
            ("axis = 'x'", "axis = \"\\u0078\"", "the escape `\\u` is not in nami's subset"),
            ("axis = 'x'", "axis = \"\"\"x\"\"\"", "multi-line strings are not in"),
            ("axis = 'x'", "axis = \"x\u{7}\"", "the control character `\\u{7}`"),
            ("[time]", "[[time]]", "arrays of tables, `[[name]]`, are not in"),
            ("[time]", "[time", "the table header has no `]`"),
            ("[time]", "[time] x", "`x` is left over at the end of the line"),
        ];
        for (line_old, line_new, expected) in cases {
            let line = VALID.lines().position(|line| line == line_old).expect("a VALID line") + 1;
            let message = refused(&replaced(line_old, line_new), &[], Reason::Syntax);
            assert!(message.starts_with(&format!("run.toml:{line}: ")), "{line_new}: {message}");
            assert!(message.contains(expected), "{line_new}: {message}");
        }

        let table = refused(&format!("{VALID}[mesh]\n"), &[], Reason::Duplicate);
        assert!(table.starts_with("run.toml:18: table `[mesh]` appears twice, also on line 4"));
        let key = refused(&format!("{VALID}steps = 3\n"), &[], Reason::Duplicate);
        assert_eq!(
            key,
            "run.toml:18: `output.steps` is set twice, also at run.toml:16: remove one of the \
             two"
        );

        // The fix for a float beyond range names a value that a float key accepts.
        let overflow = refused(&replaced("end = 2.5e-1", "end = 1e400"), &[], Reason::Syntax);
        assert!(overflow.ends_with("magnitude at most 1.7976931348623157e308"), "{overflow}");
        // Rounding up to infinity counts as beyond range too.
        let rounded =
            refused(&replaced("end = 2.5e-1", "end = 1.7976931348623159e308"), &[], Reason::Syntax);
        assert!(rounded.contains("beyond the range of a 64-bit float"), "{rounded}");
        // No fix names `inf`, which every key refuses.
        let infinity = refused(&replaced("end = 2.5e-1", "end = Inf"), &[], Reason::Syntax);
        assert!(infinity.starts_with("run.toml:13: `Inf` is not a value nami reads"), "{infinity}");
        assert!(!infinity.contains("`inf`"), "{infinity}");
        // A zero written with an exponent beyond range is still zero.
        let zero = read(&replaced("end = 2.5e-1", "end = 0.0e-400"), &[]).expect("zero");
        assert_eq!(zero.float("time.end").to_bits(), 0_u64);
    }

    // Goal: a table that a header and dotted keys both define is refused, as TOML refuses it,
    // while the definitions TOML allows pass. Method: dotted keys and then a header, a key and
    // then a header of its name; then dotted keys beside the headers of other tables, which TOML
    // allows. `dotted_keys_do_not_reopen_a_header_table` covers the other order.
    #[test]
    fn a_table_defined_twice_is_rejected() {
        let dotted_then_header = replaced(
            "name = \"pulse\"\n",
            "name = \"pulse\"\nmesh.cells = 64\n",
        )
        .replacen("cells = 64 # along x\n", "", 1);
        let dotted_message = refused(&dotted_then_header, &[], Reason::Duplicate);
        assert_eq!(
            dotted_message,
            "run.toml:5: table `[mesh]` is already defined by `mesh.cells` at run.toml:3: write \
             a table's keys below one header or as dotted keys, not both",
        );

        let key_then_header = replaced("name = \"pulse\"\n", "name = \"pulse\"\ntime = 1\n");
        let key_message = refused(&key_then_header, &[], Reason::Duplicate);
        assert!(
            key_message.starts_with("run.toml:12: table `[time]` is already defined by `time`")
        );

        let allowed = concat!(
            "name = 'pulse'\n",
            "advection.speed = 1.0\n",
            "[mesh]\n",
            "axis = 'x'\n",
            "cells = 8\n",
            "[time]\n",
            "courant = 0.5\n",
            "end = 1.0\n",
            "output.steps = 1\n",
            "[output]\n",
            "enabled = false\n",
        );
        let unknown_message = refused(allowed, &[], Reason::Unknown);
        assert!(
            unknown_message.starts_with("run.toml:9: `time.output.steps`"),
            "{unknown_message}"
        );
        let mixed =
            allowed.replacen("output.steps = 1\n", "", 1).replacen("false", "false\nsteps = 1", 1);
        let config = read(&mixed, &[]).expect("dotted keys and headers of other tables mix");
        assert_eq!(config.integer("output.steps"), 1);
    }

    // Goal: dotted keys below a header may not create a table that an earlier header created,
    // as TOML refuses. Method: a header for an inner table, then dotted keys into it below the
    // outer table's header; then a header three tables deep, and dotted keys below its
    // outermost table that create the table between.
    #[test]
    fn dotted_keys_do_not_reopen_a_header_table() {
        let header_then_dotted = replaced(
            "[advection]\nspeed = -1.0\n",
            "[advection.inner]\nk = 1\n[advection]\nspeed = -1.0\ninner.j = 2\n",
        );
        let nested_message = refused(&header_then_dotted, &[], Reason::Duplicate);
        assert!(
            nested_message.starts_with(
                "run.toml:12: `advection.inner.j` redefines a table that the header \
                 `[advection.inner]` on line 8 already created"
            ),
            "{nested_message}",
        );

        // A header creates the tables that hold its own too, and dotted keys may not create
        // those again.
        let reopen = Config::parse(
            Input {
                file: "run.toml",
                text: "[a.b.x]\nk = 1\n[a]\nd = 1\nb.c = 1\n",
                overrides: &[],
            },
            NESTED,
        );
        let reopen_message = reopen.expect_err("a.b is created twice").message;
        // The other order is TOML: a header may create a table inside one that dotted keys
        // created.
        let order = "[a]\nd = 1\nb.c = 1\n[a.b.x]\nk = 1\n";
        let ordered =
            Config::parse(Input { file: "run.toml", text: order, overrides: &[] }, NESTED);
        assert_eq!(ordered.expect("dotted keys, then a header inside").integer("a.b.c"), 1);
        assert!(
            reopen_message.starts_with(
                "run.toml:5: `a.b.c` redefines a table that the header `[a.b.x]` on line 1 already \
                 created"
            ),
            "{reopen_message}",
        );
    }

    // Goal: the line that a missing key's fix names is one the parser accepts, whatever the
    // file's headers and dotted keys define. Method: for each file, read the fix, add the line
    // it names where it says, and parse again. Dotted keys below `[a]` create `a.b` before a
    // later `[a.b.x]`, so the key goes below `[a]`, not into a new `[a.b]` header. No header
    // holds `a.b.c` in the second file, so the key goes before the first header, not into an
    // `[a.b]` header, which the top-level `a.b.y` already defines.
    #[test]
    fn a_missing_key_fix_names_a_valid_line() {
        let dotted =
            |text: &str| Config::parse(Input { file: "run.toml", text, overrides: &[] }, DOTTED);

        let below = "[a]\nb.y = 2\nx.k = 4\n[a.b.x]\nk = 1\n";
        let below_error = dotted(below).expect_err("a.b.c is missing");
        assert_eq!(
            &*below_error.message,
            "run.toml:1: `a.b.c` (a nested key) is missing: add `b.c = ` and an integer below \
             this header",
        );
        let below_fixed = below.replacen("b.y = 2\n", "b.y = 2\nb.c = 3\n", 1);
        let below_config = dotted(&below_fixed).expect("the line below [a] is valid");
        assert_eq!(below_config.integer("a.b.c"), 3);

        let before = "a.b.y = 2\na.b.x.k = 1\n[a.x]\nk = 4\n";
        let before_error = dotted(before).expect_err("a.b.c is missing");
        assert_eq!(
            &*before_error.message,
            "run.toml: `a.b.c` (a nested key) is missing: add `a.b.c = ` and an integer before \
             the first table header",
        );
        let before_config = dotted(&format!("a.b.c = 3\n{before}")).expect("the line is valid");
        assert_eq!(before_config.integer("a.b.c"), 3);
    }

    /// Reads `VALID` against a schema that breaks one of `schema_assert`'s checks, which must
    /// panic before the file is read.
    fn schema_refused(schema: &'static [Key]) -> ! {
        let input = Input { file: "run.toml", text: VALID, overrides: &[] };
        let result = Config::parse(input, schema);
        unreachable!("a malformed schema must panic, not return {result:?}");
    }

    // Goal: a schema without keys is a programmer error. Method: the empty schema, with
    // `expected` naming the check's message, so that another panic does not pass.
    #[test]
    #[should_panic(expected = "a schema lists at least one key")]
    fn an_empty_schema_panics() {
        schema_refused(&[]);
    }

    // Goal: a schema key is bare words joined by dots. Method: a key with a space, beside a
    // well-formed one.
    #[test]
    #[should_panic(expected = "schema key `mesh cells` must be bare words joined by dots")]
    fn a_schema_key_with_a_space_panics() {
        const SPACED: &[Key] = &[
            Key {
                name: "name",
                kind: Kind::Text,
                meaning: "the run's name",
                defines_problem: false,
            },
            Key {
                name: "mesh cells",
                kind: Kind::Cells,
                meaning: "cells along the axis",
                defines_problem: false,
            },
        ];
        schema_refused(SPACED);
    }

    // Goal: every schema key says what it means, for the error that reports it missing.
    // Method: a well-formed key with an empty meaning.
    #[test]
    #[should_panic(expected = "schema key `mesh.cells` must say what it means")]
    fn a_schema_key_without_a_meaning_panics() {
        const SILENT: &[Key] = &[
            Key {
                name: "name",
                kind: Kind::Text,
                meaning: "the run's name",
                defines_problem: false,
            },
            Key { name: "mesh.cells", kind: Kind::Cells, meaning: "", defines_problem: false },
        ];
        schema_refused(SILENT);
    }

    // Goal: a schema lists each key once. Method: the same key twice, apart, with another key
    // between them.
    #[test]
    #[should_panic(expected = "a schema lists each key once")]
    fn a_schema_key_listed_twice_panics() {
        const TWICE: &[Key] = &[
            Key {
                name: "mesh.cells",
                kind: Kind::Cells,
                meaning: "cells along the axis",
                defines_problem: false,
            },
            Key {
                name: "name",
                kind: Kind::Text,
                meaning: "the run's name",
                defines_problem: false,
            },
            Key {
                name: "mesh.cells",
                kind: Kind::Cells,
                meaning: "cells along the axis",
                defines_problem: false,
            },
        ];
        schema_refused(TWICE);
    }

    // Goal: no schema key is also the table of another key. Method: the key `mesh` listed
    // before `mesh.cells`; the next test lists it after, since each order has an assertion of
    // its own.
    #[test]
    #[should_panic(expected = "`mesh` cannot be a table")]
    fn a_schema_key_before_a_key_of_its_table_panics() {
        const TABLE_FIRST: &[Key] = &[
            Key {
                name: "mesh",
                kind: Kind::Text,
                meaning: "the mesh's name",
                defines_problem: false,
            },
            Key {
                name: "mesh.cells",
                kind: Kind::Cells,
                meaning: "cells along the axis",
                defines_problem: false,
            },
        ];
        schema_refused(TABLE_FIRST);
    }

    // Goal: as above, with the key `mesh` listed after `mesh.cells`.
    #[test]
    #[should_panic(expected = "`mesh` cannot be a table")]
    fn a_schema_key_after_a_key_of_its_table_panics() {
        const TABLE_LAST: &[Key] = &[
            Key {
                name: "mesh.cells",
                kind: Kind::Cells,
                meaning: "cells along the axis",
                defines_problem: false,
            },
            Key {
                name: "mesh",
                kind: Kind::Text,
                meaning: "the mesh's name",
                defines_problem: false,
            },
        ];
        schema_refused(TABLE_LAST);
    }

    // Goal: of these characters an echo escapes the control characters only, and leaves
    // quotes, backslashes and other characters as they are.
    #[test]
    fn an_echo_escapes_only_control_characters() {
        assert_eq!(echo("a\"b\\c\nd\u{7}é"), "a\"b\\c\\nd\\u{7}é");
    }

    // Goal: an echo escapes the text-direction overrides and isolates and the zero-width
    // characters, so that a message cannot read as other text than the user's.
    #[test]
    fn an_echo_escapes_format_characters() {
        assert_eq!(echo("a\u{202e}b"), "a\\u{202e}b");
        assert_eq!(echo("\u{2066}x\u{2069}"), "\\u{2066}x\\u{2069}");
        assert_eq!(echo("a\u{200b}b\u{feff}"), "a\\u{200b}b\\u{feff}");
        assert_eq!(echo("a\u{2028}b\u{e0041}"), "a\\u{2028}b\\u{e0041}");
    }

    // Goal: the combining marks of a decomposed accent, as a path may hold them, are echoed as
    // written, which `escape_debug` would not do, and so are the other invisible characters
    // that are no format characters, such as an emoji's variation selector.
    #[test]
    fn an_echo_keeps_combining_marks() {
        assert_eq!(echo("caf\u{65}\u{301}.toml"), "caf\u{65}\u{301}.toml");
        assert_eq!(echo("\u{928}\u{941}"), "\u{928}\u{941}");
        assert_eq!(echo("\u{2764}\u{fe0f}"), "\u{2764}\u{fe0f}");
        assert_ne!("\u{65}\u{301}".escape_debug().to_string(), "\u{65}\u{301}");
    }

    // Goal: an echo of an echo changes nothing, which shows that an echo leaves no character
    // for a second echo to escape: two of the texts hold characters that the first echo
    // escapes, and the second must give the first's result back. An echo that escaped nothing would
    // pass this too; `an_echo_escapes_only_control_characters` and
    // `an_echo_escapes_format_characters` pin what the first echo escapes.
    #[test]
    fn an_echo_is_its_own_echo() {
        for text in ["a\u{202e}b\nc", "\u{301}\u{7}é", "plain"] {
            let once = echo(text);
            assert_eq!(echo(&once), once, "echoing `{once}` again changes it");
        }
    }

    /// A schema with one key that defines the problem, one that does not, and the outputs.
    const WITH_OUTPUTS: &[Key] = &[
        Key {
            name: "time.end",
            kind: Kind::Float,
            meaning: "the time the run ends at",
            defines_problem: false,
        },
        Key {
            name: "advection.speed",
            kind: Kind::Speed,
            meaning: "the advection speed a",
            defines_problem: true,
        },
        Key {
            name: OUTPUT_PATTERN,
            kind: Kind::Output(&[]),
            meaning: "the run's outputs",
            defines_problem: false,
        },
    ];

    /// The keys of [`WITH_OUTPUTS`] but the outputs, on lines 1 and 2.
    const SINGLE_KEYS: &str = "time.end = 1.0\nadvection.speed = 2.0\n";

    /// Reads [`SINGLE_KEYS`] and `tables`, whose first line is line 3.
    fn read_outputs(tables: &str) -> Result<Config, ConfigError> {
        let text = format!("{SINGLE_KEYS}{tables}");
        assert_eq!(SINGLE_KEYS.lines().count(), 2, "the tables start on line 3");
        Config::parse(Input { file: "run.toml", text: &text, overrides: &[] }, WITH_OUTPUTS)
    }

    /// The message that refuses `tables` for `reason`.
    fn refused_outputs(tables: &str, reason: Reason) -> String {
        let error = read_outputs(tables).expect_err("the outputs must be refused");
        assert_eq!(error.reason, reason, "{error}");
        assert!(!error.message.contains('\n'), "an error is one line: {error}");
        error.message.into()
    }

    // Goal: each `[output.<name>]` table gives an output with its kind and that kind's interval,
    // sorted by name, and the resolved text reads back to the same outputs. Neither key has a
    // default: a table without its kind, without its interval or without any line is refused with
    // the key to add, and so is a run without an output. Method: two outputs of two kinds, one
    // below a header and one below `[output]` with dotted keys; then a table for each missing key.
    #[test]
    fn an_output_names_its_kind_and_interval() {
        let config = read_outputs(
            "[output.restart]\nkind = \"checkpoint\"\ntime_interval = 0.25\n\
             [output]\nlog_2.step_interval = 3\nlog_2.kind = \"scalars\"\n",
        )
        .expect("both outputs are accepted");
        let expected = [
            OutputTable { name: "log_2".into(), kind: OutputKind::Scalars { step_interval: 3 } },
            OutputTable {
                name: "restart".into(),
                kind: OutputKind::Checkpoint { time_interval: 0.25 },
            },
        ];
        assert_eq!(config.outputs(), expected, "sorted by name, each with its interval");
        let text = config.to_toml();
        assert!(
            text.contains(
                "[output.log_2]\nkind = \"scalars\"\nstep_interval = 3\n\n\
                 [output.restart]\nkind = \"checkpoint\"\ntime_interval = 0.25\n"
            ),
            "{text}"
        );
        let input = Input { file: "configuration.toml", text: &text, overrides: &[] };
        assert_eq!(Config::parse(input, WITH_OUTPUTS), Ok(config), "the text reads back");

        assert_eq!(
            refused_outputs("[output.restart]\ntime_interval = 0.25\n", Reason::Missing),
            "run.toml:3: `output.restart.kind` (the output's kind) is missing: add `kind = ` and \
             \"checkpoint\", \"cast\" or \"scalars\" below this header",
        );
        assert_eq!(
            refused_outputs("[output.restart]\nkind = \"checkpoint\"\n", Reason::Missing),
            "run.toml:3: `output.restart.time_interval` (the interval of a `checkpoint` output) is \
             missing: add `time_interval = ` and a finite float below this header",
        );
        let empty = refused_outputs("[output.restart]\n", Reason::Missing);
        assert!(empty.starts_with("run.toml:3: `output.restart.kind` "), "{empty}");
        for none in ["", "[output]\n"] {
            let message = refused_outputs(none, Reason::Missing);
            assert!(message.starts_with("run.toml: the run has no output"), "{message}");
            assert!(message.contains("`[output.restart]`"), "it shows a table: {message}");
        }
    }

    // Goal: an unknown kind is refused at its line with the kinds that nami has, and a kind that
    // is not a string as a wrong type.
    #[test]
    fn an_unknown_output_kind_names_the_allowed_ones() {
        assert_eq!(
            refused_outputs(
                "[output.restart]\nkind = \"snapshot\"\ntime_interval = 0.25\n",
                Reason::OutOfRange
            ),
            "run.toml:4: `output.restart.kind` = \"snapshot\" is not a kind of output: set it to \
             \"checkpoint\", \"cast\" or \"scalars\"",
        );
        let number = refused_outputs("[output.restart]\nkind = 1\n", Reason::WrongType);
        assert!(number.starts_with("run.toml:4: `output.restart.kind` is an integer"), "{number}");
    }

    // Goal: each kind takes its own interval alone: the other kind's, instead of it or beside
    // it, and any other key are refused at their line with the keys that the output takes, and
    // an interval of the wrong type is refused too.
    #[test]
    fn the_other_kinds_interval_is_refused() {
        assert_eq!(
            refused_outputs(
                "[output.restart]\nkind = \"checkpoint\"\nstep_interval = 3\n",
                Reason::Unknown
            ),
            "run.toml:5: `output.restart.step_interval` is not a key of a `checkpoint` output: \
             remove it; the keys of `[output.restart]` are `kind` and `time_interval`",
        );
        let beside = refused_outputs(
            "[output.log]\nkind = \"scalars\"\nstep_interval = 3\ntime_interval = 0.5\n",
            Reason::Unknown,
        );
        assert!(beside.starts_with("run.toml:6: `output.log.time_interval` is not"), "{beside}");
        assert!(beside.ends_with("are `kind` and `step_interval`"), "{beside}");
        let other = refused_outputs(
            "[output.log]\nkind = \"scalars\"\nstep_interval = 3\ninterval = 3\n",
            Reason::Unknown,
        );
        assert!(other.starts_with("run.toml:6: `output.log.interval` is not a key"), "{other}");
        let float = refused_outputs(
            "[output.log]\nkind = \"scalars\"\nstep_interval = 3.0\n",
            Reason::WrongType,
        );
        assert!(float.starts_with("run.toml:5: `output.log.step_interval` is a float"), "{float}");
    }

    // Goal: an output's name is lowercase letters, digits and `_`, starting with a letter: any
    // other name that the parser reads is refused at its line with the rule, from a header and
    // from a dotted key alike, and so is a table inside an output's.
    #[test]
    fn an_output_name_outside_the_rule_is_refused() {
        for name in ["Restart", "2d", "_log", "re-start", "restartX"] {
            let table = format!("kind = \"scalars\"\n{name}.step_interval = 3\n");
            let texts = [
                format!("[output.{name}]\nkind = \"scalars\"\nstep_interval = 3\n"),
                format!("[output]\n{name}.{table}"),
            ];
            for (text, line) in texts.iter().zip([3, 4]) {
                let message = refused_outputs(text, Reason::Unknown);
                let start = format!("run.toml:{line}: `{name}` is not a name for an output: ");
                assert!(message.starts_with(&start), "{message}");
                assert!(message.contains("lowercase letters, digits and `_`"), "{message}");
                assert!(message.contains("starting with a letter"), "{message}");
            }
        }
        let inner = refused_outputs("[output.restart.more]\nkind = \"scalars\"\n", Reason::Unknown);
        assert!(inner.starts_with("run.toml:3: table `[output.restart.more]`"), "{inner}");
        let bare = refused_outputs("[output]\ndirectory = \"out\"\n", Reason::Unknown);
        assert!(bare.starts_with("run.toml:4: `output.directory` is not a key"), "{bare}");
        assert!(bare.contains("`output.<name>`"), "the keys are listed: {bare}");
    }

    // Goal: a name of 25 bytes, the most, is accepted, and one of 26 refused at its line with
    // the limit. With the longest name, the longest path below the run's directory takes the 63
    // bytes that `OUTPUT_NAME_BYTES_MAX` gives it, and `<name>.jsonl` fits in them too.
    #[test]
    fn an_output_name_longer_than_its_limit_is_refused() {
        let table =
            |name: &str| format!("[output.{name}]\nkind = \"checkpoint\"\ntime_interval = 0.5\n");
        let longest = "n".repeat(25);
        let config = read_outputs(&table(&longest)).expect("25 bytes are accepted");
        assert_eq!(config.outputs().first().map(|output| &*output.name), Some(&*longest));
        let path = format!("{longest}/999999.ndf.partial/configuration.toml");
        let limit = usize::try_from(OUTPUT_NAME_BYTES_MAX).expect("a u32 fits in usize");
        assert_eq!(path.len(), limit, "the longest path takes every byte: {path}");
        assert!(format!("{longest}.jsonl").len() <= limit, "a scalars file fits too");

        let longer = "n".repeat(26);
        assert_eq!(
            refused_outputs(&table(&longer), Reason::Unknown),
            format!(
                "run.toml:3: the output's name `{longer}` is 26 bytes long: choose a name of at \
                 most 25 bytes, which keeps its paths short"
            ),
        );
    }

    // Goal: the parameters of the problem are exactly the keys that the schema marks, with their
    // values.
    #[test]
    fn the_problem_parameters_are_the_marked_keys() {
        let config = read_outputs("[output.log]\nkind = \"scalars\"\nstep_interval = 1\n")
            .expect("the configuration is accepted");
        let expected = [Parameter { name: "advection.speed".into(), value: Value::Float(2.0) }];
        assert_eq!(*config.problem_parameters(), expected, "the speed, not the end time");
    }

    // Goal: the outputs' tables are the only keys of the table `output`: a schema that lists
    // another key there is a programmer error.
    #[test]
    #[should_panic(expected = "the outputs' tables are the only keys of the table `output`")]
    fn a_schema_key_beside_the_outputs_panics() {
        const BESIDE: &[Key] = &[
            Key {
                name: OUTPUT_PATTERN,
                kind: Kind::Output(&[]),
                meaning: "the run's outputs",
                defines_problem: false,
            },
            Key {
                name: "output.steps",
                kind: Kind::Integer,
                meaning: "steps between outputs",
                defines_problem: false,
            },
        ];
        schema_refused(BESIDE);
    }

    /// A schema whose problem declares the output kind `slice`, with a key of each type.
    const WITH_SLICE: &[Key] = &[Key {
        name: OUTPUT_PATTERN,
        kind: Kind::Output(&[Declaration {
            name: "slice",
            keys: &[
                OutputKey { name: "axis", value: OutputValue::Text, meaning: "the axis" },
                OutputKey { name: "cell", value: OutputValue::Integer, meaning: "the cell" },
                OutputKey { name: "scale", value: OutputValue::Float, meaning: "a factor" },
                OutputKey { name: "open", value: OutputValue::Boolean, meaning: "whether open" },
            ],
        }]),
        meaning: "the run's outputs",
        defines_problem: false,
    }];

    // Goal: a table of a kind that the problem declares holds the kind's own keys beside its
    // interval, each of its type, and the resolved text reads back to the same output. A missing
    // key is refused with what it means, one of another type with its own, and any other key with
    // the keys that the kind takes.
    #[test]
    fn a_declared_output_kind_takes_its_own_keys() {
        let read = |text: &str| {
            Config::parse(Input { file: "run.toml", text, overrides: &[] }, WITH_SLICE)
        };
        let text = "[output.cut]\naxis = \"x\"\ncell = 3\nkind = \"slice\"\nopen = true\n\
                    scale = 0.5\ntime_interval = 0.25\n";
        let config = read(text).expect("the kind's keys are accepted");
        assert_eq!(config.to_toml(), text, "the resolved text, sorted by key");
        let [OutputTable { name, kind: OutputKind::Reduction(reduction) }] = config.outputs()
        else {
            panic!("one output of a declared kind");
        };
        assert_eq!((&**name, reduction.declaration.name), ("cut", "slice"), "its name and kind");
        assert_eq!(reduction.time_interval.to_bits(), 0.25_f64.to_bits(), "its interval");
        assert_eq!(reduction.text("axis"), "x", "the string");
        assert_eq!(*reduction.setting("cell"), Value::Integer(3), "the integer");
        assert_eq!(*reduction.setting("scale"), Value::Float(0.5), "the float");
        assert_eq!(*reduction.setting("open"), Value::Boolean(true), "the boolean");
        let cases = [
            (
                ("cell = 3\n", ""),
                "run.toml:1: `output.cut.cell` (the cell) is missing: add `cell = ` and an integer \
                 below this header",
            ),
            (
                ("cell = 3", "cell = 3.0"),
                "run.toml:3: `output.cut.cell` is a float, but must be an integer: write a whole \
                 number without a decimal point, as in `10`",
            ),
            (
                ("cell = 3", "row = 3"),
                "run.toml:3: `output.cut.row` is not a key of a `slice` output: remove it; the \
                 keys of `[output.cut]` are `kind`, `time_interval`, `axis`, `cell`, `scale` and \
                 `open`",
            ),
        ];
        for ((from, into), message) in cases {
            let edited = text.replacen(from, into, 1);
            assert_ne!(edited, text, "the edit changes the text");
            let error = read(&edited).expect_err("the table is refused");
            assert_eq!(&*error.message, message, "{from:?} to {into:?}");
        }
    }

    // Goal: a problem that declares a kind which nami has is a programmer error.
    #[test]
    #[should_panic(expected = "nami has the kind `cast` already")]
    fn a_declared_kind_with_the_name_of_one_of_namis_panics() {
        const AGAIN: &[Key] = &[Key {
            name: OUTPUT_PATTERN,
            kind: Kind::Output(&[Declaration { name: "cast", keys: &[] }]),
            meaning: "the run's outputs",
            defines_problem: false,
        }];
        schema_refused(AGAIN);
    }

    // Goal: a declared kind with a key that nami reads itself is a programmer error.
    #[test]
    #[should_panic(expected = "`time_interval` is not the kind's to declare: nami reads it")]
    fn a_declared_key_that_every_output_has_panics() {
        const TAKEN: &[Key] = &[Key {
            name: OUTPUT_PATTERN,
            kind: Kind::Output(&[Declaration {
                name: "slice",
                keys: &[OutputKey {
                    name: "time_interval",
                    value: OutputValue::Float,
                    meaning: "an interval",
                }],
            }]),
            meaning: "the run's outputs",
            defines_problem: false,
        }];
        schema_refused(TAKEN);
    }

    // Goal: names read as a list in backticks, on one line.
    #[test]
    fn names_are_quoted_and_joined() {
        assert_eq!(listed(&["a"]), "`a`");
        assert_eq!(listed(&["a", "b"]), "`a` and `b`");
        assert_eq!(listed(&["a", "b", "c"]), "`a`, `b` and `c`");
    }

    // Goal: alternatives read as a list of quoted values, on one line.
    #[test]
    fn alternatives_are_quoted_and_joined() {
        assert_eq!(alternatives(&["a"]), "\"a\"");
        assert_eq!(alternatives(&["a", "b"]), "\"a\" or \"b\"");
        assert_eq!(alternatives(&["a", "b", "c"]), "\"a\", \"b\" or \"c\"");
    }

    // Goal: a schema without the outputs' pattern gives the table `output` no special meaning: a
    // table below it and a key of such a table are refused as unknown, from the file and from a
    // `--set`.
    #[test]
    fn an_output_table_is_unknown_without_the_pattern() {
        let table = refused(&format!("{VALID}[output.restart]\n"), &[], Reason::Unknown);
        let start = "run.toml:18: table `[output.restart]` holds no key of this problem: ";
        assert!(table.starts_with(start), "{table}");
        let set = "output.restart.kind=\"cast\"";
        let key = refused(VALID, &[set], Reason::Unknown);
        let key_start =
            format!("--set {set}: `output.restart.kind` is not a key of this problem: ");
        assert!(key.starts_with(&key_start), "{key}");
    }

    // Goal: each `--set` that is refused before its value is checked gives its whole message:
    // the place, what is wrong and the fix. Method: no `=`, a key that is no bare word, text
    // after the value, and a key set twice. An error displays as its message.
    #[test]
    fn a_malformed_set_names_its_fix() {
        let cases: [(&[&str], Reason, &str); 4] = [
            (
                &["mesh.cells"],
                Reason::Syntax,
                "--set mesh.cells: an override has no `=`: write `--set key=value`, as in \
                 `--set time.end=0.5`",
            ),
            (
                &["mesh cells=8"],
                Reason::Syntax,
                "--set mesh cells=8: `mesh cells` is not a key nami reads: write bare keys of \
                 `A-Z`, `a-z`, `0-9`, `_` and `-`, joined by dots, without quotes",
            ),
            (
                &["mesh.cells=8 9"],
                Reason::Syntax,
                "--set mesh.cells=8 9: ` 9` follows the value: give one value per `--set`, and \
                 quote a string that holds spaces",
            ),
            (
                &["time.end=1.0", "time.end=2.0"],
                Reason::Duplicate,
                "--set time.end=2.0: `time.end` is set twice, also by --set time.end=1.0: remove \
                 one of the two",
            ),
        ];
        for (overrides, reason, message) in cases {
            assert_eq!(refused(VALID, overrides, reason), message, "{overrides:?}");
        }
        let error = read(VALID, &["mesh.cells"]).expect_err("an override has no `=`");
        assert_eq!(error.to_string(), *error.message, "an error displays as its message");
        let blank = read(VALID, &["mesh.cells=8 \t"]).expect("blanks may follow the value");
        assert_eq!(blank.cells("mesh.cells").value(), 8, "the value before the blanks");
    }

    // Goal: a `--set` counts as a dotted key outside any table for the fix of a missing key,
    // whether it supplies a key or replaces one that the file writes below a header. Method:
    // `[a.b.x]` before `[a]` rules out the line `b.c` below `[a]`, and the `--set`, which
    // defines `a.b`, rules out a header `[a.b]`, so the fix names the line alone.
    #[test]
    fn a_set_rules_out_the_header_of_its_table() {
        let missing = |text: &str, set: &str, schema: &'static [Key]| {
            let input = Input { file: "run.toml", text, overrides: &[set] };
            Config::parse(input, schema).expect_err("a.b.c is missing").message
        };
        let line_alone = "run.toml: `a.b.c` (a nested key) is missing: add `a.b.c = ` and an \
                          integer where TOML allows it";
        let supplied = missing("[a.b.x]\nk = 1\n[a]\nx.k = 4\n", "a.b.y=2", DOTTED);
        assert_eq!(&*supplied, line_alone, "a key that the file lacks");
        let replaced_key = missing("[a.b.x]\nk = 1\n[a]\nd = 1\n", "a.b.x.k=2", NESTED);
        assert_eq!(&*replaced_key, line_alone, "a key that the file writes below a header");
    }

    // Goal: the line of a missing key goes before the first header when no header holds the key,
    // also when that header is on the first line and lies in the key's outermost table.
    #[test]
    fn a_missing_key_goes_before_a_header_on_the_first_line() {
        let text = "[a.x]\nk = 4\n";
        let parse = |file_text: &str| {
            Config::parse(Input { file: "run.toml", text: file_text, overrides: &[] }, DOTTED)
        };
        let error = parse(text).expect_err("a.b.c is missing");
        assert_eq!(
            &*error.message,
            "run.toml: `a.b.c` (a nested key) is missing: add `a.b.c = ` and an integer before \
             the first table header",
        );
        let fixed = parse(&format!("a.b.c = 3\na.b.y = 2\na.b.x.k = 1\n{text}"));
        assert_eq!(fixed.expect("the line is valid").integer("a.b.c"), 3);
    }

    /// An entry of the key `name` that the line `line` of the file writes.
    fn entry(name: &str, line: u32) -> Entry<'static> {
        assert!(line > 0, "lines count from one");
        let place = Place::Line { file: "run.toml", line };
        Entry { name: name.to_owned(), value: Value::Integer(1), place, table: String::new() }
    }

    // Goal: the names of entries are unique only when no two of them are equal, side by side or
    // apart, whatever the others are.
    #[test]
    fn entries_with_equal_names_are_not_unique() {
        let unique = |names: &[&str]| {
            let entries: Vec<Entry<'_>> =
                names.iter().zip(1_u32..).map(|(name, line)| entry(name, line)).collect();
            names_unique(&entries)
        };
        assert!(unique(&[]), "no entry");
        assert!(unique(&["a", "b", "c"]), "three names");
        assert!(!unique(&["a", "a"]), "side by side");
        assert!(!unique(&["a", "b", "a"]), "apart");
        assert!(!unique(&["a", "b", "b"]), "after a name of its own");
    }

    // Goal: a place is that of an override only when it is a `--set` of the same text.
    #[test]
    fn a_place_is_set_by_its_own_text_alone() {
        let place = Place::Set { text: "time.end=1.0" };
        assert!(place.is_set_by("time.end=1.0"), "its own text");
        assert!(!place.is_set_by("time.end=2.0"), "another override");
        let line = Place::Line { file: "time.end=1.0", line: 1 };
        assert!(!line.is_set_by("time.end=1.0"), "a line of a file");
    }

    // Goal: a problem may declare several output kinds of different names.
    #[test]
    fn two_declared_kinds_are_accepted() {
        const TWO: &[Key] = &[Key {
            name: OUTPUT_PATTERN,
            kind: Kind::Output(&[
                Declaration { name: "slice", keys: &[] },
                Declaration { name: "probe", keys: &[] },
            ]),
            meaning: "the run's outputs",
            defines_problem: false,
        }];
        let text = "[output.cut]\nkind = \"probe\"\ntime_interval = 0.25\n";
        let config = Config::parse(Input { file: "run.toml", text, overrides: &[] }, TWO)
            .expect("both kinds are accepted");
        let kinds: Vec<&str> = config.outputs().iter().map(|output| output.kind.name()).collect();
        assert_eq!(kinds, ["probe"], "the second kind");
    }

    // Goal: a problem that declares a kind twice, side by side, is a programmer error.
    #[test]
    #[should_panic(expected = "a problem declares the kind `slice` once")]
    fn a_kind_declared_twice_panics() {
        const TWICE: &[Key] = &[Key {
            name: OUTPUT_PATTERN,
            kind: Kind::Output(&[
                Declaration { name: "slice", keys: &[] },
                Declaration { name: "slice", keys: &[] },
            ]),
            meaning: "the run's outputs",
            defines_problem: false,
        }];
        schema_refused(TWICE);
    }

    // Goal: a kind that declares a key twice, side by side, is a programmer error.
    #[test]
    #[should_panic(expected = "the kind `slice` declares `axis` once")]
    fn a_kinds_key_declared_twice_panics() {
        const TWICE: &[Key] = &[Key {
            name: OUTPUT_PATTERN,
            kind: Kind::Output(&[Declaration {
                name: "slice",
                keys: &[
                    OutputKey { name: "axis", value: OutputValue::Text, meaning: "the axis" },
                    OutputKey { name: "axis", value: OutputValue::Text, meaning: "the axis" },
                ],
            }]),
            meaning: "the run's outputs",
            defines_problem: false,
        }];
        schema_refused(TWICE);
    }
}
