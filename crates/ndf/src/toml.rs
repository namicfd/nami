//! The subset of TOML that nami reads: the text of the solver's configuration and of every
//! `.ndf` index, read by this one parser (ADR-20261217-0003, point 9).
//!
//! [`parse`] reads a text into a [`Document`]: its table headers and its keys, each with its
//! line, in file order. It refuses text outside the subset, and a key or a table that the text
//! defines twice, as TOML does, and checks nothing against a schema. That is the reader's work:
//! the solver's configuration refuses every key that its schema does not list
//! (`solver::config`), and an index reader asks for the keys it knows with [`Document::entry`]
//! and ignores the others (ADR-20261217-0001, point 6). [`parse_key`] and [`parse_value`] read
//! one key or one value alone, as the command line's `--set` gives them.
//!
//! The subset:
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
//! is always a bug (ADR-0005), a float literal that is not zero but would read as zero, a
//! table that both a header and dotted keys define, and a name that has a value and is a table
//! too, as TOML refuses both. `inf` is read only so that a reader's range error can name it.
//!
//! A [`Value`] displays as the subset reads it back, bit for bit, so writers format their text
//! with it.

use core::fmt;
use core::fmt::Write as _;
use core::ops::RangeInclusive;

/// The most lines a text may hold: a limit on the parser's loop.
pub const LINES_MAX: u32 = 10_000;

/// The whitespace of TOML: space and tab.
pub const BLANKS: [char; 2] = [' ', '\t'];

/// A value as the text wrote it: one of the four types of the subset.
#[derive(Clone, Debug)]
pub enum Value {
    /// A string, without its quotes, with its escapes resolved.
    Text(Box<str>),
    /// A decimal integer.
    Integer(i64),
    /// A float that is not NaN.
    Float(f64),
    /// `true` or `false`.
    Boolean(bool),
}

/// A text of the subset, read: its table headers and its keys, each list in file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// The `[table]` headers, the headers of empty tables included.
    pub headers: Box<[Header]>,
    /// The `key = value` lines, each key once.
    pub entries: Box<[Entry]>,
}

/// A `[table]` header of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// The table's dotted path.
    pub table: String,
    /// The header's line, counted from one.
    pub line: u32,
}

/// A `key = value` line of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The full dotted path: the table, then the key.
    pub name: String,
    /// The value.
    pub value: Value,
    /// The line, counted from one.
    pub line: u32,
    /// The table of the header it was written below: empty outside any table. The rest of its
    /// dotted key defines tables the way dotted keys do in TOML.
    pub table: String,
}

/// A text that nami's subset of TOML refuses, in parts that a reader puts after the place it
/// names: the file and the line, or the `--set` that gave the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// What is wrong, for code that reacts to it.
    pub kind: ErrorKind,
    /// The line that holds the problem, counted from one: `None` when no line does, for a text
    /// with too many lines and for what [`parse_key`] and [`parse_value`] read alone.
    pub line: Option<u32>,
    /// What is wrong, in words, on one line.
    pub problem: Box<str>,
    /// How to fix it, on one line.
    pub fix: &'static str,
}

/// What is wrong with a refused text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The text is not in nami's subset of TOML.
    Syntax,
    /// A key or a table is written twice.
    ///
    /// A table that both a header and dotted keys define counts as written twice, and so does a
    /// name that has a value and is a table too.
    Duplicate,
}

/// The text that [`parse`] reads, and the name of its file, named fields so that the two
/// strings cannot be swapped.
#[derive(Clone, Copy, Debug)]
pub struct Source<'text> {
    /// The file's name, as the errors print it.
    pub file: &'text str,
    /// The file's contents.
    pub text: &'text str,
}

/// The dotted path of a table, as a type of its own so that it cannot be mixed up with the
/// name of a key.
#[derive(Clone, Copy, Debug)]
pub struct Table<'name>(pub &'name str);

impl Value {
    /// The value's type in words, as an error prints it: "a string", "an integer", "a float"
    /// or "a boolean".
    #[must_use]
    pub fn description(&self) -> &'static str {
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
        // #[gamma::skip(cond.always_false, reason = "equal values always share a type")]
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

/// The user's `text` as a message quotes it: on one line, and read as the user wrote it.
///
/// Each control character is escaped as `char::escape_debug` writes it, so that the message
/// stays one line, and each character of `ECHO_ESCAPED` as `\u{...}`, so that a
/// text-direction override or isolate (U+202E, U+2066..U+2069) or an invisible character
/// (U+200B) cannot make the message read as other text than the user's. Everything else is
/// as written: quotes, backslashes, and the combining marks of a decomposed accent in a path,
/// which `escape_debug` would escape too. The configuration's text, the command line's
/// arguments, paths and the output directory are the user's, and a string of a damaged index
/// may hold a line break or a format character. This parser, the index's reader (`crate::index`)
/// and the solver's `config`, `cli`, `output` and `restart` quote them through this function,
/// but for some values of the configuration, which the solver quotes with `{:?}`: that escapes
/// quotes and backslashes too.
#[must_use]
pub fn echo(text: &str) -> String {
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
    // #[gamma::skip(cond.always_false, reason = "the loop pushes the others as written")]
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
#[must_use]
pub fn text_holds(text: &str) -> bool {
    text.chars().all(|character| !character.is_control() || matches!(character, '\t' | '\n'))
}

impl Table<'_> {
    /// Whether this table holds the key or table `name`, as `time` holds `time.end`.
    #[must_use]
    pub fn holds(self, name: &str) -> bool {
        name.strip_prefix(self.0).is_some_and(|rest| rest.starts_with('.'))
    }

    /// Whether the key `name`, written below the header of `outer` before this table's header,
    /// defines the table as well, which the header may not: as a key of that name or of a table
    /// that holds it, or as a table that the dotted part of the key creates. TOML refuses all
    /// three.
    #[must_use]
    pub fn defined_by(self, name: &str, outer: Table<'_>) -> bool {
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
    #[must_use]
    pub fn reopened_by(self, name: &str, outer: Table<'_>) -> bool {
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
#[must_use]
pub fn bare_key_holds(segment: &str) -> bool {
    !segment.is_empty() && segment.chars().all(bare_key_character_holds)
}

/// Whether `character` may stand in a bare key.
fn bare_key_character_holds(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
}

/// Splits a dotted name into its table and its last segment; a key outside any table has the
/// empty table.
#[must_use]
pub fn name_split(name: &str) -> (&str, &str) {
    let (table, leaf) = name.rsplit_once('.').unwrap_or(("", name));
    assert!(!leaf.is_empty(), "a name ends in a key");
    assert!(!leaf.contains('.'), "the last segment holds no dot");
    (table, leaf)
}

impl Document {
    /// The entry of the key `name`, its full dotted path, if the text sets it. A lenient reader
    /// asks for the keys it knows and ignores the others.
    #[must_use]
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        assert!(name.split('.').all(bare_key_holds), "a key is bare keys joined by dots");
        let found = self.entries.iter().find(|entry| entry.name == name);
        if let Some(entry) = found {
            assert!((1..=LINES_MAX).contains(&entry.line), "an entry lies on a line of the text");
        }
        found
    }
}

impl Error {
    /// An error of `kind` that no line holds yet.
    fn new(kind: ErrorKind, problem: &str, fix: &'static str) -> Self {
        assert!(!problem.is_empty(), "an error says what is wrong");
        assert!(!fix.is_empty(), "an error names the fix (ADR-0041)");
        assert!(!problem.contains('\n'), "a problem is one line (ADR-0041)");
        assert!(!fix.contains('\n'), "a fix is one line (ADR-0041)");
        Self { kind, line: None, problem: problem.into(), fix }
    }

    /// The error, held by the line `line` of the text.
    fn on_line(self, line: u32) -> Self {
        assert!(self.line.is_none(), "an error is given its line once");
        assert!((1..=LINES_MAX).contains(&line), "lines count from one, up to the limit");
        Self { line: Some(line), ..self }
    }
}

/// Reads the text of `source` into its headers and entries, refusing text outside the subset
/// and a key or a table defined twice.
///
/// The file's name appears in the problems that point at an earlier key's line, as in `also at
/// run.toml:16`; those that point at an earlier header name only its line. The error's own
/// place, its line in [`Error::line`], is for the caller to write.
///
/// # Errors
///
/// An [`Error`] for the first problem found: more than [`LINES_MAX`] lines, a line outside the
/// subset, or a key or a table defined twice.
pub fn parse(source: Source<'_>) -> Result<Document, Error> {
    let Source { file, text } = source;
    assert!(!file.is_empty(), "the file needs a name for the errors to print");
    let mut entries: Vec<Entry> = Vec::new();
    let mut headers: Vec<Header> = Vec::new();
    let mut line: u32 = 0;
    for line_text in text.lines() {
        if line == LINES_MAX {
            let problem = format!("the file holds more than {LINES_MAX} lines");
            let fix = "shorten it: a configuration lists parameters, not data";
            return Err(Error::new(ErrorKind::Syntax, &problem, fix));
        }
        line += 1;
        let content = line_text.trim_start_matches(BLANKS);
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        if let Some(header_text) = content.strip_prefix('[') {
            let table = parse_header(header_text).map_err(|error| error.on_line(line))?;
            let header = Header { table, line };
            header_check(file, &header, &headers, &entries).map_err(|error| error.on_line(line))?;
            headers.push(header);
        } else {
            let table = headers.last().map_or("", |header| header.table.as_str());
            let (key, value) = parse_assignment(content).map_err(|error| error.on_line(line))?;
            let name = if table.is_empty() { key } else { format!("{table}.{key}") };
            let entry = Entry { name, value, line, table: table.to_owned() };
            entry_check(file, &entry, &entries, &headers).map_err(|error| error.on_line(line))?;
            entries.push(entry);
        }
    }
    assert!(line <= LINES_MAX, "the loop stops at the line limit");
    assert!(names_unique(&entries), "the loop refuses a key written twice");
    assert!(
        headers.iter().all(|header| (1..=line).contains(&header.line)),
        "every header lies on a line of the file",
    );
    Ok(Document { headers: headers.into_boxed_slice(), entries: entries.into_boxed_slice() })
}

/// Refuses a header whose table the file already defines: by an earlier header, or by a key of
/// that name or the dotted keys of an earlier line.
fn header_check(
    file: &str,
    header: &Header,
    headers: &[Header],
    entries: &[Entry],
) -> Result<(), Error> {
    assert!(!header.table.is_empty(), "parse_header refuses an empty table");
    assert!(header.line >= 1, "a header is a line of the file, counted from one");
    let table = &header.table;
    if let Some(earlier) = headers.iter().find(|earlier| earlier.table == *table) {
        let problem = format!("table `[{table}]` appears twice, also on line {}", earlier.line);
        let fix = "write each table once, with all its keys below its header";
        return Err(Error::new(ErrorKind::Duplicate, &problem, fix));
    }
    if let Some(entry) =
        entries.iter().find(|entry| Table(table).defined_by(&entry.name, Table(&entry.table)))
    {
        let problem = format!(
            "table `[{table}]` is already defined by `{}` at {}:{}",
            entry.name,
            echo(file),
            entry.line,
        );
        let fix = "write a table's keys below one header or as dotted keys, not both";
        return Err(Error::new(ErrorKind::Duplicate, &problem, fix));
    }
    assert!(headers.iter().all(|earlier| earlier.line < header.line), "headers come in line order");
    Ok(())
}

/// Refuses an entry whose key the file already sets, that makes a table of an earlier key or
/// gives a value to a table that an earlier key made, or that defines a table that has a header.
fn entry_check(
    file: &str,
    entry: &Entry,
    entries: &[Entry],
    headers: &[Header],
) -> Result<(), Error> {
    assert!(entry.line >= 1, "an entry is a line of the file, counted from one");
    if let Some(earlier) = entries.iter().find(|earlier| earlier.name == entry.name) {
        let problem =
            format!("`{}` is set twice, also at {}:{}", entry.name, echo(file), earlier.line);
        return Err(Error::new(ErrorKind::Duplicate, &problem, "remove one of the two"));
    }
    value_or_table_check(file, entry, entries)?;
    if let Some(header) = headers
        .iter()
        .find(|header| Table(&header.table).reopened_by(&entry.name, Table(&entry.table)))
    {
        let problem = format!(
            "`{}` redefines a table that the header `[{}]` on line {} already created",
            entry.name, header.table, header.line,
        );
        let fix = "write a table's keys below one header or as dotted keys, not both";
        return Err(Error::new(ErrorKind::Duplicate, &problem, fix));
    }
    if !entry.table.is_empty() {
        assert!(Table(&entry.table).holds(&entry.name), "an entry lies in its header's table");
    }
    Ok(())
}

/// Refuses an entry whose name lies below an earlier entry's, or an earlier entry's below its
/// own: the outer name would be both a value and a table.
fn value_or_table_check(file: &str, entry: &Entry, entries: &[Entry]) -> Result<(), Error> {
    let Entry { name, .. } = entry;
    assert!(!name.is_empty(), "parse_key refuses an empty key");
    assert!(entries.iter().all(|earlier| earlier.name != *name), "entry_check compared the names");
    let below = |earlier: &Entry| Table(&earlier.name).holds(name);
    let above = |earlier: &Entry| Table(name).holds(&earlier.name);
    let Some(earlier) = entries.iter().find(|earlier| below(earlier) || above(earlier)) else {
        return Ok(());
    };
    let conflict = if below(earlier) {
        format!("`{name}` lies below `{}`, which has a value at", earlier.name)
    } else {
        format!("`{name}` is already a table, defined by `{}` at", earlier.name)
    };
    let problem = format!("{conflict} {}:{}", echo(file), earlier.line);
    let fix = "rename or remove one of the two, since a name is either a value or a table";
    Err(Error::new(ErrorKind::Duplicate, &problem, fix))
}

/// Whether no two entries share a name.
fn names_unique(entries: &[Entry]) -> bool {
    let mut names = entries.iter().enumerate();
    names.all(|(position, entry)| {
        entries.iter().skip(position + 1).all(|other| other.name != entry.name)
    })
}

/// Reads a table header from the text after its `[`, and returns the table's dotted path.
fn parse_header(text: &str) -> Result<String, Error> {
    if text.starts_with('[') {
        let problem = "arrays of tables, `[[name]]`, are not in nami's subset of TOML";
        let fix = "write one `[table]` per table";
        return Err(Error::new(ErrorKind::Syntax, problem, fix));
    }
    let Some((inside, after)) = text.split_once(']') else {
        let fix = "close the header with `]`, as in `[time]`";
        return Err(Error::new(ErrorKind::Syntax, "the table header has no `]`", fix));
    };
    rest_check(after)?;
    let table = parse_key(inside)?;
    assert!(!table.is_empty(), "a dotted key has at least one segment");
    assert!(!table.contains(BLANKS), "parse_key trims the blanks around each segment");
    Ok(table)
}

/// Reads `key = value` into the dotted key, relative to its table, and the value.
fn parse_assignment(content: &str) -> Result<(String, Value), Error> {
    assert!(!content.starts_with(BLANKS), "parse trims the start of the line");
    let Some((key_text, value_text)) = content.split_once('=') else {
        let problem = format!("`{}` is not a line nami reads", echo(content));
        let fix = "write `key = value`, a `[table]` header, a `#` comment or a blank line";
        return Err(Error::new(ErrorKind::Syntax, &problem, fix));
    };
    let key = parse_key(key_text)?;
    let (value, rest) = parse_value(value_text)?;
    rest_check(rest)?;
    assert!(key.split('.').all(bare_key_holds), "a key is bare keys joined by dots");
    Ok((key, value))
}

/// Reads a key made of bare keys joined by dots, with blanks around each, into its dotted path.
///
/// # Errors
///
/// An [`Error`] without a line when a segment is no bare key, as a quoted key is not.
pub fn parse_key(text: &str) -> Result<String, Error> {
    let mut name = String::new();
    for segment in text.split('.') {
        let bare = segment.trim_matches(BLANKS);
        if !bare_key_holds(bare) {
            let problem = format!("`{}` is not a key nami reads", echo(text.trim()));
            let fix = "write bare keys of `A-Z`, `a-z`, `0-9`, `_` and `-`, joined by dots, \
                       without quotes";
            return Err(Error::new(ErrorKind::Syntax, &problem, fix));
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(bare);
    }
    assert!(!name.is_empty(), "a key that passed the check is not empty");
    assert!(name.split('.').all(bare_key_holds), "a key is bare keys joined by dots");
    assert!(!name.contains(BLANKS), "the blanks around each segment are trimmed");
    Ok(name)
}

/// Checks that what follows a value or a header is blank or a comment.
fn rest_check(rest: &str) -> Result<(), Error> {
    assert!(!rest.contains('\n'), "the rest lies on one line of the file");
    let content = rest.trim_start_matches(BLANKS);
    if content.is_empty() || content.starts_with('#') {
        return Ok(());
    }
    assert!(!content.starts_with(BLANKS), "the leftover is named from its first character");
    let problem = format!("`{}` is left over at the end of the line", echo(content));
    let fix = "write one `key = value` per line, and start a comment with `#`";
    Err(Error::new(ErrorKind::Syntax, &problem, fix))
}

/// Reads the value at the start of `text`, and returns it with the text that follows it.
///
/// # Errors
///
/// An [`Error`] without a line when the text starts with no value of the subset.
pub fn parse_value(text: &str) -> Result<(Value, &str), Error> {
    let content = text.trim_start_matches(BLANKS);
    if content.starts_with("\"\"\"") || content.starts_with("'''") {
        let fix = "write the string on one line, with `\\n` for a line break";
        let problem = "multi-line strings are not in nami's subset of TOML";
        return Err(Error::new(ErrorKind::Syntax, problem, fix));
    }
    if let Some(after) = content.strip_prefix('"') {
        return parse_basic_string(after);
    }
    if let Some(after) = content.strip_prefix('\'') {
        return parse_literal_string(after);
    }
    // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
    if content.starts_with(['[', '{']) {
        let problem = "arrays and inline tables are not in nami's subset of TOML";
        let fix = "give each value its own key";
        return Err(Error::new(ErrorKind::Syntax, problem, fix));
    }
    // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
    let end = content.find([' ', '\t', '#']).unwrap_or(content.len());
    let (token, rest) = content.split_at(end);
    let value = parse_scalar(token)?;
    assert!(!token.is_empty(), "parse_scalar refuses an empty value");
    // #[gamma::skip(cond.always_false, reason = "find ends the token at one of the three")]
    if !rest.is_empty() {
        assert!(rest.starts_with([' ', '\t', '#']), "the token ends at a blank or a `#`");
    }
    Ok((value, rest))
}

/// Reads a basic string from the text after its opening `"`.
fn parse_basic_string(text: &str) -> Result<(Value, &str), Error> {
    let mut characters = text.chars();
    let mut string = String::new();
    let mut escaped = false;
    let mut closed = false;
    for character in characters.by_ref() {
        if escaped {
            string.push(escape_resolve(character)?);
            // #[gamma::skip(assign_value.default, reason = "the default of bool is false")]
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            closed = true;
            break;
        } else {
            control_check(character)?;
            string.push(character);
        }
    }
    if !closed {
        let fix = "close the string with `\"` on the same line";
        return Err(Error::new(ErrorKind::Syntax, "a string has no closing `\"`", fix));
    }
    assert!(!escaped, "a closed string ends outside an escape");
    assert!(text_holds(&string), "control_check and escape_resolve admit only tab and line break");
    Ok((Value::Text(string.into_boxed_str()), characters.as_str()))
}

/// Reads a literal string, without escapes, from the text after its opening `'`.
fn parse_literal_string(text: &str) -> Result<(Value, &str), Error> {
    let Some((string, rest)) = text.split_once('\'') else {
        let fix = "close the string with `'` on the same line";
        return Err(Error::new(ErrorKind::Syntax, "a string has no closing `'`", fix));
    };
    for character in string.chars() {
        control_check(character)?;
    }
    assert!(text_holds(string), "control_check refused the other control characters");
    assert!(text.len() > string.len(), "the closing quote follows the string");
    Ok((Value::Text(string.into()), rest))
}

/// Resolves the character after a `\` in a basic string.
fn escape_resolve(character: char) -> Result<char, Error> {
    let resolved = match character {
        '\\' => '\\',
        '"' => '"',
        'n' => '\n',
        't' => '\t',
        other => {
            let problem =
                format!("the escape `\\{}` is not in nami's subset", other.escape_debug());
            let fix = "write `\\\\`, `\\\"`, `\\n` or `\\t`, or the character itself";
            return Err(Error::new(ErrorKind::Syntax, &problem, fix));
        }
    };
    assert!(
        matches!(resolved, '\\' | '"' | '\n' | '\t'),
        "an escape resolves to a character that `Value`'s Display escapes again",
    );
    assert_eq!(resolved == '\n', character == 'n', "only `\\n` resolves to a line break");
    Ok(resolved)
}

/// Refuses a control character in a string, other than tab: every Unicode control character,
/// which is more than TOML refuses, since TOML allows U+0080 to U+009F.
fn control_check(character: char) -> Result<(), Error> {
    if character.is_control() && character != '\t' {
        let problem =
            format!("a string holds the control character `{}`", character.escape_debug());
        let fix = "remove it, or write a line break as `\\n` in double quotes";
        return Err(Error::new(ErrorKind::Syntax, &problem, fix));
    }
    // #[gamma::skip(cond.always_false, reason = "every other one has returned above")]
    if character.is_control() {
        assert_eq!(character, '\t', "tab is the one control character a string may hold");
    }
    Ok(())
}

/// Reads a value that is not a string: a boolean, an integer or a float.
fn parse_scalar(token: &str) -> Result<Value, Error> {
    assert!(!token.contains([' ', '\t', '#']), "parse_value cuts the token at a blank or a `#`");
    let value = match token {
        "true" => Value::Boolean(true),
        "false" => Value::Boolean(false),
        "inf" | "+inf" => Value::Float(f64::INFINITY),
        "-inf" => Value::Float(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => {
            let fix = "write a number: NaN is always a bug (ADR-0005)";
            return Err(Error::new(ErrorKind::Syntax, "`nan` is not allowed", fix));
        }
        // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
        // #[gamma::skip(logical.and_remove_left, reason = "the float grammar implies it")]
        _ if token.contains(['.', 'e', 'E']) && float_grammar_holds(token) => parse_float(token)?,
        _ if integer_grammar_holds(token) => parse_integer(token)?,
        _ => {
            let problem = format!("`{}` is not a value nami reads", echo(token));
            let fix = "write a string in quotes, a decimal integer, a float with a decimal point \
                       or an exponent, `true` or `false`; underscores, other bases and dates \
                       are not in nami's subset";
            return Err(Error::new(ErrorKind::Syntax, &problem, fix));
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
fn parse_integer(token: &str) -> Result<Value, Error> {
    assert!(integer_grammar_holds(token), "the caller checked the grammar");
    let Ok(integer) = token.parse::<i64>() else {
        let problem = format!("`{token}` does not fit in a 64-bit integer");
        let fix = "write an integer from -9223372036854775808 to 9223372036854775807";
        return Err(Error::new(ErrorKind::Syntax, &problem, fix));
    };
    // #[gamma::skip(cond.always_false, literal.int_decrement, reason = "only a minus gives one")]
    if integer < 0 {
        assert!(token.starts_with('-'), "a negative integer is written with a minus");
    }
    Ok(Value::Integer(integer))
}

/// Converts a token of the float grammar into a float, refusing one beyond the finite `f64`s.
fn parse_float(token: &str) -> Result<Value, Error> {
    assert!(float_grammar_holds(token), "the caller checked the grammar");
    // The standard library rounds correctly, so the same text gives the same bits everywhere.
    let parsed = token.parse::<f64>().expect("float_grammar_holds admits only floats that parse");
    let Some(float) = parsed.is_finite().then_some(parsed) else {
        let problem = format!("`{token}` is beyond the range of a 64-bit float");
        let fix = "write a float of magnitude at most 1.7976931348623157e308";
        return Err(Error::new(ErrorKind::Syntax, &problem, fix));
    };
    // A literal that is not zero must not read as zero: that would change the value silently.
    // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
    let mantissa = token.split(['e', 'E']).next().unwrap_or(token);
    let digit_nonzero = mantissa.contains(|character: char| matches!(character, '1'..='9'));
    if digit_nonzero && float.abs() <= 0.0 {
        let problem =
            format!("`{token}` is below the smallest 64-bit float and would read as zero");
        let fix = "write a float of magnitude at least 5e-324, or write zero as `0.0`";
        return Err(Error::new(ErrorKind::Syntax, &problem, fix));
    }
    // #[gamma::skip(cond.always_false, reason = "f64 parses the sign as written")]
    if float.is_sign_positive() {
        assert!(!token.starts_with('-'), "a float written with a minus reads as negative");
    }
    // #[gamma::skip(cond.always_false, reason = "f64 parses the sign as written")]
    if float.is_sign_negative() {
        assert!(token.starts_with('-'), "a negative float is written with a minus");
    }
    Ok(Value::Float(float))
}

/// Whether `token` is a decimal integer: an optional sign, then `0` or digits without a
/// leading zero.
fn integer_grammar_holds(token: &str) -> bool {
    // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
    let unsigned = token.strip_prefix(['+', '-']).unwrap_or(token);
    digits_hold(unsigned) && (unsigned == "0" || !unsigned.starts_with('0'))
}

/// Whether `token` is a float: an integer part, then a fraction, an exponent or both.
fn float_grammar_holds(token: &str) -> bool {
    // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
    let (mantissa, exponent) = match token.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (token, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    // #[gamma::skip(collection.reverse_array, reason = "a pattern's order is not read")]
    let exponent_holds = exponent
        .is_none_or(|digits| digits_hold(digits.strip_prefix(['+', '-']).unwrap_or(digits)));
    let has_fraction_or_exponent = fraction.is_some() || exponent.is_some();
    let holds = integer_grammar_holds(whole)
        && fraction.is_none_or(digits_hold)
        && exponent_holds
        && has_fraction_or_exponent;
    // #[gamma::skip(cond.always_false, reason = "the grammar implies both assertions")]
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

/// The key `name` relative to `outer`, the table of the header it is written below.
#[must_use]
pub fn table_relative<'name>(outer: Table<'_>, name: &'name str) -> &'name str {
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
    use super::{
        Document, Error, ErrorKind, LINES_MAX, Source, Value, parse, parse_key, parse_value,
    };

    /// Reads `text` as the file `index.toml`, which must accept it.
    fn read(text: &str) -> Document {
        let source = Source { file: "index.toml", text };
        parse(source).unwrap_or_else(|error| panic!("the text is accepted: {error:?}"))
    }

    /// Reads `text` as the file `index.toml`, which must refuse it, and returns the error.
    fn refused(text: &str) -> Error {
        let error = parse(Source { file: "index.toml", text }).expect_err("the text is refused");
        assert!(!error.problem.contains('\n'), "a problem is one line: {error:?}");
        assert!(!error.fix.is_empty(), "an error names the fix: {error:?}");
        error
    }

    /// The value of the key `name`, which the document must set.
    fn value<'document>(document: &'document Document, name: &str) -> &'document Value {
        let entry = document.entry(name);
        &entry.unwrap_or_else(|| panic!("the document sets `{name}`")).value
    }

    // Goal: every construct of the subset reads to the value it writes, and each value displays
    // as text that reads back to the same bits. Method: one text with comments, keys outside any
    // table, dotted keys, a dotted header with blanks, both string forms with every escape, signed
    // integers at the edges of `i64`, floats with a fraction, an exponent or both, negative zero,
    // the smallest subnormal, a zero with an exponent beyond range, `inf` and `-inf`, booleans,
    // CRLF, and blanks around every part.
    #[test]
    fn parses_the_toml_subset() {
        let text = concat!(
            "# A comment.\n",
            "name = \"a \\\"quoted\\\" \\\\ name\\twith\\nescapes\" # A comment.\r\n",
            "  path . to = 'C:\\path'\r\n",
            "[mesh]  # A header may end in a comment.\n",
            "cells = +4294967295\n",
            "lower.x = -0.0\n",
            "\tupper.x=1E+3\n",
            "[time . step]\n",
            "end = 2.5e-1\n",
            "least = -9223372036854775808\n",
            "most = 9223372036854775807\n",
            "limit = -inf\n",
            "bound = inf\n",
            "smallest = 5e-324\n",
            "zero = 0.0e-400\n",
            "on = true\n",
            "off = false",
        );
        let document = read(text);
        let expected = [
            ("name", Value::Text("a \"quoted\" \\ name\twith\nescapes".into())),
            ("path.to", Value::Text("C:\\path".into())),
            ("mesh.cells", Value::Integer(4_294_967_295)),
            ("mesh.lower.x", Value::Float(-0.0)),
            ("mesh.upper.x", Value::Float(1000.0)),
            ("time.step.end", Value::Float(0.25)),
            ("time.step.least", Value::Integer(i64::MIN)),
            ("time.step.most", Value::Integer(i64::MAX)),
            ("time.step.limit", Value::Float(f64::NEG_INFINITY)),
            ("time.step.bound", Value::Float(f64::INFINITY)),
            ("time.step.smallest", Value::Float(f64::from_bits(1))),
            ("time.step.zero", Value::Float(0.0)),
            ("time.step.on", Value::Boolean(true)),
            ("time.step.off", Value::Boolean(false)),
        ];
        assert_eq!(document.entries.len(), expected.len(), "every key is read once");
        for (name, value_expected) in expected {
            let found = value(&document, name);
            assert_eq!(*found, value_expected, "`{name}` reads to its value");
            let written = found.to_string();
            let (reread, rest) = parse_value(&written).expect("a displayed value reads back");
            assert_eq!(reread, value_expected, "`{name}` displays as `{written}`");
            assert!(rest.is_empty(), "`{written}` is one value");
        }
        assert_ne!(Value::Float(-0.0), Value::Float(0.0), "floats compare by their bits");
    }

    // Goal: a document lists the headers and the keys in file order, each with its line, the
    // header of an empty table included, and each key with its full dotted path and the table of
    // the header it was written below. Method: keys before any header, dotted keys below a
    // header, an empty table, blank lines and comments between them, and keys not in name order.
    #[test]
    fn keys_come_back_in_file_order_with_their_lines() {
        let text = concat!(
            "zeta = 1\n",               // 1
            "alpha.beta = 2\n",         // 2
            "\n",                       // 3
            "[output]\n",               // 4
            "# A comment.\n",           // 5
            "name = 'restart'\n",       // 6
            "kind.of = 'checkpoint'\n", // 7
            "[empty]\n",                // 8
            "\n",                       // 9
            "[format]\n",               // 10
            "minor = 0\n",              // 11
            "major = 1\n",              // 12
        );
        let document = read(text);
        let headers: Vec<(&str, u32)> =
            document.headers.iter().map(|header| (header.table.as_str(), header.line)).collect();
        assert_eq!(headers, [("output", 4), ("empty", 8), ("format", 10)]);
        let entries: Vec<(&str, u32, &str)> = document
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.line, entry.table.as_str()))
            .collect();
        let expected = [
            ("zeta", 1, ""),
            ("alpha.beta", 2, ""),
            ("output.name", 6, "output"),
            ("output.kind.of", 7, "output"),
            ("format.minor", 11, "format"),
            ("format.major", 12, "format"),
        ];
        assert_eq!(entries, expected);
    }

    // Goal: a value, a key or a line outside the subset is refused with the line that holds it, a
    // problem and a fix, and so is a key written twice, which TOML refuses; what has no line,
    // such as a value read alone, is refused with none. Method: an array, an inline table, a
    // quoted key, a multi-line string, an array of tables and `nan`, each on the third line of a
    // text that is valid without it; a key set twice; the array and the quoted key read alone;
    // and a text one line longer than the limit.
    #[test]
    fn a_value_outside_the_subset_names_the_line() {
        let cases = [
            ("speeds = [1.0, 2.0]", "arrays and inline tables are not in nami's subset of TOML"),
            ("point = { x = 1 }", "arrays and inline tables are not in nami's subset of TOML"),
            ("\"quoted\" = 1", "`\"quoted\"` is not a key nami reads"),
            ("text = \"\"\"two\"\"\"", "multi-line strings are not in nami's subset of TOML"),
            ("[[blocks]]", "arrays of tables, `[[name]]`, are not in nami's subset of TOML"),
            ("end = nan", "`nan` is not allowed"),
        ];
        for (line_text, expected) in cases {
            let error = refused(&format!("[format]\nmajor = 1\n{line_text}\n"));
            assert_eq!(error.kind, ErrorKind::Syntax, "{line_text}: {error:?}");
            assert_eq!(error.line, Some(3), "{line_text}: {error:?}");
            assert_eq!(&*error.problem, expected, "{line_text}: {error:?}");
        }

        let twice = refused("[format]\nmajor = 1\nmajor = 2\n");
        assert_eq!(twice.kind, ErrorKind::Duplicate, "{twice:?}");
        assert_eq!(twice.line, Some(3), "{twice:?}");
        assert_eq!(&*twice.problem, "`format.major` is set twice, also at index.toml:2");

        let array = parse_value("[1.0]").expect_err("an array is refused alone too");
        assert_eq!(array.line, None, "a value read alone has no line: {array:?}");
        assert!(array.problem.starts_with("arrays and inline tables"), "{array:?}");
        let key = parse_key("\"quoted\"").expect_err("a quoted key is refused alone too");
        assert_eq!(key.line, None, "a key read alone has no line: {key:?}");

        let long = "#\n".repeat(usize::try_from(LINES_MAX).expect("the limit fits") + 1);
        let too_long = refused(&long);
        assert_eq!(too_long.line, None, "no one line holds the problem: {too_long:?}");
        assert_eq!(&*too_long.problem, "the file holds more than 10000 lines");
    }

    // Goal: a document holds every key and section of the text, so that a lenient reader, such
    // as the index's, finds the keys it asks for and ignores the others (ADR-20261217-0001,
    // point 6). Method: an index whose known section holds a key from a later minor version, and
    // which has an unknown section and an unknown empty one; ask for the known keys, then find
    // the unknown ones in the document.
    #[test]
    fn unknown_keys_are_kept_for_a_lenient_reader() {
        let text = concat!(
            "[format]\n",              // 1
            "name = \"ndf\"\n",        // 2
            "major = 1\n",             // 3
            "minor = 3\n",             // 4
            "added_in_minor = true\n", // 5
            "\n",                      // 6
            "[future]\n",              // 7
            "setting = 2.5e-1\n",      // 8
            "[future.later]\n",        // 9
        );
        let document = read(text);
        assert_eq!(*value(&document, "format.name"), Value::Text("ndf".into()));
        assert_eq!(*value(&document, "format.major"), Value::Integer(1));
        assert_eq!(*value(&document, "format.minor"), Value::Integer(3));
        assert!(document.entry("format.patch").is_none(), "a key the text lacks is not there");

        let unknown = document.entry("format.added_in_minor").expect("an unknown key is kept");
        assert_eq!((&unknown.value, unknown.line), (&Value::Boolean(true), 5));
        let section = document.entry("future.setting").expect("an unknown section's key is kept");
        assert_eq!((&section.value, section.line), (&Value::Float(0.25), 8));
        let headers: Vec<(&str, u32)> =
            document.headers.iter().map(|header| (header.table.as_str(), header.line)).collect();
        assert_eq!(headers, [("format", 1), ("future", 7), ("future.later", 9)]);
        assert_eq!(document.entries.len(), 5, "every key of the text is kept");
    }

    /// An entry for the key `name` on line 1, written below the header of `table`.
    fn entry_below(table: &str, name: &str) -> super::Entry {
        super::Entry { name: name.into(), value: Value::Integer(1), line: 1, table: table.into() }
    }

    // Goal: names are unique only if no two entries share one, wherever the two lie. Method: no
    // pair, a pair with an entry of another name between, and a pair of neighbours before one.
    #[test]
    fn two_entries_of_one_name_are_not_unique() {
        let [first, second, other] = ["a", "a", "b"].map(|name| entry_below("", name));
        assert!(super::names_unique(&[first.clone(), other.clone()]), "`a` and `b` differ");
        let apart = [first.clone(), other.clone(), second.clone()];
        assert!(!super::names_unique(&apart), "`a` is first and last");
        assert!(!super::names_unique(&[first, second, other]), "`a` is there twice");
    }

    // Goal: an entry whose name lies outside the table of its header is a programmer error.
    #[test]
    #[should_panic(expected = "an entry lies in its header's table")]
    fn an_entry_outside_its_table_is_a_programmer_error() {
        super::entry_check("index.toml", &entry_below("time", "mesh.cells"), &[], &[])
            .expect("the assertion comes first");
    }

    // Goal: the float grammar takes an integer part with a fraction, an exponent or both, and
    // nothing else, an integer included, which `parse_scalar` never asks it about.
    #[test]
    fn the_float_grammar_needs_a_fraction_or_an_exponent() {
        for token in ["1.5", "-0.0", "+1e5", "1E-5", "12.25e+3"] {
            assert!(super::float_grammar_holds(token), "`{token}` is a float");
        }
        for token in ["12", "", "abc", ".5", "01.5", "1.", "1.x", "1.5e", "1e+", "1.5e2.5"] {
            assert!(!super::float_grammar_holds(token), "`{token}` is not a float");
        }
    }
}
