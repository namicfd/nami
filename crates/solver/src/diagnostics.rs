//! Diagnostics: per-step JSON Lines and one-line error messages (ADR-0041, point 4).
//!
//! An output of kind `scalars` writes one JSON object to its file, `<run>/<name>.jsonl`, every
//! `step_interval` steps and after the last one: the step number, the time, the time step, the
//! conservation total of each variable, and the activation count of each positivity mechanism or
//! floor (`docs/ARCHITECTURE.md`, 6.3; ADR-20261217-0001, point 2):
//!
//! ```text
//! {"step":1,"time":2.5e-1,"time_step":1.25e-1,"totals":{"u":1e0},"activations":{}}
//! ```
//!
//! Floats are written in the shortest form that reads back to the same bits, so a reader gets
//! every value exactly. Errors go to stderr as one line each that starts with `ERROR`, which
//! `grep '^ERROR'` finds (ADR-0007).
//!
//! Both writers allocate their line buffer when they are made, at init, and writing a step or an
//! error allocates nothing (ADR-0003). The line is formatted into that buffer and handed to the
//! sink with one `write_all`; the sink, such as a `BufWriter` over the file, decides when bytes
//! reach the disk.

use core::{fmt, mem};
use std::io::{self, Write};

use kernels::exact_sum::ExactSum;

/// Opens a step's line, before the step number.
const STEP_KEY: &str = "{\"step\":";
/// Follows the step number, before the time.
const TIME_KEY: &str = ",\"time\":";
/// Follows the time, before the time step.
const TIME_STEP_KEY: &str = ",\"time_step\":";
/// Follows the time step and opens the object of totals.
const TOTALS_KEY: &str = ",\"totals\":{";
/// Closes the object of totals and opens the object of activation counts.
const ACTIVATIONS_KEY: &str = "},\"activations\":{";
/// Closes the object of activation counts, the line's object and the line.
const LINE_END: &str = "}}\n";
/// The text around the name of one entry of an object: `"name":`.
const ENTRY_QUOTES_COLON: &str = "\"\":";
/// Separates the entries of an object.
const ENTRY_SEPARATOR: &str = ",";
/// Longest `{:e}` text of a finite `f64`: a sign, 17 digits and the point, and `e-308`.
const FLOAT_TEXT_LENGTH_MAX: usize = "-1.2345678901234567e-308".len();
/// Longest `{:e}` text of a finite `f64` that is not negative, such as the time.
const FLOAT_POSITIVE_TEXT_LENGTH_MAX: usize = "1.2345678901234567e-308".len();
/// Longest text of a `u64`.
const INTEGER_TEXT_LENGTH_MAX: usize = "18446744073709551615".len();

/// Starts every error line.
const ERROR_PREFIX: &[u8] = b"ERROR ";
/// Ends an error line whose message did not fit, before its newline.
const TRUNCATION_MARK: &[u8] = b" [truncated]";
/// Size of the error line buffer in bytes, prefix and newline included.
const ERROR_LINE_CAPACITY: usize = 1024;
const _: () = assert!(
    ERROR_LINE_CAPACITY > ERROR_PREFIX.len() + TRUNCATION_MARK.len() + 1,
    "the error line has room for a message"
);
/// Longest UTF-8 encoding of one character, in bytes.
const UTF8_LENGTH_MAX: usize = 4;

/// One step's diagnostics, borrowed from the solver for as long as the line is written.
#[derive(Clone, Copy, Debug)]
pub struct StepRecord<'record> {
    /// Number of the step just taken, counted from 1.
    pub step: u64,
    /// Time at the end of the step.
    pub time: f64,
    /// Length of the step.
    pub time_step: f64,
    /// Conservation total of each variable, in the order of the writer's variable names.
    pub totals: &'record [f64],
    /// Activation count of each mechanism, in the order of the writer's mechanism names.
    pub activations: &'record [u64],
}

/// Writes one JSON line per step to its sink, from a buffer sized at init.
#[derive(Debug)]
pub struct StepWriter<Sink> {
    /// Where the lines go, such as the file of a `scalars` output.
    sink: Sink,
    /// Names of the conserved variables, the keys of `totals`.
    variable_names: Box<[Box<str>]>,
    /// Names of the positivity mechanisms and floors, the keys of `activations`.
    mechanism_names: Box<[Box<str>]>,
    /// Holds one line while it is formatted. Long enough for the longest line.
    line: Box<[u8]>,
}

/// Writes one-line error messages that start with `ERROR`, from a buffer sized at init.
#[derive(Debug)]
pub struct ErrorWriter<Sink> {
    /// Where the lines go: stderr in a run.
    sink: Sink,
    /// Holds one line while it is formatted.
    line: Box<[u8]>,
}

/// Adds the cell averages of one variable in one block to `sum`, exactly.
///
/// Give it every block of the domain, in any order: the sum does not depend on the order, nor on
/// how the cells are cut into blocks (ADR-0039). Sums of separate groups of blocks combine with
/// [`ExactSum::add_sum`], also exactly.
pub fn block_add(sum: &mut ExactSum, cell_averages: &[f64]) {
    assert!(!cell_averages.is_empty(), "a block has at least one cell");
    for &average in cell_averages {
        sum.add_value(average);
    }
}

/// Conservation total of one variable: the exact `sum` of its cell averages over all blocks,
/// rounded once, times the cell volume that all cells share.
///
/// Never add the totals of several blocks with `+`, which rounds each one: add their cells to one
/// sum with [`block_add`].
#[must_use]
pub fn conservation_total(sum: &ExactSum, cell_volume: f64) -> f64 {
    assert!(cell_volume.is_finite(), "the cell volume must be finite, not {cell_volume}");
    assert!(cell_volume > 0.0, "the cell volume must be positive, not {cell_volume}");
    let total = sum.rounded() * cell_volume;
    assert!(total.is_finite(), "a conservation total must be finite; overflow is a bug");
    total
}

impl<Sink: Write> StepWriter<Sink> {
    /// Makes a writer for the given variables and mechanisms, and allocates its line buffer.
    ///
    /// A name is a key in every line, so it must be lowercase ASCII letters, digits and
    /// underscores, which JSON takes without escapes. A system with no positivity mechanism
    /// passes no mechanism names.
    #[must_use]
    pub fn new(sink: Sink, variable_names: &[&str], mechanism_names: &[&str]) -> Self {
        assert!(!variable_names.is_empty(), "a system conserves at least one variable");
        let variables = step_writer_names(variable_names);
        let mechanisms = step_writer_names(mechanism_names);
        let line = step_writer_line(&variables, &mechanisms);
        Self { sink, variable_names: variables, mechanism_names: mechanisms, line }
    }

    /// Writes the step's line to the sink, without allocating.
    ///
    /// # Errors
    ///
    /// Returns the sink's error if it cannot take the line, such as a full disk.
    pub fn write_step(&mut self, record: &StepRecord<'_>) -> io::Result<()> {
        let Self { sink, variable_names, mechanism_names, line } = self;
        assert_eq!(record.totals.len(), variable_names.len(), "one total per variable");
        assert_eq!(record.activations.len(), mechanism_names.len(), "one count per mechanism");
        assert!(record.step > 0, "steps are counted from 1");
        assert!(record.time.is_finite(), "the time must be finite, not {}", record.time);
        assert!(record.time >= 0.0, "the time must not be negative, not {}", record.time);
        assert!(record.time_step.is_finite(), "the time step must be finite");
        assert!(record.time_step > 0.0, "the time step must be positive, not {}", record.time_step);
        for total in record.totals {
            assert!(total.is_finite(), "a conservation total must be finite; NaN is a bug");
        }
        let capacity = line.len();
        let mut cursor: &mut [u8] = line;
        write_step_line(&mut cursor, record, variable_names, mechanism_names)
            .expect("the line buffer was sized at init for the longest line");
        let length = capacity - cursor.len();
        let text = line.get(..length).expect("the written length is within the buffer");
        assert_eq!(text.last(), Some(&b'\n'), "a step's line ends with a newline");
        sink.write_all(text)
    }

    /// Returns the sink, to flush or close it at the end of the run.
    #[must_use]
    pub fn into_sink(self) -> Sink {
        self.sink
    }
}

impl<Sink: Write> ErrorWriter<Sink> {
    /// Makes a writer for error lines, and allocates its line buffer.
    #[must_use]
    pub fn new(sink: Sink) -> Self {
        let line = vec![0_u8; ERROR_LINE_CAPACITY].into_boxed_slice();
        Self { sink, line }
    }

    /// Writes `message` as one line, `ERROR <message>`, without allocating.
    ///
    /// A line break in the message is written as `\n` or `\r`, so the message stays on one line.
    /// A message too long for the buffer is cut at a character boundary and ends with
    /// ` [truncated]`.
    ///
    /// # Errors
    ///
    /// Returns the sink's error if it cannot take the line.
    pub fn write_error(&mut self, message: fmt::Arguments<'_>) -> io::Result<()> {
        let capacity = self.line.len();
        let (prefix, rest) = self.line.split_at_mut(ERROR_PREFIX.len());
        prefix.copy_from_slice(ERROR_PREFIX);
        let message_capacity = rest.len() - TRUNCATION_MARK.len() - 1;
        let (message_area, _) = rest.split_at_mut(message_capacity);
        let mut escaper = ErrorEscaper { remaining: message_area, truncated: false };
        fmt::write(&mut escaper, message).expect("the message's formatting does not fail");
        let truncated = escaper.truncated;
        let mut length = capacity - TRUNCATION_MARK.len() - 1 - escaper.remaining.len();
        let mut tail: &mut [u8] =
            self.line.get_mut(length..).expect("the message ends within the buffer");
        if truncated {
            tail.write_all(TRUNCATION_MARK).expect("room for the mark is kept free");
            length += TRUNCATION_MARK.len();
        }
        tail.write_all(b"\n").expect("room for the newline is kept free");
        length += 1;
        let text = self.line.get(..length).expect("the line is within the buffer");
        assert!(text.starts_with(ERROR_PREFIX), "an error line starts with ERROR");
        let (end, body) = text.split_last().expect("the line holds at least its newline");
        assert_eq!(*end, b'\n', "an error line ends with a newline");
        assert!(!body.contains(&b'\n'), "an error is one line");
        self.sink.write_all(text)
    }

    /// Returns the sink.
    #[must_use]
    pub fn into_sink(self) -> Sink {
        self.sink
    }
}

/// Copies the names into storage of their own, after checking that each is a JSON key that
/// needs no escapes.
fn step_writer_names(names: &[&str]) -> Box<[Box<str>]> {
    for (position, name) in names.iter().enumerate() {
        assert!(!name.is_empty(), "a diagnostics name is not empty");
        assert!(
            name.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_')),
            "the diagnostics name {name:?} must be lowercase ASCII letters, digits and underscores"
        );
        let earlier = names.get(..position).expect("position is within the names");
        assert!(!earlier.contains(name), "the diagnostics name {name:?} appears twice");
    }
    names.iter().map(|&name| Box::from(name)).collect()
}

/// Allocates a buffer for the longest line with these names: every number at its longest text.
fn step_writer_line(variable_names: &[Box<str>], mechanism_names: &[Box<str>]) -> Box<[u8]> {
    let fixed = STEP_KEY.len()
        + INTEGER_TEXT_LENGTH_MAX
        + TIME_KEY.len()
        + FLOAT_POSITIVE_TEXT_LENGTH_MAX
        + TIME_STEP_KEY.len()
        + FLOAT_POSITIVE_TEXT_LENGTH_MAX
        + TOTALS_KEY.len()
        + ACTIVATIONS_KEY.len()
        + LINE_END.len();
    assert!(!variable_names.is_empty(), "every line holds at least one total");
    // Within each object, every entry but the first follows a separator.
    // #[gamma::skip(arith.mul_to_div, reason = "the separator is one byte long")]
    let mut capacity = fixed + (variable_names.len() - 1) * ENTRY_SEPARATOR.len();
    // #[gamma::skip(arith.mul_to_div, reason = "the separator is one byte long")]
    capacity += mechanism_names.len().saturating_sub(1) * ENTRY_SEPARATOR.len();
    for name in variable_names {
        capacity += name.len() + ENTRY_QUOTES_COLON.len() + FLOAT_TEXT_LENGTH_MAX;
    }
    for name in mechanism_names {
        capacity += name.len() + ENTRY_QUOTES_COLON.len() + INTEGER_TEXT_LENGTH_MAX;
    }
    assert!(capacity > fixed, "the totals take room");
    vec![0_u8; capacity].into_boxed_slice()
}

/// Formats the step's line into `cursor`, which advances past the bytes written.
fn write_step_line<Output: Write>(
    cursor: &mut Output,
    record: &StepRecord<'_>,
    variable_names: &[Box<str>],
    mechanism_names: &[Box<str>],
) -> io::Result<()> {
    assert_eq!(record.totals.len(), variable_names.len(), "one total per variable");
    assert_eq!(record.activations.len(), mechanism_names.len(), "one count per mechanism");
    write!(cursor, "{STEP_KEY}{}", record.step)?;
    write!(cursor, "{TIME_KEY}{:e}", record.time)?;
    write!(cursor, "{TIME_STEP_KEY}{:e}{TOTALS_KEY}", record.time_step)?;
    for (position, (name, total)) in variable_names.iter().zip(record.totals).enumerate() {
        let separator = if position == 0 { "" } else { ENTRY_SEPARATOR };
        write!(cursor, "{separator}\"{name}\":{total:e}")?;
    }
    write!(cursor, "{ACTIVATIONS_KEY}")?;
    for (position, (name, count)) in mechanism_names.iter().zip(record.activations).enumerate() {
        let separator = if position == 0 { "" } else { ENTRY_SEPARATOR };
        write!(cursor, "{separator}\"{name}\":{count}")?;
    }
    write!(cursor, "{LINE_END}")
}

/// Copies a message into the error line, escaping line breaks and recording a cut.
#[derive(Debug)]
struct ErrorEscaper<'line> {
    /// The part of the message area not written yet.
    remaining: &'line mut [u8],
    /// Whether some of the message did not fit.
    truncated: bool,
}

impl fmt::Write for ErrorEscaper<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for character in s.chars() {
            // #[gamma::skip(literal.int_increment, reason = "only the bytes encoded are read")]
            let mut encoded = [0_u8; UTF8_LENGTH_MAX];
            let bytes: &[u8] = match character {
                '\n' => b"\\n",
                '\r' => b"\\r",
                _ => character.encode_utf8(&mut encoded).as_bytes(),
            };
            assert!(bytes.len() <= UTF8_LENGTH_MAX, "a character takes at most four bytes");
            if self.truncated || bytes.len() > self.remaining.len() {
                self.truncated = true;
                assert!(
                    self.remaining.len() < UTF8_LENGTH_MAX,
                    "a cut leaves less room than one character can need"
                );
                return Ok(());
            }
            let (head, tail) = mem::take(&mut self.remaining).split_at_mut(bytes.len());
            head.copy_from_slice(bytes);
            self.remaining = tail;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use core::str;
    use std::io::{Cursor, ErrorKind};

    use kernels::exact_sum::ExactSum;
    use kernels::reduce::sum_compensated;

    use super::{
        ERROR_LINE_CAPACITY, ErrorWriter, FLOAT_TEXT_LENGTH_MAX, StepRecord, StepWriter, block_add,
        conservation_total, step_writer_names, write_step_line,
    };

    /// The conservation total of the cells of `blocks`, added block by block in their order.
    fn total_of(blocks: &[&[f64]], cell_volume: f64) -> f64 {
        let mut sum = ExactSum::zero();
        for block in blocks {
            block_add(&mut sum, block);
        }
        conservation_total(&sum, cell_volume)
    }

    /// Splits the bytes a writer wrote into lines, each with its newline.
    fn lines(bytes: &[u8]) -> Vec<&str> {
        let text = str::from_utf8(bytes).expect("diagnostics are UTF-8");
        text.split_inclusive('\n').collect()
    }

    /// Returns the number that follows `"key":` in `line`.
    fn value_after<'line>(line: &'line str, key: &str) -> &'line str {
        let start = line.find(&format!("\"{key}\":")).expect("the key is in the line");
        let rest = &line[start + key.len() + 3..];
        let end = rest.find([',', '}']).expect("a number ends at a comma or a brace");
        &rest[..end]
    }

    // Goal: each step is one line holding one JSON object, in the documented key order, and
    // every float reads back to its exact bits. Method: write three steps, compare the first
    // line with its expected text, then parse awkward floats back from the third.
    #[test]
    fn one_json_line_per_step() {
        let mut storage = vec![0_u8; 4096];
        let mut writer =
            StepWriter::new(Cursor::new(storage.as_mut_slice()), &["u", "energy"], &["floor"]);
        let awkward = [0.1, -f64::MIN_POSITIVE / 4.0];
        let records = [
            StepRecord {
                step: 1,
                time: 0.25,
                time_step: 0.125,
                totals: &[1.0, 0.0],
                activations: &[0],
            },
            StepRecord {
                step: 2,
                time: 0.5,
                time_step: 0.25,
                totals: &[1.0, -2.5],
                activations: &[3],
            },
            StepRecord {
                step: 3,
                time: 1.0 / 3.0,
                time_step: 0.1,
                totals: &awkward,
                activations: &[u64::MAX],
            },
        ];
        for record in &records {
            writer.write_step(record).unwrap();
        }
        let written = usize::try_from(writer.into_sink().position()).unwrap();
        let lines = lines(&storage[..written]);
        assert_eq!(lines.len(), 3, "one line per step");
        assert_eq!(
            lines[0],
            "{\"step\":1,\"time\":2.5e-1,\"time_step\":1.25e-1,\
             \"totals\":{\"u\":1e0,\"energy\":0e0},\"activations\":{\"floor\":0}}\n"
        );
        let third = lines[2];
        assert!(third.starts_with('{'), "a line opens an object");
        assert!(third.ends_with("}}\n"), "a line closes its object");
        let time: f64 = value_after(third, "time").parse().unwrap();
        assert_eq!(time.to_bits(), (1.0_f64 / 3.0).to_bits(), "the time reads back exactly");
        for (key, expected) in [("u", awkward[0]), ("energy", awkward[1])] {
            let total: f64 = value_after(third, key).parse().unwrap();
            assert_eq!(total.to_bits(), expected.to_bits(), "the total {key} reads back exactly");
        }
        assert_eq!(value_after(third, "floor"), "18446744073709551615");
    }

    // Goal: after init, writing a step allocates nothing, and the buffer sized at init holds
    // the longest line exactly. Method: make the writer outside the guard, write steps whose
    // every number has its longest text inside it, and compare each line with the buffer.
    #[test]
    fn writing_a_step_does_not_allocate() {
        let mut storage = vec![0_u8; 4096];
        let sink = Cursor::new(storage.as_mut_slice());
        let mechanisms = ["density_floor", "pressure_floor"];
        let mut writer = StepWriter::new(sink, &["density", "momentum_x"], &mechanisms);
        let capacity = writer.line.len();
        let longest = -2.225_073_858_507_201_4e-308_f64;
        assert_eq!(format!("{longest:e}").len(), FLOAT_TEXT_LENGTH_MAX, "the longest float");
        alloc_guard::assert_no_allocations(|| {
            for step in u64::MAX - 3..=u64::MAX {
                let record = StepRecord {
                    step,
                    time: -longest,
                    time_step: -longest,
                    totals: &[longest, longest],
                    activations: &[u64::MAX, u64::MAX],
                };
                writer.write_step(&record).unwrap();
            }
        });
        let written = usize::try_from(writer.into_sink().position()).unwrap();
        let lines = lines(&storage[..written]);
        assert_eq!(lines.len(), 4, "every step was written");
        for line in lines {
            assert_eq!(line.len(), capacity, "the longest line fills the buffer exactly");
        }
    }

    // Goal: an error is one line that starts with `ERROR`, whatever its message holds, and
    // writing it does not allocate. Method: write a message with line breaks and one longer
    // than the buffer, and check each line's shape.
    #[test]
    fn an_error_is_one_line_starting_with_error() {
        let mut storage = vec![0_u8; 4096];
        let mut writer = ErrorWriter::new(Cursor::new(storage.as_mut_slice()));
        let long = "é".repeat(ERROR_LINE_CAPACITY);
        alloc_guard::assert_no_allocations(|| {
            writer.write_error(format_args!("config.toml:3: {}\nfix: {}\r", "bad key", 7)).unwrap();
            writer.write_error(format_args!("{long}")).unwrap();
        });
        let written = usize::try_from(writer.into_sink().position()).unwrap();
        let lines = lines(&storage[..written]);
        assert_eq!(lines.len(), 2, "one line per error");
        assert_eq!(lines[0], "ERROR config.toml:3: bad key\\nfix: 7\\r\n");
        assert!(lines[1].starts_with("ERROR éé"), "a long message keeps its start");
        assert!(lines[1].ends_with("é [truncated]\n"), "a cut message says so, at a character");
        let capacity = ERROR_LINE_CAPACITY;
        assert!(lines[1].len() <= capacity, "the line fits the buffer");
        assert!(lines[1].len() > capacity - 4, "the buffer is used up to a character");
    }

    // Goal: a message that fills the buffer's room for a message to its last byte is written
    // whole, and once a message is cut nothing after the cut is written, even a character that
    // would still fit. Method: the room is an odd number of bytes, so characters of two bytes
    // leave one, and the character of one byte comes in a piece of its own, which the escaper is
    // given after the cut.
    #[test]
    fn a_message_is_cut_only_when_it_does_not_fit() {
        let room = ERROR_LINE_CAPACITY - "ERROR ".len() - " [truncated]\n".len();
        assert_eq!(room.rem_euclid(2), 1, "characters of two bytes leave one byte");
        let whole = "a".repeat(room);
        let (fitting, cut, after) = ("é".repeat(room.div_euclid(2)), "é", "a");
        let mut storage = vec![0_u8; 4096];
        let mut writer = ErrorWriter::new(Cursor::new(storage.as_mut_slice()));
        writer.write_error(format_args!("{whole}")).unwrap();
        writer.write_error(format_args!("{fitting}{cut}{after}")).unwrap();
        let written = usize::try_from(writer.into_sink().position()).unwrap();
        let lines = lines(&storage[..written]);
        assert_eq!(lines.len(), 2, "one line per error");
        assert_eq!(lines[0], format!("ERROR {whole}\n"), "the message fits");
        assert_eq!(lines[1], format!("ERROR {fitting} [truncated]\n"), "nothing after the cut");
    }

    // Goal: a line that its destination cannot hold is an error at whichever part does not fit,
    // not a panic. Method: format one line into every length shorter than it, then into its own.
    #[test]
    fn a_line_that_does_not_fit_is_an_error() {
        let (variables, mechanisms) = (step_writer_names(&["u"]), step_writer_names(&["floor"]));
        let record =
            StepRecord { step: 1, time: 0.5, time_step: 0.25, totals: &[1.0], activations: &[2] };
        let expected = "{\"step\":1,\"time\":5e-1,\"time_step\":2.5e-1,\
                        \"totals\":{\"u\":1e0},\"activations\":{\"floor\":2}}\n";
        let mut storage = vec![0_u8; expected.len()];
        for length in 0..expected.len() {
            let mut cursor = &mut storage[..length];
            let refused = write_step_line(&mut cursor, &record, &variables, &mechanisms)
                .expect_err("the line is longer");
            assert_eq!(refused.kind(), ErrorKind::WriteZero, "in {length} bytes");
        }
        let mut cursor = storage.as_mut_slice();
        write_step_line(&mut cursor, &record, &variables, &mechanisms).unwrap();
        assert!(cursor.is_empty(), "the line fills its own length");
        assert_eq!(str::from_utf8(&storage), Ok(expected));
    }

    // Goal: a total of one block keeps the small terms that a plain sum loses. Method: ones
    // between large terms that cancel.
    #[test]
    fn a_conservation_total_is_compensated() {
        let total = total_of(&[&[1.0, 1.0e100, 1.0, -1.0e100]], 0.5);
        assert_eq!(total.to_bits(), 1.0_f64.to_bits());
    }

    // Goal: a total is the exact sum of all cells, rounded once, times the cell volume, for one
    // block and for several. Method: 1 + 2^-53 + 2^-106 lies just above the middle between 1 and
    // the next number, 1 + 2^-52, and so rounds up. The compensated sum rounds 2^-53 + 2^-106 to
    // 2^-53, and so gives 1. Adding a rounded sum of each block gives 1 too, in every cut into
    // several blocks.
    #[test]
    fn the_total_is_the_exact_sum_rounded_once_times_the_volume() {
        let half = f64::EPSILON / 2.0;
        let cells = [1.0, half, half * half];
        assert_eq!(sum_compensated(&cells).to_bits(), 1.0_f64.to_bits(), "rounded more than once");
        let [first, second, third] = cells;
        let cuts: [&[&[f64]]; 4] = [
            &[&cells],
            &[&[first, second], &[third]],
            &[&[first], &[second, third]],
            &[&[first], &[second], &[third]],
        ];
        for blocks in cuts {
            for volume in [1.0, 0.125, 0.1] {
                let expected = (1.0 + f64::EPSILON) * volume;
                let total = total_of(blocks, volume);
                assert_eq!(total.to_bits(), expected.to_bits(), "{blocks:?} times {volume}");
            }
        }
    }

    // Goal: the blocks in any order give the same bits. Method: all orders of three blocks whose
    // large terms cancel across blocks, so that adding the blocks' own totals with `+` gives 3 in
    // one order and 0 in another, while the exact sum of the cells is 4.
    #[test]
    fn the_total_does_not_depend_on_the_order_of_the_blocks() {
        let [first, second, third]: [&[f64]; 3] = [&[1.0e100, 1.0], &[-1.0e100, 0.0], &[2.0, 1.0]];
        let [one, two, three] = [first, second, third].map(|block| total_of(&[block], 1.0));
        assert_eq!(((one + two) + three).to_bits(), 3.0_f64.to_bits(), "the ones are lost");
        assert_eq!(((one + three) + two).to_bits(), 0.0_f64.to_bits(), "all is lost");
        let orders = [
            [first, second, third],
            [first, third, second],
            [second, first, third],
            [second, third, first],
            [third, first, second],
            [third, second, first],
        ];
        for blocks in orders {
            let total = total_of(&blocks, 0.5);
            assert_eq!(total.to_bits(), 2.0_f64.to_bits(), "{blocks:?}");
        }
    }

    // Goal: a NaN total is a bug and stops the run (negative space).
    #[test]
    #[should_panic(expected = "NaN is a bug")]
    fn a_nan_total_is_rejected() {
        let mut storage = vec![0_u8; 4096];
        let mut writer = StepWriter::new(Cursor::new(storage.as_mut_slice()), &["u"], &[]);
        let record = StepRecord {
            step: 1,
            time: 0.5,
            time_step: 0.5,
            totals: &[f64::NAN],
            activations: &[],
        };
        let result = writer.write_step(&record);
        unreachable!("write_step must panic, not return {result:?}");
    }

    // Goal: a record whose totals do not match the variables is a bug (negative space).
    #[test]
    #[should_panic(expected = "one total per variable")]
    fn a_missing_total_is_rejected() {
        let mut storage = vec![0_u8; 4096];
        let mut writer = StepWriter::new(Cursor::new(storage.as_mut_slice()), &["u", "v"], &[]);
        let record =
            StepRecord { step: 1, time: 0.5, time_step: 0.5, totals: &[1.0], activations: &[] };
        let result = writer.write_step(&record);
        unreachable!("write_step must panic, not return {result:?}");
    }

    // Goal: a name that JSON would need to escape is rejected at init (negative space).
    #[test]
    #[should_panic(expected = "lowercase ASCII letters")]
    fn a_name_with_a_quote_is_rejected() {
        let mut storage = vec![0_u8; 16];
        let writer = StepWriter::new(Cursor::new(storage.as_mut_slice()), &["u\""], &[]);
        unreachable!("StepWriter::new must panic, not return {writer:?}");
    }
}
