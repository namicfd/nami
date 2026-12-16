//! The run's configuration: a strict subset of TOML, with no defaults (ADR-0041).
//!
//! A problem lists the keys it reads in a schema, a slice of [`Key`]s, and [`Config::parse`]
//! reads a file and the command line's `--set key=value` overrides against it. Every key of the
//! schema must be present, no other key may be, and each value must have its key's [`Kind`].
//! Any other input is a [`ConfigError`]: one line that names the file, and the line when one
//! line holds the problem, or the `--set` that does; then what is wrong and the fix.
//! Nothing has a default (`TIGER_STYLE.md`, External events and control flow).
//!
//! The subset of TOML that nami reads:
//!
//! - `[table]` and `[table.inner]` headers, and `key = value` lines whose key may be dotted;
//! - bare keys only, made of `A-Z`, `a-z`, `0-9`, `_` and `-`;
//! - basic strings in double quotes, with the escapes `\\`, `\"`, `\n` and `\t`, and literal
//!   strings in single quotes;
//! - decimal integers that fit in `i64`, and floats with a fraction or an exponent;
//! - `true` and `false`;
//! - comments from `#` to the end of the line.
//!
//! Arrays, inline tables, multi-line strings, quoted keys, dates, underscores in numbers and
//! integers in other bases are refused, each with an error that says so. So are `nan`, since NaN
//! is always a bug (ADR-0005), a float literal that is not zero but would read as zero, a table
//! that both a header and dotted keys define, as TOML refuses, and a table that holds no key of
//! the schema. `inf` is read only so that a range error can name it: no [`Kind`] accepts it.
//!
//! [`Config::to_toml`] writes the resolved configuration back in the same subset, for output
//! headers, and reading that text again gives the same values, bit for bit.

use core::fmt;
use core::fmt::Write as _;
use core::ops::RangeInclusive;
use std::error::Error;

use base::index::CellCount;

/// The most lines a configuration file may hold: a limit on the parser's loop.
const LINES_MAX: u32 = 10_000;

/// The whitespace of TOML: space and tab.
const BLANKS: [char; 2] = [' ', '\t'];

/// One key that a problem's configuration must hold, and what its value must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// The dotted path of the key, as in `time.courant`: its tables, then its own name.
    pub name: &'static str,
    /// The type and range its value must have.
    pub kind: Kind,
    /// What the value means, in a few words, for the error that reports the key missing.
    pub meaning: &'static str,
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
}

/// A configuration that holds every key of its schema, each with a value of the key's kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// The keys, in the order the problem listed them.
    schema: &'static [Key],
    /// The value of each key, at the key's position in `schema`.
    values: Box<[Value]>,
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
    /// A table that both a header and dotted keys define counts as written twice.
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

/// A value as the text wrote it: one of the four types of the subset.
#[derive(Clone, Debug)]
enum Value {
    /// A string, without its quotes, with its escapes resolved.
    Text(Box<str>),
    /// A decimal integer.
    Integer(i64),
    /// A float that is not NaN.
    Float(f64),
    /// `true` or `false`.
    Boolean(bool),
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

/// The dotted path of a table, as a type of its own so that it cannot be mixed up with the
/// name of a key.
#[derive(Clone, Copy, Debug)]
struct Table<'name>(&'name str);

/// How to fix a refused configuration, as a type of its own so that it cannot be mixed up with
/// the description of the problem.
#[derive(Clone, Copy, Debug)]
struct Fix<'text>(&'text str);

/// A `[table]` header of the file.
#[derive(Debug)]
struct Header {
    /// The table's dotted path.
    table: String,
    /// The header's line.
    line: u32,
}

impl Config {
    /// Reads a configuration from `input` against `schema`.
    ///
    /// The overrides replace the file's values, or supply a key the file lacks. The schema is
    /// the problem's code, so a malformed schema is a programmer error and panics.
    ///
    /// # Errors
    ///
    /// A [`ConfigError`] for the first problem found: text outside the subset, a key written
    /// twice, an unknown or a missing key, or a value of the wrong type or outside its range.
    pub fn parse(input: Input<'_>, schema: &'static [Key]) -> Result<Self, ConfigError> {
        // #[gamma::skip(call_result.default, reason = "the call stays and its result is ()")]
        schema_assert(schema);
        assert!(!input.file.is_empty(), "the file needs a name for the errors to print");
        let (mut entries, headers) = parse_file(input)?;
        for text in input.overrides {
            override_apply(&mut entries, text)?;
        }
        assert!(names_unique(&entries), "each key has one entry, so one value");
        for header in &headers {
            if !schema.iter().any(|key| Table(&header.table).holds(key.name)) {
                return Err(unknown_table_error(input.file, header, schema));
            }
        }
        for entry in &entries {
            if !schema.iter().any(|key| key.name == entry.name) {
                return Err(unknown_error(entry, schema));
            }
        }
        let mut values = Vec::with_capacity(schema.len());
        for key in schema {
            let Some(entry) = entries.iter().find(|entry| entry.name == key.name) else {
                return Err(missing_error(input.file, key, &headers, &entries));
            };
            values.push(resolve(key, entry)?);
        }
        assert_eq!(values.len(), schema.len(), "every key of the schema must have a value");
        assert!(
            schema.iter().zip(&values).all(|(key, value)| key.kind.range_holds(value)),
            "every value must lie in its key's range",
        );
        Ok(Self { schema, values: values.into_boxed_slice() })
    }

    /// The value of the string key `name`.
    #[must_use]
    pub fn text(&self, name: &str) -> &str {
        let (kind, value) = self.lookup(name);
        assert_eq!(kind, Kind::Text, "`{name}` must be a string key of the schema");
        let Value::Text(text) = value else {
            panic!("`{name}` must hold a string: Config::parse checked its type");
        };
        assert!(text_holds(text), "`{name}` holds no control character but tab and line break");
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

    /// Writes the configuration in nami's subset of TOML, for the header of an output.
    ///
    /// Tables and keys are sorted by name, so the text depends only on the values, and every
    /// float is written with the fewest digits that read back to the same bits.
    #[must_use]
    pub fn to_toml(&self) -> String {
        assert_eq!(self.values.len(), self.schema.len(), "every key must have a value");
        let mut lines: Vec<(&str, &str, &Value)> = self
            .schema
            .iter()
            .zip(&self.values)
            .map(|(key, value)| {
                let (table, leaf) = name_split(key.name);
                (table, leaf, value)
            })
            .collect();
        lines.sort_by(|left, right| (left.0, left.1).cmp(&(right.0, right.1)));
        let mut text = String::new();
        let mut table_current = "";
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
        assert_eq!(self.values.len(), self.schema.len(), "every key must have a value");
        let found = self.schema.iter().zip(&self.values).find(|(key, _)| key.name == name);
        let (key, value) = found.expect("the key must be in the schema: a programmer error");
        assert!(key.kind.type_holds(value), "`{name}` must hold its kind's type");
        (key.kind, value)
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
            (Self::Float | Self::Courant | Self::Speed | Self::Cells, _) => {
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

impl Value {
    /// The value's type in words, as an error prints it.
    fn description(&self) -> &'static str {
        let description = match self {
            Self::Text(_) => "a string",
            Self::Integer(_) => "an integer",
            Self::Float(_) => "a float",
            Self::Boolean(_) => "a boolean",
        };
        // The errors print "`key` is {description}, but must be {expectation}".
        assert!(description.starts_with('a'), "a description is a noun phrase with an article");
        description
    }
}

impl PartialEq for Value {
    /// Equal values have the same type and, for floats, the same bits, so that `-0.0` and
    /// `0.0` differ and a value equals itself.
    fn eq(&self, other: &Self) -> bool {
        let equal = match (self, other) {
            (Self::Text(text), Self::Text(text_other)) => text == text_other,
            (Self::Integer(integer), Self::Integer(integer_other)) => integer == integer_other,
            (Self::Float(float), Self::Float(float_other)) => {
                float.to_bits() == float_other.to_bits()
            }
            (Self::Boolean(boolean), Self::Boolean(boolean_other)) => boolean == boolean_other,
            (Self::Text(_) | Self::Integer(_) | Self::Float(_) | Self::Boolean(_), _) => false,
        };
        if equal {
            assert_eq!(self.description(), other.description(), "equal values share a type");
        }
        equal
    }
}

// Floats compare by their bits, which makes equality reflexive.
impl Eq for Value {}

impl fmt::Display for Value {
    /// Writes the value as nami's subset of TOML reads it back.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => {
                assert!(text_holds(text), "the parser refuses the other control characters");
                f.write_str("\"")?;
                for character in text.chars() {
                    text_character_write(character, f)?;
                }
                f.write_str("\"")
            }
            Self::Integer(integer) => write!(f, "{integer}"),
            // Debug writes the shortest digits that read back to the same bits, and always a
            // decimal point or an exponent, so that the text reads back as a float.
            Self::Float(float) => {
                // The parser reads `inf` and `-inf`; any other float it gives is finite.
                if !float.is_infinite() {
                    assert!(float.is_finite(), "the parser refuses NaN (ADR-0005)");
                }
                write!(f, "{float:?}")
            }
            Self::Boolean(boolean) => write!(f, "{boolean}"),
        }
    }
}

/// Writes one character of a string in double quotes, escaped as the parser reads it back.
fn text_character_write(character: char, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    let escape = match character {
        '\\' => "\\\\",
        '"' => "\\\"",
        '\n' => "\\n",
        '\t' => "\\t",
        other => {
            assert!(!other.is_control(), "the parser refuses the other control characters");
            return formatter.write_char(other);
        }
    };
    formatter.write_str(escape)
}

impl fmt::Display for Place<'_> {
    /// Writes the place as `file:line`, `file` or `--set key=value`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Line { line, .. } = *self {
            assert!(line >= 1, "lines count from one");
            assert!(line <= LINES_MAX, "parse_file stops at the line limit");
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

/// The user's `text` as a message quotes it: each control character escaped as
/// `char::escape_debug` writes it, so that the message stays one line, and each character of
/// [`ECHO_ESCAPED`] as `\u{...}`, so that a text-direction override or isolate (U+202E,
/// U+2066..U+2069) or an invisible character (U+200B) cannot make the message read as
/// other text than the user's. Everything else is as written: quotes, backslashes, and the
/// combining marks of a decomposed accent in a path, which `escape_debug` would escape too.
/// The configuration's text, the command line's arguments, paths and the output directory
/// are the user's, and a damaged output's header line may hold any character; `config`,
/// `cli`, `output` and `restart` all quote them through this one function, so that they
/// escape alike.
pub(crate) fn echo(text: &str) -> String {
    let mut echoed = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() {
            echoed.extend(character.escape_debug());
        } else if echo_escapes(character) {
            echoed.extend(character.escape_unicode());
        } else {
            echoed.push(character);
        }
    }
    assert!(!echoed.chars().any(char::is_control), "an echo holds no control character");
    assert!(!echoed.chars().any(echo_escapes), "an echo holds no format character");
    if !text.chars().any(|character| character.is_control() || echo_escapes(character)) {
        assert_eq!(echoed, text, "a text with nothing to escape is echoed as written");
    }
    assert!(echoed.len() >= text.len(), "escaping never shortens the text");
    echoed
}

/// The characters besides the control characters that [`echo`] escapes: exactly the
/// characters of the general categories Cf, Zl and Zp in Unicode 16.0. Cf, the format
/// characters, holds the text-direction controls, the zero-width characters and the invisible
/// tags; Zl and Zp are the line and paragraph separators, which a terminal may show as a line
/// break. The default-ignorable characters outside these categories are left out, such as the
/// Hangul fillers U+115F, U+3164 and U+FFA0, which are letters (Lo), and the combining
/// grapheme joiner U+034F, a combining mark (Mn): they show as blank or as nothing, and none
/// breaks the line, but a filler orders the text around it as any left-to-right letter does,
/// though unseen, and the joiner takes the direction of the character before it. std has
/// no API for a character's category, so the table is written out; for a later Unicode
/// version, regenerate it from that version's data, for example by listing the ranges of the
/// code points whose `unicodedata.category` in Python is `Cf`, `Zl` or `Zp`.
const ECHO_ESCAPED: &[RangeInclusive<char>] = &[
    '\u{ad}'..='\u{ad}',
    '\u{600}'..='\u{605}',
    '\u{61c}'..='\u{61c}',
    '\u{6dd}'..='\u{6dd}',
    '\u{70f}'..='\u{70f}',
    '\u{890}'..='\u{891}',
    '\u{8e2}'..='\u{8e2}',
    '\u{180e}'..='\u{180e}',
    '\u{200b}'..='\u{200f}',
    '\u{2028}'..='\u{202e}',
    '\u{2060}'..='\u{2064}',
    '\u{2066}'..='\u{206f}',
    '\u{feff}'..='\u{feff}',
    '\u{fff9}'..='\u{fffb}',
    '\u{110bd}'..='\u{110bd}',
    '\u{110cd}'..='\u{110cd}',
    '\u{13430}'..='\u{1343f}',
    '\u{1bca0}'..='\u{1bca3}',
    '\u{1d173}'..='\u{1d17a}',
    '\u{e0001}'..='\u{e0001}',
    '\u{e0020}'..='\u{e007f}',
];

/// Whether [`echo`] escapes `character` as `\u{...}`: whether [`ECHO_ESCAPED`] holds it.
fn echo_escapes(character: char) -> bool {
    let escapes = ECHO_ESCAPED.iter().any(|range| range.contains(&character));
    assert!(!(escapes && character.is_control()), "a format character is no control character");
    escapes
}

/// Whether a string value holds no control character but tab and line break, the two that
/// the parser reads as escapes; the parser refuses the others.
fn text_holds(text: &str) -> bool {
    text.chars().all(|character| !character.is_control() || matches!(character, '\t' | '\n'))
}

/// Asserts that a schema lists at least one key, with well-formed, distinct names, none of
/// which names a table that holds another.
fn schema_assert(schema: &[Key]) {
    assert!(!schema.is_empty(), "a schema lists at least one key");
    for (position, key) in schema.iter().enumerate() {
        assert!(
            key.name.split('.').all(bare_key_holds),
            "schema key `{}` must be bare words joined by dots",
            key.name,
        );
        assert!(!key.meaning.is_empty(), "schema key `{}` must say what it means", key.name);
        for other in schema.iter().skip(position + 1) {
            assert_ne!(key.name, other.name, "a schema lists each key once");
            assert!(!Table(key.name).holds(other.name), "`{}` cannot be a table", key.name);
            assert!(!Table(other.name).holds(key.name), "`{}` cannot be a table", other.name);
        }
    }
}

impl Table<'_> {
    /// Whether this table holds the key or table `name`, as `time` holds `time.end`.
    fn holds(self, name: &str) -> bool {
        name.strip_prefix(self.0).is_some_and(|rest| rest.starts_with('.'))
    }

    /// Whether the key `name`, written below the header of `outer` before this table's header,
    /// defines the table as well, which the header may not: as a key of that name or of a table
    /// that holds it, or as a table that the dotted part of the key creates. TOML refuses all
    /// three.
    fn defined_by(self, name: &str, outer: Table<'_>) -> bool {
        assert!(!self.0.is_empty(), "a table has a name: parse_header refuses an empty one");
        // The dotted key creates the tables between its header's table and its name.
        let created_by_dots = self.holds(name) && self.0.len() > outer.0.len();
        if created_by_dots && !outer.0.is_empty() {
            assert!(outer.holds(self.0), "the dots create tables inside the header's");
        }
        name == self.0 || Table(name).holds(self.0) || created_by_dots
    }

    /// Whether the key `name`, written below the header of `outer` after this table's header,
    /// defines a table that the header created: this table or one that holds it. A key may not
    /// be such a table, and dotted keys may not create one, since TOML lets dotted keys create
    /// only tables not created before.
    fn reopened_by(self, name: &str, outer: Table<'_>) -> bool {
        assert!(!self.0.is_empty(), "a table has a name: parse_header refuses an empty one");
        if !outer.0.is_empty() {
            assert!(outer.holds(name), "a key lies in the table of its header");
        }
        let as_key = name == self.0 || Table(name).holds(self.0);
        let created = table_created(outer, name);
        let by_dots = created.is_some_and(|table| self.reopened_by_table(&table));
        as_key || by_dots
    }

    /// Whether dotted keys that create the table `created` create this table again, or one that
    /// holds it.
    fn reopened_by_table(self, created: &str) -> bool {
        created == self.0 || Table(created).holds(self.0)
    }
}

/// The outermost table that the dots of a key create, if the key is dotted: `outer`, the table
/// of the header the key is written below, then the key's first segment. Every other table its
/// dots create lies inside that one.
fn table_created(outer: Table<'_>, name: &str) -> Option<String> {
    assert!(name.split('.').all(bare_key_holds), "a name is bare keys joined by dots");
    let (first, _) = table_relative(outer, name).split_once('.')?;
    let created =
        if outer.0.is_empty() { first.to_owned() } else { format!("{}.{first}", outer.0) };
    assert!(Table(&created).holds(name), "the created table holds the key");
    Some(created)
}

/// Whether `segment` is a bare key: one or more of `A-Z`, `a-z`, `0-9`, `_` and `-`.
fn bare_key_holds(segment: &str) -> bool {
    !segment.is_empty() && segment.chars().all(bare_key_character_holds)
}

/// Whether `character` may stand in a bare key.
fn bare_key_character_holds(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
}

/// Splits a dotted name into its table and its last segment; a key outside any table has the
/// empty table.
fn name_split(name: &str) -> (&str, &str) {
    let (table, leaf) = name.rsplit_once('.').unwrap_or(("", name));
    assert!(!leaf.is_empty(), "a name ends in a key");
    assert!(!leaf.contains('.'), "the last segment holds no dot");
    (table, leaf)
}

/// Reads the file's lines into entries and table headers, refusing duplicates.
fn parse_file<'input>(
    input: Input<'input>,
) -> Result<(Vec<Entry<'input>>, Vec<Header>), ConfigError> {
    let file = input.file;
    let mut entries: Vec<Entry<'input>> = Vec::new();
    let mut headers: Vec<Header> = Vec::new();
    let mut line: u32 = 0;
    for line_text in input.text.lines() {
        if line == LINES_MAX {
            let problem = format!("the file holds more than {LINES_MAX} lines");
            let fix = "shorten it: a configuration lists parameters, not data";
            return Err(ConfigError::new(Reason::Syntax, Place::File { file }, &problem, Fix(fix)));
        }
        line += 1;
        let place = Place::Line { file, line };
        let content = line_text.trim_start_matches(BLANKS);
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        if let Some(header_text) = content.strip_prefix('[') {
            let header = Header { table: parse_header(header_text, place)?, line };
            parse_file_header_check(&header, &headers, &entries, place)?;
            headers.push(header);
        } else {
            let table = headers.last().map_or("", |header| header.table.as_str());
            let (key, value) = parse_assignment(content, place)?;
            let name = if table.is_empty() { key } else { format!("{table}.{key}") };
            let entry = Entry { name, value, place, table: table.to_owned() };
            parse_file_entry_check(&entry, &entries, &headers)?;
            entries.push(entry);
        }
    }
    assert!(line <= LINES_MAX, "the loop stops at the line limit");
    assert!(names_unique(&entries), "the loop refuses a key written twice");
    assert!(
        headers.iter().all(|header| (1..=line).contains(&header.line)),
        "every header lies on a line of the file",
    );
    Ok((entries, headers))
}

/// Refuses a header whose table the file already defines: by an earlier header, or by a key of
/// that name or the dotted keys of an earlier line.
fn parse_file_header_check(
    header: &Header,
    headers: &[Header],
    entries: &[Entry<'_>],
    place: Place<'_>,
) -> Result<(), ConfigError> {
    assert!(!header.table.is_empty(), "parse_header refuses an empty table");
    assert!(matches!(place, Place::Line { .. }), "a header is a line of the file");
    let table = &header.table;
    if let Some(earlier) = headers.iter().find(|earlier| earlier.table == *table) {
        let problem = format!("table `[{table}]` appears twice, also on line {}", earlier.line);
        let fix = "write each table once, with all its keys below its header";
        return Err(ConfigError::new(Reason::Duplicate, place, &problem, Fix(fix)));
    }
    if let Some(entry) =
        entries.iter().find(|entry| Table(table).defined_by(&entry.name, Table(&entry.table)))
    {
        let problem =
            format!("table `[{table}]` is already defined by `{}` at {}", entry.name, entry.place);
        let fix = "write a table's keys below one header or as dotted keys, not both";
        return Err(ConfigError::new(Reason::Duplicate, place, &problem, Fix(fix)));
    }
    assert!(headers.iter().all(|earlier| earlier.line < header.line), "headers come in line order");
    Ok(())
}

/// Refuses an entry whose key the file already sets, or that defines a table that has a header.
fn parse_file_entry_check(
    entry: &Entry<'_>,
    entries: &[Entry<'_>],
    headers: &[Header],
) -> Result<(), ConfigError> {
    assert!(matches!(entry.place, Place::Line { .. }), "override_apply checks the overrides");
    if let Some(earlier) = entries.iter().find(|earlier| earlier.name == entry.name) {
        let problem = format!("`{}` is set twice, also at {}", entry.name, earlier.place);
        return Err(ConfigError::new(
            Reason::Duplicate,
            entry.place,
            &problem,
            Fix("remove one of the two"),
        ));
    }
    if let Some(header) = headers
        .iter()
        .find(|header| Table(&header.table).reopened_by(&entry.name, Table(&entry.table)))
    {
        let problem = format!(
            "`{}` redefines a table that the header `[{}]` on line {} already created",
            entry.name, header.table, header.line,
        );
        let fix = "write a table's keys below one header or as dotted keys, not both";
        return Err(ConfigError::new(Reason::Duplicate, entry.place, &problem, Fix(fix)));
    }
    if !entry.table.is_empty() {
        assert!(Table(&entry.table).holds(&entry.name), "an entry lies in its header's table");
    }
    Ok(())
}

/// Whether no two entries share a name.
fn names_unique(entries: &[Entry<'_>]) -> bool {
    let mut names = entries.iter().enumerate();
    names.all(|(position, entry)| {
        entries.iter().skip(position + 1).all(|other| other.name != entry.name)
    })
}

/// Reads a table header from the text after its `[`, and returns the table's dotted path.
fn parse_header(text: &str, place: Place<'_>) -> Result<String, ConfigError> {
    if text.starts_with('[') {
        let problem = "arrays of tables, `[[name]]`, are not in nami's subset of TOML";
        let fix = "write one `[table]` per table";
        return Err(ConfigError::new(Reason::Syntax, place, problem, Fix(fix)));
    }
    let Some((inside, after)) = text.split_once(']') else {
        let fix = "close the header with `]`, as in `[time]`";
        return Err(ConfigError::new(
            Reason::Syntax,
            place,
            "the table header has no `]`",
            Fix(fix),
        ));
    };
    rest_check(after, place)?;
    let table = dotted_key(inside, place)?;
    assert!(!table.is_empty(), "a dotted key has at least one segment");
    assert!(!table.contains(BLANKS), "dotted_key trims the blanks around each segment");
    Ok(table)
}

/// Reads `key = value` into the dotted key, relative to its table, and the value.
fn parse_assignment(content: &str, place: Place<'_>) -> Result<(String, Value), ConfigError> {
    assert!(!content.starts_with(BLANKS), "parse_file trims the start of the line");
    let Some((key_text, value_text)) = content.split_once('=') else {
        let problem = format!("`{}` is not a line nami reads", echo(content));
        let fix = "write `key = value`, a `[table]` header, a `#` comment or a blank line";
        return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
    };
    let key = dotted_key(key_text, place)?;
    let (value, rest) = parse_value(value_text, place)?;
    rest_check(rest, place)?;
    assert!(key.split('.').all(bare_key_holds), "a key is bare keys joined by dots");
    Ok((key, value))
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
    let name = dotted_key(key_text, place)?;
    let (value, rest) = parse_value(value_text, place)?;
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

/// Reads a key made of bare keys joined by dots, with blanks around each, into its dotted path.
fn dotted_key(text: &str, place: Place<'_>) -> Result<String, ConfigError> {
    let mut name = String::new();
    for segment in text.split('.') {
        let bare = segment.trim_matches(BLANKS);
        if !bare_key_holds(bare) {
            let problem = format!("`{}` is not a key nami reads", echo(text.trim()));
            let fix = "write bare keys of `A-Z`, `a-z`, `0-9`, `_` and `-`, joined by dots, \
                       without quotes";
            return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(bare);
    }
    assert!(!name.is_empty(), "a key that passed the check is not empty");
    assert!(name.split('.').all(bare_key_holds), "a key is bare keys joined by dots");
    Ok(name)
}

/// Checks that what follows a value or a header is blank or a comment.
fn rest_check(rest: &str, place: Place<'_>) -> Result<(), ConfigError> {
    assert!(!rest.contains('\n'), "the rest lies on one line of the file");
    let content = rest.trim_start_matches(BLANKS);
    if content.is_empty() || content.starts_with('#') {
        return Ok(());
    }
    let problem = format!("`{}` is left over at the end of the line", echo(content));
    let fix = "write one `key = value` per line, and start a comment with `#`";
    Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)))
}

/// Reads the value at the start of `text`, and returns it with the text that follows it.
fn parse_value<'text>(
    text: &'text str,
    place: Place<'_>,
) -> Result<(Value, &'text str), ConfigError> {
    let content = text.trim_start_matches(BLANKS);
    if content.starts_with("\"\"\"") || content.starts_with("'''") {
        let fix = "write the string on one line, with `\\n` for a line break";
        let problem = "multi-line strings are not in nami's subset of TOML";
        return Err(ConfigError::new(Reason::Syntax, place, problem, Fix(fix)));
    }
    if let Some(after) = content.strip_prefix('"') {
        return parse_basic_string(after, place);
    }
    if let Some(after) = content.strip_prefix('\'') {
        return parse_literal_string(after, place);
    }
    if content.starts_with(['[', '{']) {
        let problem = "arrays and inline tables are not in nami's subset of TOML";
        let fix = "give each value its own key";
        return Err(ConfigError::new(Reason::Syntax, place, problem, Fix(fix)));
    }
    let end = content.find([' ', '\t', '#']).unwrap_or(content.len());
    let (token, rest) = content.split_at(end);
    let value = parse_scalar(token, place)?;
    assert!(!token.is_empty(), "parse_scalar refuses an empty value");
    if !rest.is_empty() {
        assert!(rest.starts_with([' ', '\t', '#']), "the token ends at a blank or a `#`");
    }
    Ok((value, rest))
}

/// Reads a basic string from the text after its opening `"`.
fn parse_basic_string<'text>(
    text: &'text str,
    place: Place<'_>,
) -> Result<(Value, &'text str), ConfigError> {
    let mut characters = text.chars();
    let mut string = String::new();
    let mut escaped = false;
    let mut closed = false;
    for character in characters.by_ref() {
        if escaped {
            string.push(escape_resolve(character, place)?);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            closed = true;
            break;
        } else {
            control_check(character, place)?;
            string.push(character);
        }
    }
    if !closed {
        let fix = "close the string with `\"` on the same line";
        return Err(ConfigError::new(
            Reason::Syntax,
            place,
            "a string has no closing `\"`",
            Fix(fix),
        ));
    }
    assert!(!escaped, "a closed string ends outside an escape");
    assert!(text_holds(&string), "control_check and escape_resolve admit only tab and line break");
    Ok((Value::Text(string.into_boxed_str()), characters.as_str()))
}

/// Reads a literal string, without escapes, from the text after its opening `'`.
fn parse_literal_string<'text>(
    text: &'text str,
    place: Place<'_>,
) -> Result<(Value, &'text str), ConfigError> {
    let Some((string, rest)) = text.split_once('\'') else {
        let fix = "close the string with `'` on the same line";
        return Err(ConfigError::new(
            Reason::Syntax,
            place,
            "a string has no closing `'`",
            Fix(fix),
        ));
    };
    for character in string.chars() {
        control_check(character, place)?;
    }
    assert!(text_holds(string), "control_check refused the other control characters");
    assert!(text.len() > string.len(), "the closing quote follows the string");
    Ok((Value::Text(string.into()), rest))
}

/// Resolves the character after a `\` in a basic string.
fn escape_resolve(character: char, place: Place<'_>) -> Result<char, ConfigError> {
    let resolved = match character {
        '\\' => '\\',
        '"' => '"',
        'n' => '\n',
        't' => '\t',
        other => {
            let problem =
                format!("the escape `\\{}` is not in nami's subset", other.escape_debug());
            let fix = "write `\\\\`, `\\\"`, `\\n` or `\\t`, or the character itself";
            return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
        }
    };
    assert!(
        matches!(resolved, '\\' | '"' | '\n' | '\t'),
        "an escape resolves to a character that `Value`'s Display escapes again",
    );
    Ok(resolved)
}

/// Refuses a control character in a string, other than tab: every Unicode control character,
/// which is more than TOML refuses, since TOML allows U+0080 to U+009F.
fn control_check(character: char, place: Place<'_>) -> Result<(), ConfigError> {
    if character.is_control() && character != '\t' {
        let problem =
            format!("a string holds the control character `{}`", character.escape_debug());
        let fix = "remove it, or write a line break as `\\n` in double quotes";
        return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
    }
    if character.is_control() {
        assert_eq!(character, '\t', "tab is the one control character a string may hold");
    }
    Ok(())
}

/// Reads a value that is not a string: a boolean, an integer or a float.
fn parse_scalar(token: &str, place: Place<'_>) -> Result<Value, ConfigError> {
    assert!(!token.contains([' ', '\t', '#']), "parse_value cuts the token at a blank or a `#`");
    let value = match token {
        "true" => Value::Boolean(true),
        "false" => Value::Boolean(false),
        "inf" | "+inf" => Value::Float(f64::INFINITY),
        "-inf" => Value::Float(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => {
            let fix = "write a number: NaN is always a bug (ADR-0005)";
            return Err(ConfigError::new(Reason::Syntax, place, "`nan` is not allowed", Fix(fix)));
        }
        _ if token.contains(['.', 'e', 'E']) && float_grammar_holds(token) => {
            parse_float(token, place)?
        }
        _ if integer_grammar_holds(token) => parse_integer(token, place)?,
        _ => {
            let problem = format!("`{}` is not a value nami reads", echo(token));
            let fix = "write a string in quotes, a decimal integer, a float with a decimal point \
                       or an exponent, `true` or `false`; underscores, other bases and dates \
                       are not in nami's subset";
            return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
        }
    };
    // `inf` and `-inf` are read, so that a range error can name them; any other float is finite.
    if let Value::Float(float) = value
        && !float.is_infinite()
    {
        assert!(float.is_finite(), "NaN is always a bug (ADR-0005)");
    }
    Ok(value)
}

/// Converts a token of the integer grammar into an integer, refusing one beyond `i64`.
fn parse_integer(token: &str, place: Place<'_>) -> Result<Value, ConfigError> {
    assert!(integer_grammar_holds(token), "the caller checked the grammar");
    let Ok(integer) = token.parse::<i64>() else {
        let problem = format!("`{token}` does not fit in a 64-bit integer");
        let fix = "write an integer from -9223372036854775808 to 9223372036854775807";
        return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
    };
    if integer < 0 {
        assert!(token.starts_with('-'), "a negative integer is written with a minus");
    }
    Ok(Value::Integer(integer))
}

/// Converts a token of the float grammar into a float, refusing one beyond the finite `f64`s.
fn parse_float(token: &str, place: Place<'_>) -> Result<Value, ConfigError> {
    assert!(float_grammar_holds(token), "the caller checked the grammar");
    // The standard library rounds correctly, so the same text gives the same bits everywhere.
    let parsed = token.parse::<f64>().expect("float_grammar_holds admits only floats that parse");
    let Some(float) = parsed.is_finite().then_some(parsed) else {
        let problem = format!("`{token}` is beyond the range of a 64-bit float");
        let fix = "write a float of magnitude at most 1.7976931348623157e308";
        return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
    };
    // A literal that is not zero must not read as zero: that would change the value silently.
    let mantissa = token.split(['e', 'E']).next().unwrap_or(token);
    let digit_nonzero = mantissa.contains(|character: char| matches!(character, '1'..='9'));
    if digit_nonzero && float.abs() <= 0.0 {
        let problem =
            format!("`{token}` is below the smallest 64-bit float and would read as zero");
        let fix = "write a float of magnitude at least 5e-324, or write zero as `0.0`";
        return Err(ConfigError::new(Reason::Syntax, place, &problem, Fix(fix)));
    }
    if float.is_sign_positive() {
        assert!(!token.starts_with('-'), "a float written with a minus reads as negative");
    }
    if float.is_sign_negative() {
        assert!(token.starts_with('-'), "a negative float is written with a minus");
    }
    Ok(Value::Float(float))
}

/// Whether `token` is a decimal integer: an optional sign, then `0` or digits without a
/// leading zero.
fn integer_grammar_holds(token: &str) -> bool {
    let unsigned = token.strip_prefix(['+', '-']).unwrap_or(token);
    digits_hold(unsigned) && (unsigned == "0" || !unsigned.starts_with('0'))
}

/// Whether `token` is a float: an integer part, then a fraction, an exponent or both.
fn float_grammar_holds(token: &str) -> bool {
    let (mantissa, exponent) = match token.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (token, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let exponent_holds = exponent
        .is_none_or(|digits| digits_hold(digits.strip_prefix(['+', '-']).unwrap_or(digits)));
    let has_fraction_or_exponent = fraction.is_some() || exponent.is_some();
    let holds = integer_grammar_holds(whole)
        && fraction.is_none_or(digits_hold)
        && exponent_holds
        && has_fraction_or_exponent;
    if holds {
        assert!(!integer_grammar_holds(token), "a float is never also an integer");
        assert!(token.contains(['.', 'e', 'E']), "a float has a fraction or an exponent");
    }
    holds
}

/// Whether `text` is one or more ASCII digits.
fn digits_hold(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|character| character.is_ascii_digit())
}

/// Checks the entry's value against its key's kind, and returns it.
fn resolve(key: &Key, entry: &Entry<'_>) -> Result<Value, ConfigError> {
    assert_eq!(key.name, entry.name, "an entry is resolved against its own key");
    // `parse_scalar` reads `inf` and `-inf`; any other float it gives is finite.
    if let Value::Float(float) = entry.value
        && !float.is_infinite()
    {
        assert!(float.is_finite(), "parse_scalar refuses NaN (ADR-0005)");
    }
    let Wording { expectation, fix } = key.kind.wording();
    if !key.kind.type_holds(&entry.value) {
        let found = entry.value.description();
        let problem = format!("`{}` is {found}, but must be {expectation}", key.name);
        return Err(ConfigError::new(Reason::WrongType, entry.place, &problem, Fix(fix)));
    }
    if !key.kind.range_holds(&entry.value) {
        let problem = format!("`{}` = {} is not {expectation}", key.name, entry.value);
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

/// The error for a key that has no value. It names the line to add and where, checked with the
/// table rules that `parse_file` applies (not its line limit): below the header of the innermost
/// table that holds the key, or else before the first header; when that line would define a table
/// that a header defines too, a header for the key's own table at the end of the file; and when
/// neither is valid, only the line.
fn missing_error(file: &str, key: &Key, headers: &[Header], entries: &[Entry<'_>]) -> ConfigError {
    assert!(!entries.iter().any(|entry| entry.name == key.name), "the key has no entry");
    let expectation = key.kind.wording().expectation;
    let innermost = headers
        .iter()
        .filter(|header| Table(&header.table).holds(key.name))
        .max_by_key(|header| header.table.len());
    let outer = Table(innermost.map_or("", |header| header.table.as_str()));
    let line_outer = innermost.map_or(0, |header| header.line);
    // The headers above the line come before it in the file, and the others after it.
    let line_valid = headers.iter().all(|header| {
        let table = Table(&header.table);
        if header.line <= line_outer {
            !table.reopened_by(key.name, outer)
        } else {
            !table.defined_by(key.name, outer)
        }
    });
    let (table, leaf) = name_split(key.name);
    let header_valid = !table.is_empty()
        && !entries.iter().any(|entry| Table(table).defined_by(&entry.name, Table(&entry.table)));
    let relative = table_relative(outer, key.name);
    let (place, fix) = match innermost {
        Some(header) if line_valid => {
            let fix = format!("add `{relative} = ` and {expectation} below this header");
            (Place::Line { file, line: header.line }, fix)
        }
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
            let fix = format!("add `{} = ` and {expectation} where TOML allows it", key.name);
            (Place::File { file }, fix)
        }
    };
    let problem = format!("`{}` ({}) is missing", key.name, key.meaning);
    assert!(!key.meaning.is_empty(), "schema_assert checked the meaning");
    assert!(fix.contains(leaf), "the fix names the key to add");
    ConfigError::new(Reason::Missing, place, &problem, Fix(&fix))
}

/// The key `name` relative to `outer`, the table of the header it is written below.
fn table_relative<'name>(outer: Table<'_>, name: &'name str) -> &'name str {
    if outer.0.is_empty() {
        return name;
    }
    let prefix = format!("{}.", outer.0);
    let relative = name.strip_prefix(prefix.as_str()).expect("the header's table holds the key");
    assert!(!relative.is_empty(), "a key holds a segment below its table");
    relative
}

#[cfg(test)]
mod tests {
    use super::{Config, ConfigError, Input, Key, Kind, Reason, echo};

    /// A problem's schema with a key of every kind.
    const SCHEMA: &[Key] = &[
        Key { name: "name", kind: Kind::Text, meaning: "the run's name" },
        Key { name: "mesh.axis", kind: Kind::Text, meaning: "the axis of the block" },
        Key { name: "mesh.cells", kind: Kind::Cells, meaning: "cells along the axis" },
        Key { name: "advection.speed", kind: Kind::Speed, meaning: "the advection speed a" },
        Key { name: "time.courant", kind: Kind::Courant, meaning: "the Courant number ν" },
        Key { name: "time.end", kind: Kind::Float, meaning: "the time the run ends at" },
        Key { name: "output.steps", kind: Kind::Integer, meaning: "steps between outputs" },
        Key { name: "output.enabled", kind: Kind::Boolean, meaning: "whether to write outputs" },
    ];

    /// A schema with keys three and four segments deep, for the innermost header of a missing
    /// key and for tables that a header creates on its way.
    const NESTED: &[Key] = &[
        Key { name: "a.b.c", kind: Kind::Integer, meaning: "a nested key" },
        Key { name: "a.d", kind: Kind::Integer, meaning: "a key beside it" },
        Key { name: "a.b.x.k", kind: Kind::Integer, meaning: "a deeper key" },
    ];

    /// A schema in which dotted keys create the table of a missing key, for the fix that
    /// names its line.
    const DOTTED: &[Key] = &[
        Key { name: "a.b.c", kind: Kind::Integer, meaning: "a nested key" },
        Key { name: "a.b.y", kind: Kind::Integer, meaning: "a key beside it" },
        Key { name: "a.b.x.k", kind: Kind::Integer, meaning: "a deeper key" },
        Key { name: "a.x.k", kind: Kind::Integer, meaning: "a key in another table" },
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
            Key { name: "name", kind: Kind::Text, meaning: "the run's name" },
            Key { name: "mesh cells", kind: Kind::Cells, meaning: "cells along the axis" },
        ];
        schema_refused(SPACED);
    }

    // Goal: every schema key says what it means, for the error that reports it missing.
    // Method: a well-formed key with an empty meaning.
    #[test]
    #[should_panic(expected = "schema key `mesh.cells` must say what it means")]
    fn a_schema_key_without_a_meaning_panics() {
        const SILENT: &[Key] = &[
            Key { name: "name", kind: Kind::Text, meaning: "the run's name" },
            Key { name: "mesh.cells", kind: Kind::Cells, meaning: "" },
        ];
        schema_refused(SILENT);
    }

    // Goal: a schema lists each key once. Method: the same key twice, apart, with another key
    // between them.
    #[test]
    #[should_panic(expected = "a schema lists each key once")]
    fn a_schema_key_listed_twice_panics() {
        const TWICE: &[Key] = &[
            Key { name: "mesh.cells", kind: Kind::Cells, meaning: "cells along the axis" },
            Key { name: "name", kind: Kind::Text, meaning: "the run's name" },
            Key { name: "mesh.cells", kind: Kind::Cells, meaning: "cells along the axis" },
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
            Key { name: "mesh", kind: Kind::Text, meaning: "the mesh's name" },
            Key { name: "mesh.cells", kind: Kind::Cells, meaning: "cells along the axis" },
        ];
        schema_refused(TABLE_FIRST);
    }

    // Goal: as above, with the key `mesh` listed after `mesh.cells`.
    #[test]
    #[should_panic(expected = "`mesh` cannot be a table")]
    fn a_schema_key_after_a_key_of_its_table_panics() {
        const TABLE_LAST: &[Key] = &[
            Key { name: "mesh.cells", kind: Kind::Cells, meaning: "cells along the axis" },
            Key { name: "mesh", kind: Kind::Text, meaning: "the mesh's name" },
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
}
