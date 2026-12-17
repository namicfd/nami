//! Output in nami's binary format, with version metadata (ADR-0041, points 5 and 6).
//!
//! An output is one file. Checkpoints use the same format. The file holds, in order:
//!
//! 1. the eight bytes `NAMIDATA`, which say what the file is;
//! 2. the byte at which the data starts, as a little-endian `u64`;
//! 3. the header: UTF-8 text, one `key = value` per line in the order below, then line breaks up to
//!    the data, which starts at a multiple of eight bytes;
//! 4. the data: each block's values as raw little-endian `f64`, in the order and layout in which
//!    the block stores them, `[var][k][j][i]` with its ghost cells (`base::rows`).
//!
//! ```text
//! format_version = 2
//! results_version = 1
//! commit = "<the build fields, quoted>"
//! tree = clean
//! rustc = "…"
//! cargo_lock = "…"
//! target = "…"
//! cpu_flags = "…"
//! combination = "<the type names of the compiled combination>"
//! different_build = "<the compared fields a restart let differ, such as rustc; empty if none>"
//! time = <the simulation time, in Rust's shortest exponent form, such as 2.5e-1>
//! steps = <the time steps taken>
//! blocks = <the number of blocks>
//! block = <offset> <variables> <x first> <x cells> <x ghosts> <y first> … <z ghosts>
//! configuration = <the length of the configuration in bytes>
//! <the resolved configuration: that many bytes of TOML>
//! ```
//!
//! `different_build` names, separated by commas, the fields that differed between a checkpoint
//! and the build that restarted from it under `--allow-different-build`, in the run that wrote
//! the output or in any run it was restarted from (`crate::restart`). It is empty for a run
//! whose every restart was by the same build.
//!
//! There is one `block` line per block. Its offset counts bytes from the start of the data. Along
//! each axis, x, y and z in turn, it gives the global index of the block's first interior cell in
//! the domain, the interior cells, and the ghost cells on each side. The integer fields are
//! decimal, without a sign or a leading zero; `time` is Rust's shortest `{:e}` spelling of the
//! value, such as `2.5e-1`. The reader refuses any other spelling.
//!
//! The offsets depend only on the blocks' layouts, so they are known before anything is written:
//! each block is written with `write_at`, in any order, by any thread that holds the file
//! (ADR-0041, point 5). A run makes one [`Writer`] at init, which does all the allocation, and
//! writes each output through it: [`Writer::create`], [`OutputFile::write_block`] and
//! [`OutputFile::finish`] allocate nothing unless they fail. `create` asserts that the path is
//! shorter than the 384 bytes that the standard library converts on the stack to open a file.
//!
//! The ghost values are stored so that a checkpoint reads back as it was written, but they are
//! not part of the result. A determinism hash of the data (ADR-0041, point 8) should therefore
//! cover the interior cells only, in global order, so that it does not depend on how the domain
//! is cut into blocks. Each block's first interior cell in the domain, on its `block` line, gives
//! that order from the file alone. While a run has one block, as every run of M0 does (an
//! assertion in `crate::cli` holds it to one), that cell is (0, 0, 0): the field orders blocks
//! only once the domain is cut into several.

use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, Ordering};
use core::{fmt, mem};
use std::error::Error;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;

use base::index::{CellCount, CellIndex};
use base::rows::{AxisExtent, BlockShape, Extents, VariableCount};

use crate::build_fields::{BuildFields, TreeState, quotable};
use crate::config::echo;

/// The layout of the file. A change to it increments this, and a reader refuses other values.
pub const FORMAT_VERSION: u32 = 2;

/// The version of the results (ADR-0041, point 6).
///
/// A pull request that changes an existing hash line in `crates/solver/determinism.txt`
/// increments it; one that only adds a problem's line does not (ADR-20261217-0324). With the
/// same source, `Cargo.lock`, toolchain and configuration, runs give bitwise equal data
/// (ADR-0041, point 8); across a change of this version, they need not.
pub const RESULTS_VERSION: u32 = 1;

/// The first bytes of every output.
const MAGIC: [u8; 8] = *b"NAMIDATA";

/// The bytes before the header: the magic and the start of the data.
const PREAMBLE_BYTES: u64 = 16;

/// The bytes of one value, a little-endian `f64`.
const VALUE_BYTES: u64 = 8;

/// The values that [`OutputFile::write_block`] converts to bytes per write: the length of its
/// buffer on the stack.
const CHUNK_VALUES: usize = 512;

/// The bytes of the header lines `time = …` and `steps = …`, at most: each output formats them
/// on the stack. The longest time, a time not negative such as `1.2345678901234567e-308`, takes
/// 23 bytes, and the largest step count 20.
const MOMENT_BYTES_MAX: usize = 64;

/// The bytes that an output's path stays under.
///
/// The standard library opens a shorter path from a buffer on the stack, and copies a longer one
/// to the heap. `crate::time_loop` derives the longest output directory from it.
pub const PATH_BYTES_LIMIT: u32 = 384;

/// The most blocks a header may list: a bound on the reader's loop, far above any run's blocks.
const BLOCKS_MAX: u32 = 1 << 24;

/// The fix for an operating system's refusal to write.
const FIX_WRITE: &str = "check that the directory exists, is writable and has space";

/// The fix for an operating system's refusal to read.
const FIX_READ: &str = "check that the path names a file that you may read";

/// The fix for a damaged file.
const FIX_MALFORMED: &str = "the file is damaged or was cut short; write it again";

/// The fix for a file of another format version.
const FIX_FORMAT_VERSION: &str = "read it with the build that wrote it";

/// The layout of one block in an output: where it lies, its cells along each axis, and its
/// variables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockLayout {
    /// The global index, in the domain, of the block's first interior cell along x, y and z:
    /// (0, 0, 0) for the one block of a run that is not cut into several.
    pub first: [CellIndex; 3],
    /// The interior and ghost cells along each axis.
    pub extents: Extents,
    /// The variables the block holds.
    pub variables: VariableCount,
}

/// What an output's header records (ADR-0041, point 6), as [`read`] returns it.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    /// The layout of the file: [`FORMAT_VERSION`], since the reader refuses any other.
    pub format_version: u32,
    /// The version of the results that wrote the file: [`RESULTS_VERSION`] when this build
    /// wrote it.
    pub results_version: u32,
    /// The build that wrote the output.
    pub build: BuildFields,
    /// The type names of the compiled combination (ADR-0037), on one quotable line.
    pub combination: Box<str>,
    /// The fields that a restart under `--allow-different-build` let differ, in this run or a
    /// run it was restarted from, separated by commas: empty if none (`crate::restart`).
    pub different_build: Box<str>,
    /// The simulation time of the state, finite and not negative.
    pub time: f64,
    /// The time steps taken to reach the state.
    pub steps: u64,
    /// The resolved configuration, as `Config::to_toml` writes it.
    pub configuration: Box<str>,
    /// The layout of each block, in the order of the data.
    pub blocks: Box<[BlockLayout]>,
}

/// What every output of a run records about how the run was made (ADR-0041, point 6), besides
/// the versions and the configuration.
#[derive(Clone, Copy, Debug)]
pub struct Provenance<'text> {
    /// The build that runs.
    pub build: &'text BuildFields,
    /// The type names of the compiled combination (ADR-0037), on one quotable line.
    pub combination: &'text str,
    /// The fields that a restart let differ: see [`Header::different_build`].
    pub different_build: &'text str,
}

/// The position of a block in an output's list of blocks, counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockNumber(u32);

/// What every output of a run shares, made once at init: the header's text around the time and
/// the steps, each block's offset and length, and a flag per block for the output being written.
#[derive(Debug)]
pub struct Writer {
    /// The header's lines before `time`.
    head: Box<[u8]>,
    /// The header's lines after `steps`: the blocks and the configuration.
    tail: Box<[u8]>,
    /// Where each block's values start, in bytes from the start of the data.
    offsets: Box<[u64]>,
    /// The number of values of each block.
    lengths: Box<[CellCount]>,
    /// The bytes of the data: every block's values.
    values_length: u64,
    /// Whether each block of the output being written has been written.
    written: Box<[AtomicBool]>,
}

/// The simulation's time and steps that an output's header records.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The simulation time.
    pub time: f64,
    /// The steps taken.
    pub steps: u64,
}

/// What an output is written to, and what a run's diagnostics file is cut and flushed
/// through: a [`File`], or a stand-in that a test makes refuse.
pub trait Sink {
    /// Writes all of `bytes` at `position`, in bytes from the start.
    ///
    /// # Errors
    ///
    /// The operating system's, when it refuses the write.
    fn write_all_at(&self, bytes: &[u8], position: u64) -> io::Result<()>;

    /// Makes the sink `length` bytes long.
    ///
    /// # Errors
    ///
    /// The operating system's, when it refuses the length.
    fn set_len(&self, length: u64) -> io::Result<()>;

    /// Flushes everything written to the disk.
    ///
    /// # Errors
    ///
    /// The operating system's, when it cannot flush.
    fn sync_all(&self) -> io::Result<()>;
}

impl Sink for File {
    fn write_all_at(&self, bytes: &[u8], position: u64) -> io::Result<()> {
        FileExt::write_all_at(self, bytes, position)
    }

    fn set_len(&self, length: u64) -> io::Result<()> {
        Self::set_len(self, length)
    }

    fn sync_all(&self) -> io::Result<()> {
        Self::sync_all(self)
    }
}

/// One output file, whose header is written and whose blocks are not yet all written.
#[derive(Debug)]
pub struct OutputFile<'output, Out = File> {
    /// The run's writer, which holds the blocks' offsets and flags.
    writer: &'output Writer,
    /// The file, sized for every block.
    file: Out,
    /// The file's path, which an error names.
    path: &'output Path,
    /// The byte at which the data starts.
    values_start: u64,
}

/// An output as read back: its header and each block's values.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    /// The header.
    pub header: Header,
    /// Each block's values, in the order of the header's blocks.
    pub blocks: Box<[Box<[f64]>]>,
}

/// An output that could not be written or read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputError {
    /// What went wrong, for code that reacts to it.
    pub reason: Reason,
    /// One line: the file's path, what went wrong, and the fix.
    pub message: Box<str>,
}

/// What went wrong with an output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The operating system refused to create, write or read the file.
    System,
    /// The file does not start with nami's magic bytes.
    NotAnOutput,
    /// The file has another layout than this build reads.
    FormatVersion,
    /// The file starts as an output but does not hold one: damaged or cut short.
    Malformed,
}

/// What is wrong with a header's text: [`Reason::FormatVersion`] or [`Reason::Malformed`], and
/// what the problem is.
struct Problem {
    /// Why the header is refused.
    reason: Reason,
    /// What is wrong, without the path or the fix.
    text: String,
}

/// Text written into a buffer on the stack, which refuses text past its end.
struct StackText<'buffer> {
    /// The part of the buffer not yet written.
    rest: &'buffer mut [u8],
}

impl BlockLayout {
    /// The number of values the block holds: its cells, ghost cells included, times its
    /// variables.
    #[must_use]
    pub fn values(&self) -> CellCount {
        let values = BlockShape::new(self.extents).values(self.variables);
        assert!(values.value() > 0, "a block holds values");
        assert!(values.value() >= self.variables.value(), "each variable holds a cell");
        values
    }
}

impl BlockNumber {
    /// Creates a block number from its raw `u32` value.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

impl From<String> for Problem {
    /// A header that is damaged: the reason of every problem but another format version.
    fn from(text: String) -> Self {
        Self { reason: Reason::Malformed, text }
    }
}

impl fmt::Write for StackText<'_> {
    /// Appends `text`, or fails when the buffer cannot hold it.
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let rest = mem::take(&mut self.rest);
        let (slot, after) = rest.split_at_mut_checked(s.len()).ok_or(fmt::Error)?;
        slot.copy_from_slice(s.as_bytes());
        self.rest = after;
        Ok(())
    }
}

/// Where each block's values start, in bytes from the start of the data, and where the data
/// ends: the blocks follow one another in order, with nothing between them.
fn offsets(blocks: &[BlockLayout]) -> (Box<[u64]>, u64) {
    assert!(!blocks.is_empty(), "an output holds at least one block");
    let mut next = 0_u64;
    let offsets: Box<[u64]> = blocks
        .iter()
        .map(|block| {
            let offset = next;
            next += u64::from(block.values().value()) * VALUE_BYTES;
            offset
        })
        .collect();
    assert!(offsets.is_sorted_by(|before, after| before < after), "each block holds values");
    (offsets, next)
}

/// The header's text around the time and the steps: the lines before `time`, and the lines
/// after `steps`, with the blocks and the configuration.
fn header_text(
    provenance: Provenance<'_>,
    configuration: &str,
    blocks: &[BlockLayout],
) -> (Box<[u8]>, Box<[u8]>) {
    let Provenance { build, combination, different_build } = provenance;
    let (offsets, _) = offsets(blocks);
    assert_eq!(offsets.len(), blocks.len(), "one offset per block");
    assert!(quotable(combination), "the combination is one quotable line");
    assert!(quotable(different_build), "the different build's fields are one quotable line");
    let line = |text: &mut String, key: &str, value: fmt::Arguments<'_>| {
        writeln!(text, "{key} = {value}").expect("writing to a String cannot fail");
    };
    let mut head = String::new();
    line(&mut head, "format_version", format_args!("{FORMAT_VERSION}"));
    line(&mut head, "results_version", format_args!("{RESULTS_VERSION}"));
    let [commit, rustc, cargo_lock, target, cpu_flags] = build.texts();
    line(&mut head, commit.0, format_args!("\"{}\"", commit.1));
    line(&mut head, "tree", format_args!("{}", build.tree.text()));
    for (key, value) in [rustc, cargo_lock, target, cpu_flags] {
        line(&mut head, key, format_args!("\"{value}\""));
    }
    line(&mut head, "combination", format_args!("\"{combination}\""));
    line(&mut head, "different_build", format_args!("\"{different_build}\""));
    let mut tail = String::new();
    line(&mut tail, "blocks", format_args!("{}", blocks.len()));
    for (block, offset) in blocks.iter().zip(&offsets) {
        let axis = |first: CellIndex, extent: AxisExtent| {
            format!("{} {} {}", first.value(), extent.interior.value(), extent.ghosts.value())
        };
        let ([x_first, y_first, z_first], extents) = (block.first, block.extents);
        let along_x = axis(x_first, extents.row);
        let along_y = axis(y_first, extents.along_y);
        let along_z = axis(z_first, extents.along_z);
        let variables = block.variables.value();
        let layout = format_args!("{offset} {variables} {along_x} {along_y} {along_z}");
        line(&mut tail, "block", layout);
    }
    line(&mut tail, "configuration", format_args!("{}", configuration.len()));
    tail.push_str(configuration);
    (head.into_bytes().into_boxed_slice(), tail.into_bytes().into_boxed_slice())
}

impl Writer {
    /// Makes the writer for every output of a run whose provenance, configuration and blocks are
    /// given. All the allocation of the outputs happens here, at init.
    #[must_use]
    pub fn new(provenance: Provenance<'_>, configuration: &str, blocks: &[BlockLayout]) -> Self {
        assert!(!configuration.is_empty(), "every output records its configuration");
        assert!(!provenance.combination.is_empty(), "every output records its combination");
        let count = u32::try_from(blocks.len()).ok().filter(|&count| count <= BLOCKS_MAX);
        assert!(count.is_some(), "an output holds at most {BLOCKS_MAX} blocks, as read reads");
        let (offsets, values_length) = offsets(blocks);
        let (head, tail) = header_text(provenance, configuration, blocks);
        let lengths = blocks.iter().map(BlockLayout::values).collect();
        let written = blocks.iter().map(|_| AtomicBool::new(false)).collect();
        Self { head, tail, offsets, lengths, values_length, written }
    }

    /// Creates the output file at `path`, replacing any file there, writes the preamble and the
    /// header with the simulation's `time` and `steps`, and sizes the file for every block.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses to create, write or size the file.
    pub fn create<'output>(
        &'output mut self,
        path: &'output Path,
        time: f64,
        steps: u64,
    ) -> Result<OutputFile<'output>, OutputError> {
        self.create_with(path, Moment { time, steps }, |target: &Path| File::create(target))
    }

    /// Does what [`Writer::create`] does at the simulation's moment `when`, in the sink that `open`
    /// creates at `path` instead of a file, so that a test can hand it a sink that refuses.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when `open` or the sink refuses to create, write or size the output.
    pub fn create_with<'output, Out, Open>(
        &'output mut self,
        path: &'output Path,
        when: Moment,
        open: Open,
    ) -> Result<OutputFile<'output, Out>, OutputError>
    where
        Out: Sink,
        Open: FnOnce(&Path) -> io::Result<Out>,
    {
        let Moment { time, steps } = when;
        assert!(time.is_finite(), "the time must be finite: {time}");
        assert!(time >= 0.0, "the time must not be negative: {time}");
        let limit = usize::try_from(PATH_BYTES_LIMIT).expect("a u32 fits in usize");
        let short = path.as_os_str().len() < limit;
        let shown = path.display();
        assert!(short, "an output's path is shorter than {PATH_BYTES_LIMIT} bytes: {shown}");
        for flag in &self.written {
            flag.store(false, Ordering::Relaxed);
        }
        let mut buffer = [0_u8; MOMENT_BYTES_MAX];
        let mut text = StackText { rest: &mut buffer };
        let formatted = write!(text, "time = {time:e}\nsteps = {steps}\n");
        assert!(formatted.is_ok(), "the time and the steps fit in {MOMENT_BYTES_MAX} bytes");
        let unused = text.rest.len();
        let moment = buffer.get(..MOMENT_BYTES_MAX - unused).expect("the text is in the buffer");
        let header_bytes = self.head.len() + moment.len() + self.tail.len();
        let unpadded = PREAMBLE_BYTES + u64::try_from(header_bytes).expect("a header fits in u64");
        let values_start = unpadded.next_multiple_of(VALUE_BYTES);
        let padding = usize::try_from(values_start - unpadded).expect("padding is under 8 bytes");
        let line_breaks = [b'\n'; 8];
        let preamble = [MAGIC, values_start.to_le_bytes()];
        let pieces: [&[u8]; 5] = [
            preamble.as_flattened(),
            &self.head,
            moment,
            &self.tail,
            line_breaks.get(..padding).expect("padding is under 8 bytes"),
        ];

        let refused =
            |error: io::Error| failure(path, Reason::System, &error.to_string(), FIX_WRITE);
        let file = open(path).map_err(refused)?;
        let mut position = 0_u64;
        for piece in pieces {
            file.write_all_at(piece, position).map_err(refused)?;
            position += u64::try_from(piece.len()).expect("a header fits in u64");
        }
        assert_eq!(position, values_start, "the data starts after the header and its padding");
        file.set_len(values_start + self.values_length).map_err(refused)?;
        let writer: &'output Self = self;
        Ok(OutputFile { writer, file, path, values_start })
    }
}

impl<Out: Sink> OutputFile<'_, Out> {
    /// Writes the values of `block` at its offset, without allocating unless the write fails. The
    /// values are the block's storage, in its own layout, with its ghost cells. Each block is
    /// written once.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses the write.
    pub fn write_block(&self, block: BlockNumber, values: &[f64]) -> Result<(), OutputError> {
        let position = usize::try_from(block.value()).expect("a block number fits in usize");
        let writer = self.writer;
        let found = (writer.offsets.get(position), writer.lengths.get(position));
        let (Some(&offset), Some(&length)) = found else {
            panic!("{block:?} must be one of the output's {} blocks", writer.offsets.len());
        };
        assert_eq!(CellCount::from_usize(values.len()), length, "a block's values fill its layout");
        let finite = values.iter().all(|value| value.is_finite());
        assert!(finite, "a value to write is not finite: NaN and infinity are bugs (ADR-0005)");
        let flag = writer.written.get(position).expect("each block has a flag");
        let again = flag.swap(true, Ordering::Relaxed);
        assert!(!again, "{block:?} is written once per output");
        let mut bytes = [0_u8; CHUNK_VALUES * 8];
        let mut file_position = self.values_start + offset;
        for chunk in values.chunks(CHUNK_VALUES) {
            let (slots, _) = bytes.as_chunks_mut::<8>();
            for (slot, value) in slots.iter_mut().zip(chunk) {
                *slot = value.to_le_bytes();
            }
            let used = chunk.len() * 8;
            let part = bytes.get(..used).expect("a chunk fits in the buffer");
            if let Err(error) = self.file.write_all_at(part, file_position) {
                return Err(failure(self.path, Reason::System, &error.to_string(), FIX_WRITE));
            }
            file_position += u64::try_from(used).expect("a chunk's bytes fit in u64");
        }
        let block_end = self.values_start + offset + u64::from(length.value()) * VALUE_BYTES;
        assert_eq!(file_position, block_end, "the values end where the block ends");
        Ok(())
    }

    /// Flushes the file to the disk, so that the output is complete when this returns. Every
    /// block must have been written.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system cannot flush the file.
    pub fn finish(self) -> Result<(), OutputError> {
        let flags = &self.writer.written;
        let unwritten = flags.iter().position(|flag| !flag.load(Ordering::Relaxed));
        assert_eq!(unwritten, None, "every block is written before the output is finished");
        let path = self.path;
        self.file
            .sync_all()
            .map_err(|error| failure(path, Reason::System, &error.to_string(), FIX_WRITE))
    }
}

/// An error for `path` whose message is `path: problem: fix`, on one line.
fn failure(path: &Path, reason: Reason, problem: &str, fix: &str) -> OutputError {
    assert!(!problem.is_empty(), "an error says what went wrong");
    assert!(!fix.is_empty(), "an error names the fix (ADR-0041)");
    let shown = echo(&path.to_string_lossy());
    let message = format!("{shown}: {problem}: {fix}");
    assert!(!message.contains('\n'), "an output error is one line (ADR-0041): {message}");
    OutputError { reason, message: message.into_boxed_str() }
}

/// Reads the output at `path`: its header and every block's values.
///
/// # Errors
///
/// [`Reason::System`] when the file cannot be read, [`Reason::NotAnOutput`] when it does not
/// start as an output, [`Reason::FormatVersion`] when its layout is not this build's, and
/// [`Reason::Malformed`] when it is damaged or cut short, or holds a value that is not finite.
pub fn read(path: &Path) -> Result<Output, OutputError> {
    let bytes = fs::read(path)
        .map_err(|error| failure(path, Reason::System, &error.to_string(), FIX_READ))?;
    let malformed = |problem: &str| failure(path, Reason::Malformed, problem, FIX_MALFORMED);
    if bytes.get(..8) != Some(&MAGIC[..]) {
        let problem = "the file is not a nami output: it does not start with `NAMIDATA`";
        return Err(failure(path, Reason::NotAnOutput, problem, "give the path of an output"));
    }
    let start_field = bytes.get(8..16).and_then(|field| <[u8; 8]>::try_from(field).ok());
    let preamble = start_field.ok_or_else(|| malformed("the preamble is cut short"))?;
    let start_byte = u64::from_le_bytes(preamble);
    if start_byte < PREAMBLE_BYTES || !start_byte.is_multiple_of(VALUE_BYTES) {
        let problem = format!(
            "the data starts at byte {start_byte}, not past the preamble at a multiple of 8"
        );
        return Err(malformed(&problem));
    }
    let start_index = usize::try_from(start_byte).ok();
    let header_bytes = start_index.and_then(|end| bytes.get(16..end));
    let header_text = header_bytes.ok_or_else(|| malformed("the data starts past the file"))?;
    let text = str::from_utf8(header_text).map_err(|_| malformed("the header is not UTF-8"))?;
    let header = parse_header(text).map_err(|problem| {
        let fix = if problem.reason == Reason::FormatVersion {
            FIX_FORMAT_VERSION
        } else {
            FIX_MALFORMED
        };
        failure(path, problem.reason, &problem.text, fix)
    })?;
    let start = start_index.expect("the header was read, so the data's start fits");
    let stored = bytes.get(start..).ok_or_else(|| malformed("the data is cut short"))?;
    let blocks = decode(&header.blocks, stored).map_err(|problem| malformed(&problem))?;
    assert_eq!(blocks.len(), header.blocks.len(), "one block of values per layout");
    Ok(Output { header, blocks })
}

/// Decodes the values of `blocks` from `stored`, the data, which must hold exactly those blocks
/// and only finite values, or says what is wrong with it.
fn decode(blocks: &[BlockLayout], stored: &[u8]) -> Result<Box<[Box<[f64]>]>, String> {
    assert!(!blocks.is_empty(), "a header lists at least one block");
    let (offsets, values_length) = offsets(blocks);
    if u64::try_from(stored.len()).ok() != Some(values_length) {
        return Err("the data is not as long as the header's blocks".to_owned());
    }
    let mut decoded = Vec::with_capacity(blocks.len());
    for (number, (block, &offset)) in blocks.iter().zip(&offsets).enumerate() {
        let first = usize::try_from(offset).expect("an offset within the data fits in usize");
        let length = block.values().to_usize() * 8;
        let values = stored.get(first..first + length).expect("the block lies within the data");
        let (words, _) = values.as_chunks::<8>();
        let block_values: Box<[f64]> = words.iter().map(|word| f64::from_le_bytes(*word)).collect();
        if let Some(index) = block_values.iter().position(|value| !value.is_finite()) {
            return Err(format!(
                "block {number} holds a value that is not finite at index {index}: NaN and \
                 infinity are bugs (ADR-0005)"
            ));
        }
        decoded.push(block_values);
    }
    Ok(decoded.into_boxed_slice())
}

/// Reads the header's text, or says what is wrong with it.
fn parse_header(text: &str) -> Result<Header, Problem> {
    let length = u64::try_from(text.len()).expect("a header's length fits in u64");
    assert!(length.is_multiple_of(VALUE_BYTES), "the reader checked that the data is aligned");
    let mut lines = Lines { rest: text };
    let format_version = lines.number("format_version")?;
    if format_version != u64::from(FORMAT_VERSION) {
        let problem = format!(
            "the file's format_version is {format_version}, and this build reads {FORMAT_VERSION}"
        );
        return Err(Problem { reason: Reason::FormatVersion, text: problem });
    }
    let results_version = u32::try_from(lines.number("results_version")?)
        .map_err(|_| "results_version does not fit in u32".to_owned())?;
    let commit = lines.quoted("commit")?;
    let tree_text = lines.value("tree")?;
    let named = TreeState::from_text(tree_text).filter(|state| state.text() == tree_text);
    let tree = named
        .ok_or_else(|| format!("tree must be clean, dirty or unstamped: `{}`", echo(tree_text)))?;
    let build = BuildFields {
        commit,
        tree,
        rustc: lines.quoted("rustc")?,
        cargo_lock: lines.quoted("cargo_lock")?,
        target: lines.quoted("target")?,
        cpu_flags: lines.quoted("cpu_flags")?,
    };
    let combination = lines.quoted("combination")?;
    let different_build = lines.quoted("different_build")?;
    let time = lines.time()?;
    let steps = lines.number("steps")?;
    let count = lines.number("blocks")?;
    if count == 0 || count > u64::from(BLOCKS_MAX) {
        return Err(format!("blocks must be between 1 and {BLOCKS_MAX}, not {count}").into());
    }
    let read = (0..count).map(|_| lines.block()).collect::<Result<Vec<_>, _>>()?;
    let blocks: Box<[BlockLayout]> = read.iter().map(|&(_, layout)| layout).collect();
    let (expected, _) = offsets(&blocks);
    let found = read.iter().map(|&(offset, _)| offset);
    if !found.eq(expected.iter().copied()) {
        return Err("the blocks' offsets do not follow from their layouts".to_owned().into());
    }
    let configuration = lines.configuration()?;
    assert_eq!(u64::try_from(blocks.len()).ok(), Some(count), "every block line was read");
    Ok(Header {
        format_version: FORMAT_VERSION,
        results_version,
        build,
        combination,
        different_build,
        time,
        steps,
        configuration,
        blocks,
    })
}

/// `text` as nami writes a number: decimal digits only, without a sign or a leading zero.
fn decimal(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let canonical = text == "0" || !text.starts_with('0');
    text.parse::<u64>().ok().filter(|_| digits && canonical)
}

/// The header's text that is still to be read.
struct Lines<'text> {
    /// The text after the lines read so far.
    rest: &'text str,
}

impl<'text> Lines<'text> {
    /// Reads the next line, which must be `key = value`, and returns its value.
    fn value(&mut self, key: &str) -> Result<&'text str, String> {
        assert!(!key.is_empty(), "a header line has a key");
        assert!(!key.contains([' ', '=']), "a key is one word: `{key}`");
        let (line, rest) =
            self.rest.split_once('\n').ok_or_else(|| format!("the header ends before `{key}`"))?;
        let found = line.strip_prefix(key).and_then(|after| after.strip_prefix(" = "));
        let value = found.ok_or_else(|| format!("expected `{key} = …`, found `{}`", echo(line)))?;
        assert!(rest.len() < self.rest.len(), "each line moves the reader forward");
        self.rest = rest;
        Ok(value)
    }

    /// Reads the next line, `key = <a decimal number>`.
    fn number(&mut self, key: &str) -> Result<u64, String> {
        assert!(!key.is_empty(), "a number has a key");
        let value = self.value(key)?;
        decimal(value)
            .ok_or_else(|| format!("{key} must be a decimal number, not `{}`", echo(value)))
    }

    /// Reads the next line, `time = <the time>`, refusing a time that is not finite, is
    /// negative, or is not written as the writer writes it.
    fn time(&mut self) -> Result<f64, String> {
        let value = self.value("time")?;
        let parsed = value.parse::<f64>().ok().filter(|time| format!("{time:e}") == value);
        let time = parsed.filter(|time| time.is_finite() && *time >= 0.0);
        time.ok_or_else(|| {
            format!("time must be a finite time, not negative, not `{}`", echo(value))
        })
    }

    /// Reads the next line, `key = "<text>"`, and returns the text.
    fn quoted(&mut self, key: &str) -> Result<Box<str>, String> {
        assert!(!key.is_empty(), "a quoted field has a key");
        let value = self.value(key)?;
        let inner = value.strip_prefix('"').and_then(|after| after.strip_suffix('"'));
        let checked = inner.filter(|unquoted| quotable(unquoted));
        let text = checked
            .ok_or_else(|| format!("{key} must be one quoted line, not `{}`", echo(value)))?;
        Ok(text.into())
    }

    /// Reads the next line, a block's offset and layout, refusing a layout that holds no values
    /// or more than a [`CellCount`] counts.
    fn block(&mut self) -> Result<(u64, BlockLayout), String> {
        let value = self.value("block")?;
        let mut fields = value.split(' ');
        let leading = fields.next().and_then(decimal);
        let mut numbers = [0_u32; 10];
        let mut complete = leading.is_some();
        for number in &mut numbers {
            let parsed =
                fields.next().and_then(decimal).and_then(|found| u32::try_from(found).ok());
            complete &= parsed.is_some();
            *number = parsed.unwrap_or(0);
        }
        let shape =
            || format!("a block line holds an offset and ten numbers, not `{}`", echo(value));
        let offset = leading.filter(|_| complete && fields.next().is_none()).ok_or_else(shape)?;
        let [
            variables,
            x_first,
            x_cells,
            x_ghosts,
            y_first,
            y_cells,
            y_ghosts,
            z_first,
            z_cells,
            z_ghosts,
        ] = numbers;
        let axes = [(x_cells, x_ghosts), (y_cells, y_ghosts), (z_cells, z_ghosts)];
        let factors = axes.map(|(cells, ghosts)| u64::from(cells) + 2 * u64::from(ghosts));
        let product = factors
            .iter()
            .try_fold(u64::from(variables), |running, &factor| running.checked_mul(factor));
        let counted = product.is_some_and(|values| u32::try_from(values).is_ok());
        if variables == 0 || axes.iter().any(|&(cells, _)| cells == 0) || !counted {
            return Err(format!("block `{value}` holds no values, or more than u32 counts"));
        }
        let [row, along_y, along_z] = axes.map(|(cells, ghosts)| AxisExtent {
            interior: CellCount::new(cells),
            ghosts: CellCount::new(ghosts),
        });
        let layout = BlockLayout {
            first: [x_first, y_first, z_first].map(CellIndex::new),
            extents: Extents { row, along_y, along_z },
            variables: VariableCount::new(variables),
        };
        let values = Some(u64::from(layout.values().value()));
        assert_eq!(values, product, "the layout holds the values that the line counts");
        Ok((offset, layout))
    }

    /// Reads the configuration, the header's last field: its length, then that many bytes, then
    /// nothing but padding.
    fn configuration(mut self) -> Result<Box<str>, String> {
        let length = usize::try_from(self.number("configuration")?)
            .map_err(|_| "the configuration's length does not fit in memory".to_owned())?;
        let split = self.rest.split_at_checked(length);
        let (text, padding) = split.ok_or("the configuration is cut short")?;
        if !padding.bytes().all(|byte| byte == b'\n') || padding.len() >= 8 {
            return Err("the header holds more than the configuration and its padding".to_owned());
        }
        Ok(text.into())
    }
}

impl fmt::Display for OutputError {
    /// Writes the one-line message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for OutputError {}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use base::index::{CellCount, CellIndex};
    use base::rows::{AxisExtent, Extents, VariableCount};

    use super::{
        BlockLayout, BlockNumber, CHUNK_VALUES, FORMAT_VERSION, Header, MAGIC, Output, OutputError,
        Provenance, RESULTS_VERSION, Reason, Writer, failure, read,
    };
    use crate::build_fields::{BuildFields, TreeState};

    // `assert_no_allocations` sees allocations through the counting allocator that the crate
    // root declares for the whole test binary.

    /// A file for one test, in the temporary directory, that no other test or process uses.
    struct Scratch(PathBuf);

    impl Scratch {
        /// A path named after the test and the process.
        fn new(test: &str) -> Self {
            assert!(!test.is_empty(), "a scratch file is named after its test");
            Self(env::temp_dir().join(format!("nami-output-{test}-{}.out", process::id())))
        }
    }

    impl Drop for Scratch {
        /// Removes the file, if the test made one.
        fn drop(&mut self) {
            drop(fs::remove_file(&self.0));
        }
    }

    /// An axis of `interior` cells without ghost cells.
    fn axis(interior: u32) -> AxisExtent {
        AxisExtent { interior: CellCount::new(interior), ghosts: CellCount::new(0) }
    }

    /// An axis of `interior` cells with one ghost cell on each side.
    fn ghosted(interior: u32) -> AxisExtent {
        AxisExtent { interior: CellCount::new(interior), ghosts: CellCount::new(1) }
    }

    /// Three blocks of different shapes, each at another place in the domain:
    ///
    /// - a row of 4 cells with one ghost cell on each side, one variable: 6 values, 48 bytes, first
    ///   at (0, 0, 0);
    /// - 2 × 3 × 1 cells without ghost cells, two variables: 12 values, 96 bytes, first at (4, 7,
    ///   2);
    /// - a row of 661 cells with one ghost cell on each side, one variable: 663 values, more than
    ///   the writer's buffer holds and not a multiple of it, first at (6, 0, 9).
    fn layouts() -> Box<[BlockLayout]> {
        let row = Extents { row: ghosted(4), along_y: axis(1), along_z: axis(1) };
        let plane = Extents { row: axis(2), along_y: axis(3), along_z: axis(1) };
        let long = Extents { row: ghosted(661), along_y: axis(1), along_z: axis(1) };
        let one = VariableCount::new(1);
        let placed = |cells: [u32; 3]| cells.map(CellIndex::new);
        Box::new([
            BlockLayout { first: placed([0, 0, 0]), extents: row, variables: one },
            BlockLayout {
                first: placed([4, 7, 2]),
                extents: plane,
                variables: VariableCount::new(2),
            },
            BlockLayout { first: placed([6, 0, 9]), extents: long, variables: one },
        ])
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

    /// A header with a field of every kind, none of them empty, and made-up build fields.
    fn header() -> Header {
        Header {
            format_version: FORMAT_VERSION,
            results_version: RESULTS_VERSION,
            build: made_up_build(),
            combination: "LinearAdvection, Llf, DonorCell, ForwardEuler, Cartesian".into(),
            different_build: "rustc,cargo_lock".into(),
            time: 1.0 / 3.0,
            steps: 12_345,
            configuration: "[run]\nend_time = 0.25\nname = \"pulse\"\n\n[mesh]\ncells = 64\n"
                .into(),
            blocks: layouts(),
        }
    }

    /// Values that test every bit: in every other cell one of signed zeros, the smallest and
    /// largest magnitudes, and inexact fractions, starting at a different one in each block;
    /// between them, a ramp scaled by the block's `seed`.
    fn values(count: CellCount, block: u32, seed: f64) -> Vec<f64> {
        let special =
            [-0.0, 0.0, f64::MIN_POSITIVE, 5.0e-324, f64::MAX, -f64::MAX, 0.1, -1.0 / 3.0];
        let value = |cell: CellIndex| {
            let position = cell.value();
            let rotated = (position.div_euclid(2) + block).rem_euclid(8);
            let pick = usize::try_from(rotated).expect("a small index");
            let ramp = seed * (1.0 + f64::from(position)) / 7.0;
            let chosen = special.get(pick).copied().expect("the index is below 8");
            if position.is_multiple_of(2) { chosen } else { ramp }
        };
        let values: Vec<f64> = count.indices().map(value).collect();
        assert_eq!(CellCount::from_usize(values.len()), count, "one value per cell");
        values
    }

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    /// The values of each block of `layouts()`, different from block to block.
    fn block_values() -> Vec<Vec<f64>> {
        let seeds = [1.5, -7.25, 0.3];
        let layouts = layouts();
        let numbered = layouts.iter().zip(seeds).zip(0_u32..);
        let blocks: Vec<Vec<f64>> =
            numbered.map(|((layout, seed), block)| values(layout.values(), block, seed)).collect();
        assert_ne!(bits(&blocks[0][..6]), bits(&blocks[1][..6]), "the blocks differ");
        blocks
    }

    /// The writer for outputs with the header's build, combination, different build's fields,
    /// configuration and blocks.
    fn writer(header: &Header) -> Writer {
        assert_eq!(header.format_version, FORMAT_VERSION, "this build writes its own format");
        assert_eq!(header.results_version, RESULTS_VERSION, "this build writes its own results");
        let Header { build, combination, different_build, configuration, blocks, .. } = header;
        Writer::new(Provenance { build, combination, different_build }, configuration, blocks)
    }

    /// Writes `header` with the given values for each block, the last block first.
    fn write(path: &Scratch, header: &Header, blocks: &[Vec<f64>]) {
        assert_eq!(blocks.len(), header.blocks.len(), "values for every block");
        let mut writer = writer(header);
        let file = writer
            .create(&path.0, header.time, header.steps)
            .expect("the scratch file can be written");
        for (position, values) in blocks.iter().enumerate().rev() {
            let block = BlockNumber::new(u32::try_from(position).expect("three blocks"));
            let written = file.write_block(block, values);
            assert!(written.is_ok(), "the scratch file can be written: {written:?}");
        }
        file.finish().expect("the scratch file can be flushed");
    }

    /// The data's start, the header's text without its padding, and the data, of the output at
    /// `path`.
    fn parts(path: &Scratch) -> (u64, String, Vec<u8>) {
        let bytes = fs::read(&path.0).expect("the output can be read as bytes");
        assert_eq!(bytes.get(..8), Some(&MAGIC[..]), "the file is an output");
        let preamble = bytes.get(8..16).and_then(|field| field.try_into().ok());
        let start = u64::from_le_bytes(preamble.expect("a preamble"));
        let first = usize::try_from(start).expect("a small file");
        let text = str::from_utf8(bytes.get(16..first).expect("a header")).expect("UTF-8");
        // The configuration ends in one line break, which the padding's line breaks follow.
        let unpadded = format!("{}\n", text.trim_end_matches('\n'));
        (start, unpadded, bytes.get(first..).expect("the data").to_vec())
    }

    /// Writes an output whose header is `text`, padded as the writer pads it, before `stored`.
    fn forge(path: &Scratch, text: &str, stored: &[u8]) {
        let unpadded = 16 + text.len();
        let padded = format!("{text}{}", "\n".repeat(unpadded.next_multiple_of(8) - unpadded));
        let start = u64::try_from(16 + padded.len()).expect("a small header");
        assert!(start.is_multiple_of(8), "the forged data starts aligned");
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&start.to_le_bytes());
        bytes.extend_from_slice(padded.as_bytes());
        bytes.extend_from_slice(stored);
        fs::write(&path.0, bytes).expect("the scratch file can be written");
    }

    /// Writes a valid output, changes its header with `edit`, and reads it back.
    fn edited<Edit: FnOnce(&str) -> String>(test: &str, edit: Edit) -> Result<Output, OutputError> {
        let path = Scratch::new(test);
        write(&path, &header(), &block_values());
        assert!(read(&path.0).is_ok(), "the output reads before the edit");
        let (_, text, stored) = parts(&path);
        let changed = edit(&text);
        assert_ne!(changed, text, "the edit changes the header");
        forge(&path, &changed, &stored);
        read(&path.0)
    }

    /// Writes a valid output, changes its header with `edit`, and returns the reader's error.
    fn refused<Edit: FnOnce(&str) -> String>(test: &str, edit: Edit) -> OutputError {
        edited(test, edit).expect_err("the edited output is refused")
    }

    // Goal: what is written is read back bit for bit, in every block, with the blocks written last
    // first: signed zeros, subnormals and the largest values included.
    #[test]
    fn write_then_read_round_trips_bits() {
        let path = Scratch::new("round-trip");
        let blocks = block_values();
        write(&path, &header(), &blocks);
        let output = read(&path.0).expect("an output that was written can be read");
        assert_eq!(output.blocks.len(), blocks.len());
        for (read_back, written) in output.blocks.iter().zip(&blocks) {
            assert_eq!(bits(read_back), bits(written));
        }
    }

    // Goal: a block longer than the writer's buffer, and not a multiple of it, is written in
    // several chunks, each at its place: a writer that wrote only the first chunk, or wrote
    // every chunk at the block's start, fails this.
    #[test]
    fn a_block_longer_than_the_write_buffer_round_trips() {
        let path = Scratch::new("long-block");
        let blocks = block_values();
        let long = blocks.get(2).expect("the third block is the long one");
        assert!(long.len() > CHUNK_VALUES, "the block crosses a chunk boundary");
        assert!(!long.len().is_multiple_of(CHUNK_VALUES), "its last chunk is partial");
        write(&path, &header(), &blocks);
        let output = read(&path.0).expect("an output that was written can be read");
        assert_eq!(bits(output.blocks.get(2).expect("three blocks")), bits(long));
    }

    // Goal: the header keeps every version field, every build field, the combination, the time
    // and step count, the configuration and the block layouts, exactly as given: build fields
    // that differ from the running build's read back as written, not as the running build's.
    #[test]
    fn header_records_every_version_field() {
        let path = Scratch::new("header");
        let header = header();
        assert_ne!(header.build, BuildFields::current(), "the build fields are made up");
        write(&path, &header, &block_values());
        let output = read(&path.0).expect("an output that was written can be read");
        assert_eq!(output.header.format_version, FORMAT_VERSION);
        assert_eq!(output.header.results_version, RESULTS_VERSION);
        assert_eq!(output.header.build, header.build);
        assert_eq!(output.header.combination, header.combination);
        assert_eq!(output.header.different_build, header.different_build);
        assert_eq!(output.header.time.to_bits(), header.time.to_bits());
        assert_eq!(output.header.steps, header.steps);
        assert_eq!(output.header.configuration, header.configuration);
        assert_eq!(output.header.blocks, header.blocks);
        assert_eq!(output.header, header);
    }

    // Goal: the reader returns the results version that the file records, not its own, so that a
    // reader can tell results of another version apart.
    #[test]
    fn another_results_version_is_read_as_recorded() {
        let later = RESULTS_VERSION + 1;
        let output = edited("results-version", |text| {
            text.replacen(
                &format!("\nresults_version = {RESULTS_VERSION}\n"),
                &format!("\nresults_version = {later}\n"),
                1,
            )
        });
        let read_back = output.expect("another results version is read");
        assert_eq!(read_back.header.results_version, later);
    }

    // Goal: each block's values lie at the offset its header line gives, from the start of the
    // data, as raw little-endian f64, and the data starts at a multiple of eight bytes.
    #[test]
    fn blocks_land_at_their_offsets() {
        let path = Scratch::new("offsets");
        let blocks = block_values();
        write(&path, &header(), &blocks);
        let bytes = fs::read(&path.0).expect("the output can be read as bytes");
        assert_eq!(bytes.get(..8), Some(&MAGIC[..]));
        let (written_start, text, _) = parts(&path);
        assert!(written_start.is_multiple_of(8), "the data starts aligned");
        let start = usize::try_from(written_start).expect("a small file");
        // Block 0 holds 6 values, 48 bytes, and block 1 12 values, 96 bytes.
        assert!(text.contains("\nblock = 0 1 0 4 1 0 1 0 0 1 0\n"), "{text}");
        assert!(text.contains("\nblock = 48 2 4 2 0 7 3 0 2 1 0\n"), "{text}");
        assert!(text.contains("\nblock = 144 1 6 661 1 0 1 0 9 1 0\n"), "{text}");
        for (offset, values) in [0, 48, 144].into_iter().zip(&blocks) {
            let expected: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
            let found = bytes.get(start + offset..start + offset + expected.len());
            assert_eq!(found, Some(&expected[..]));
        }
        assert_eq!(bytes.len(), start + 144 + 663 * 8, "nothing follows the last block");
    }

    // Goal: an output written after init allocates nothing, from creating its file to finishing
    // it (ADR-0003): the second output of a run is written under the allocation guard, and reads
    // back with its own time and steps.
    #[test]
    fn writing_an_output_after_init_does_not_allocate() {
        let path_first = Scratch::new("no-allocation-first");
        let path_second = Scratch::new("no-allocation-second");
        let header = header();
        let blocks = block_values();
        let mut writer = writer(&header);
        let first = writer
            .create(&path_first.0, header.time, header.steps)
            .expect("the scratch file can be written");
        for (number, values) in (0_u32..).zip(&blocks) {
            let written = first.write_block(BlockNumber::new(number), values);
            assert!(written.is_ok(), "the scratch file can be written: {written:?}");
        }
        first.finish().expect("the scratch file can be flushed");
        alloc_guard::assert_no_allocations(|| {
            let second = writer
                .create(&path_second.0, 2.5, 20_000)
                .expect("the scratch file can be written");
            for (number, values) in (0_u32..).zip(&blocks) {
                let written = second.write_block(BlockNumber::new(number), values);
                assert!(written.is_ok(), "the scratch file can be written");
            }
            second.finish().expect("the scratch file can be flushed");
        });
        let output = read(&path_second.0).expect("the second output can be read");
        assert_eq!((output.header.time, output.header.steps), (2.5, 20_000));
    }

    // Goal: an output in a directory that does not exist is refused with an error that names
    // the path and the fix.
    #[test]
    fn an_output_in_a_missing_directory_names_its_path() {
        let directory = Scratch::new("missing-directory");
        let path = directory.0.join("output.nami");
        let header = header();
        let mut writer = writer(&header);
        let created = writer.create(&path, header.time, header.steps);
        let error = created.expect_err("a missing directory is refused");
        assert_eq!(error.reason, Reason::System);
        let shown = path.display().to_string();
        assert!(error.message.starts_with(&shown), "{}", error.message);
        assert!(error.message.contains("check that the directory exists"), "{}", error.message);
    }

    // Goal: a path that holds a line break and a carriage return is shown escaped, as the
    // command line shows a path, so that the error stays one line that names the real path.
    #[test]
    fn a_path_with_control_characters_is_shown_escaped() {
        let directory = Scratch::new("control\n\rcharacters");
        let path = directory.0.join("output.nami");
        let error = read(&path).expect_err("a file in a missing directory cannot be read");
        assert_eq!(error.reason, Reason::System);
        let shown = path.display().to_string().replace('\n', "\\n").replace('\r', "\\r");
        assert!(error.message.starts_with(&format!("{shown}: ")), "{}", error.message);
        assert!(!error.message.contains(['\n', '\r']), "one line: {}", error.message);
        assert!(error.message.contains("control\\n\\rcharacters"), "{}", error.message);
    }

    // Goal: a problem that holds a line break, such as a sink's error text, is a programmer
    // error: the path is escaped, but the problem is written as it is, and an error is one line.
    #[test]
    #[should_panic(expected = "an output error is one line")]
    fn a_problem_with_a_line_break_is_rejected() {
        drop(failure(Path::new("output.nami"), Reason::System, "a\nb", "write it again"));
    }

    // Goal: a file that is not an output is refused with its own reason, not misread.
    #[test]
    fn a_file_that_is_not_an_output_is_refused() {
        let path = Scratch::new("not-output");
        fs::write(&path.0, b"format_version = 1\n").expect("the scratch file can be written");
        let error = read(&path.0).expect_err("a text file is not an output");
        assert_eq!(error.reason, Reason::NotAnOutput);
        assert!(error.message.contains("NAMIDATA"), "{}", error.message);
    }

    // Goal: an output of another format version is refused with a message that names both
    // versions, so that a reader never misreads a layout it does not know.
    #[test]
    fn another_format_version_is_refused() {
        let error = refused("version", |text| {
            text.replacen(
                &format!("format_version = {FORMAT_VERSION}\n"),
                "format_version = 7\n",
                1,
            )
        });
        assert_eq!(error.reason, Reason::FormatVersion);
        assert!(
            error.message.contains(&format!("is 7, and this build reads {FORMAT_VERSION}")),
            "{}",
            error.message
        );
    }

    // Goal: a number with a leading zero is refused as damage, not read as another number: the
    // reader never panics on a header it did not write.
    #[test]
    fn a_number_with_a_leading_zero_is_refused() {
        let error = refused("leading-zero", |text| {
            text.replacen(
                &format!("format_version = {FORMAT_VERSION}\n"),
                "format_version = 02\n",
                1,
            )
        });
        assert_eq!(error.reason, Reason::Malformed);
        assert!(error.message.contains("must be a decimal number, not `02`"), "{}", error.message);
    }

    // Goal: a damaged header line that holds a carriage return and an escape is refused with
    // both escaped, by every check that quotes the line or its value, so that the file's text
    // cannot rewrite the terminal that shows the one-line error.
    #[test]
    fn a_header_line_with_control_characters_is_shown_escaped() {
        let tree = header().build.tree.text();
        let cases: [(&str, String, String, &str); 6] = [
            (
                "control-key",
                "\nresults_version = ".to_owned(),
                "\nresults\r\x1b_version = ".to_owned(),
                "expected `results_version = …`, found `results\\r\\u{1b}_version = ",
            ),
            (
                "control-number",
                "\nresults_version = ".to_owned(),
                "\nresults_version = \r\x1b".to_owned(),
                "results_version must be a decimal number, not `\\r\\u{1b}",
            ),
            (
                "control-quoted",
                "\ncommit = \"".to_owned(),
                "\ncommit = \"\r\x1b".to_owned(),
                "commit must be one quoted line, not `\"\\r\\u{1b}",
            ),
            (
                "control-tree",
                format!("\ntree = {tree}\n"),
                "\ntree = \r\x1b\n".to_owned(),
                "tree must be clean, dirty or unstamped: `\\r\\u{1b}`",
            ),
            (
                "control-time",
                "\ntime = ".to_owned(),
                "\ntime = \r\x1b".to_owned(),
                "time must be a finite time, not negative, not `\\r\\u{1b}",
            ),
            (
                "control-block",
                "\nblock = ".to_owned(),
                "\nblock = \r\x1b".to_owned(),
                "a block line holds an offset and ten numbers, not `\\r\\u{1b}",
            ),
        ];
        for (test, from, into, problem) in cases {
            let error = refused(test, |text| text.replacen(&from, &into, 1));
            assert_eq!(error.reason, Reason::Malformed, "{test}: {}", error.message);
            assert!(error.message.contains(problem), "{test}: {}", error.message);
            assert!(!error.message.contains(['\r', '\x1b']), "{test}: {}", error.message);
        }
    }

    // Goal: a line with another key than the header's order calls for is refused.
    #[test]
    fn a_wrong_key_is_refused() {
        let error = refused("wrong-key", |text| {
            text.replacen("results_version = ", "result_version = ", 1)
        });
        assert_eq!(error.reason, Reason::Malformed);
        assert!(error.message.contains("expected `results_version = …`"), "{}", error.message);
    }

    // Goal: a tree state other than clean, dirty or unstamped is refused.
    #[test]
    fn an_unknown_tree_state_is_refused() {
        let error = refused("tree", |text| {
            let tree = header().build.tree.text();
            text.replacen(&format!("\ntree = {tree}\n"), "\ntree = true\n", 1)
        });
        assert_eq!(error.reason, Reason::Malformed);
        assert!(
            error.message.contains("tree must be clean, dirty or unstamped"),
            "{}",
            error.message
        );
    }

    // Goal: a block line with a number spelt with a sign is refused, not read as the number.
    #[test]
    fn a_bad_block_line_is_refused() {
        let error =
            refused("block-line", |text| text.replacen("\nblock = 48 ", "\nblock = +48 ", 1));
        assert_eq!(error.reason, Reason::Malformed);
        assert!(error.message.contains("holds an offset and ten numbers"), "{}", error.message);
    }

    // Goal: a block whose offset is not where the layouts before it end is refused, so that no
    // block is read from another block's bytes.
    #[test]
    fn an_offset_that_does_not_follow_from_the_layouts_is_refused() {
        let error = refused("offset", |text| text.replacen("\nblock = 48 ", "\nblock = 56 ", 1));
        assert_eq!(error.reason, Reason::Malformed);
        assert!(error.message.contains("do not follow from their layouts"), "{}", error.message);
    }

    // Goal: a configuration longer than the header holds is refused.
    #[test]
    fn a_cut_short_configuration_is_refused() {
        let length = header().configuration.len();
        let error = refused("configuration", |text| {
            text.replacen(
                &format!("\nconfiguration = {length}\n"),
                &format!("\nconfiguration = {}\n", length + 100),
                1,
            )
        });
        assert_eq!(error.reason, Reason::Malformed);
        assert!(error.message.contains("the configuration is cut short"), "{}", error.message);
    }

    // Goal: text after the configuration, other than the padding's line breaks, is refused.
    #[test]
    fn text_after_the_configuration_is_refused() {
        let error = refused("after-configuration", |text| format!("{text}extra = 1\n"));
        assert_eq!(error.reason, Reason::Malformed);
        assert!(
            error.message.contains("more than the configuration and its padding"),
            "{}",
            error.message
        );
    }

    // Goal: an output cut short in its data is refused as malformed, not read with missing
    // values.
    #[test]
    fn a_cut_short_output_is_refused() {
        let path = Scratch::new("cut-short");
        write(&path, &header(), &block_values());
        let (_, text, stored) = parts(&path);
        forge(&path, &text, stored.get(..stored.len() - 8).expect("the output has data"));
        let error = read(&path.0).expect_err("a cut output is malformed");
        assert_eq!(error.reason, Reason::Malformed);
        assert!(error.message.contains("not as long as the header's blocks"), "{}", error.message);
    }

    // Goal: a NaN in the data is refused, naming the block and the index: NaN is always a bug
    // (ADR-0005), and a restart must not start from one.
    #[test]
    fn a_value_that_is_not_finite_is_refused() {
        let path = Scratch::new("nan-data");
        write(&path, &header(), &block_values());
        let (_, text, mut stored) = parts(&path);
        let slot = stored.get_mut(48 + 3 * 8..48 + 4 * 8).expect("block 1 holds a fourth value");
        slot.copy_from_slice(&f64::NAN.to_le_bytes());
        forge(&path, &text, &stored);
        let error = read(&path.0).expect_err("a NaN is refused");
        assert_eq!(error.reason, Reason::Malformed);
        assert!(
            error.message.contains("block 1 holds a value that is not finite at index 3"),
            "{}",
            error.message
        );
    }

    // Goal: a data start inside the preamble, or not at a multiple of eight bytes, is refused
    // with the byte it names, not reported as lying past the file.
    #[test]
    fn a_start_inside_the_preamble_or_unaligned_is_refused() {
        let path = Scratch::new("start");
        write(&path, &header(), &block_values());
        let bytes = fs::read(&path.0).expect("the output can be read as bytes");
        for start in [8_u64, 17] {
            let mut damaged = bytes.clone();
            let field = damaged.get_mut(8..16).expect("the preamble");
            field.copy_from_slice(&start.to_le_bytes());
            fs::write(&path.0, &damaged).expect("the scratch file can be written");
            let error = read(&path.0).expect_err("the data's start is refused");
            assert_eq!(error.reason, Reason::Malformed);
            assert!(
                error.message.contains(&format!("the data starts at byte {start},")),
                "{}",
                error.message
            );
        }
    }

    // Goal: a block's values that do not fill its layout are a programmer error.
    #[test]
    #[should_panic(expected = "a block's values fill its layout")]
    fn a_block_of_the_wrong_length_is_rejected() {
        let path = Scratch::new("wrong-length");
        let header = header();
        let mut writer = writer(&header);
        let file = writer
            .create(&path.0, header.time, header.steps)
            .expect("the scratch file can be written");
        assert_eq!(layouts()[0].values(), CellCount::new(6), "block 0 holds six values");
        drop(file.write_block(BlockNumber::new(0), &[1.0; 5]));
    }

    // Goal: a value that is not finite is never written: NaN is always a bug (ADR-0005).
    #[test]
    #[should_panic(expected = "a value to write is not finite")]
    fn a_value_that_is_not_finite_is_not_written() {
        let path = Scratch::new("nan");
        let header = header();
        let mut writer = writer(&header);
        let file = writer
            .create(&path.0, header.time, header.steps)
            .expect("the scratch file can be written");
        let values = [1.0, 2.0, f64::INFINITY, 4.0, 5.0, 6.0];
        assert_eq!(CellCount::from_usize(values.len()), layouts()[0].values(), "block 0's length");
        drop(file.write_block(BlockNumber::new(0), &values));
    }

    // Goal: a block number past the header's blocks is a programmer error.
    #[test]
    #[should_panic(expected = "must be one of the output's 3 blocks")]
    fn a_block_past_the_layout_is_rejected() {
        let path = Scratch::new("past");
        let header = header();
        let mut writer = writer(&header);
        let file = writer
            .create(&path.0, header.time, header.steps)
            .expect("the scratch file can be written");
        assert_eq!(layouts().len(), 3, "the blocks are numbered 0 to 2");
        drop(file.write_block(BlockNumber::new(3), &[1.0; 6]));
    }

    // Goal: an output with a block never written is not finished as if it were complete.
    #[test]
    #[should_panic(expected = "every block is written before the output is finished")]
    fn finishing_before_every_block_is_written_is_rejected() {
        let path = Scratch::new("unfinished");
        let header = header();
        let mut writer = writer(&header);
        let file = writer
            .create(&path.0, header.time, header.steps)
            .expect("the scratch file can be written");
        let blocks = block_values();
        let written = file.write_block(BlockNumber::new(0), &blocks[0]);
        assert!(written.is_ok(), "block 0 is written, and blocks 1 and 2 are not");
        drop(file.finish());
    }

    // Goal: a block written twice in one output is a programmer error, which would otherwise
    // hide a block that is never written.
    #[test]
    #[should_panic(expected = "BlockNumber(0) is written once per output")]
    fn a_block_written_twice_is_rejected() {
        let path = Scratch::new("twice");
        let header = header();
        let mut writer = writer(&header);
        let file = writer
            .create(&path.0, header.time, header.steps)
            .expect("the scratch file can be written");
        let blocks = block_values();
        let written = file.write_block(BlockNumber::new(0), &blocks[0]);
        assert!(written.is_ok(), "block 0 is written once");
        drop(file.write_block(BlockNumber::new(0), &blocks[0]));
    }

    // Goal: an output without blocks is a programmer error.
    #[test]
    #[should_panic(expected = "an output holds at least one block")]
    fn an_output_without_blocks_is_rejected() {
        let header = Header { blocks: Box::new([]), ..header() };
        drop(writer(&header));
    }

    // Goal: a combination that the header cannot quote is a programmer error.
    #[test]
    #[should_panic(expected = "the combination is one quotable line")]
    fn an_unquotable_combination_is_rejected() {
        let header = Header { combination: "Llf\nHlle".into(), ..header() };
        drop(writer(&header));
    }

    // Goal: an output that does not record its configuration is a programmer error (ADR-0041).
    #[test]
    #[should_panic(expected = "every output records its configuration")]
    fn an_output_without_a_configuration_is_rejected() {
        let header = Header { configuration: "".into(), ..header() };
        drop(writer(&header));
    }

    // Goal: an output that does not record its combination is a programmer error (ADR-0041).
    #[test]
    #[should_panic(expected = "every output records its combination")]
    fn an_output_without_a_combination_is_rejected() {
        let header = Header { combination: "".into(), ..header() };
        drop(writer(&header));
    }

    // Goal: a path too long to open without allocating is a programmer error.
    #[test]
    #[should_panic(expected = "an output's path is shorter than 384 bytes")]
    fn a_path_of_384_bytes_is_rejected() {
        let directory = env::temp_dir();
        // `join` adds a separator only when the directory does not already end in one, as a
        // `TMPDIR` of `/tmp/` does, so the length is measured after joining a one-byte name.
        let length = directory.join("p").as_os_str().len();
        assert!(length < 380, "the temporary directory leaves room for a name");
        let path = directory.join("p".repeat(385 - length));
        assert_eq!(path.as_os_str().len(), 384, "the path is exactly the limit");
        let header = header();
        drop(writer(&header).create(&path, header.time, header.steps));
    }

    // Goal: a time that is not finite is a programmer error.
    #[test]
    #[should_panic(expected = "the time must be finite")]
    fn a_time_that_is_not_finite_is_rejected() {
        let path = Scratch::new("time-infinite");
        let header = header();
        drop(writer(&header).create(&path.0, f64::INFINITY, header.steps));
    }

    // Goal: a negative time is a programmer error.
    #[test]
    #[should_panic(expected = "the time must not be negative")]
    fn a_negative_time_is_rejected() {
        let path = Scratch::new("time-negative");
        let header = header();
        drop(writer(&header).create(&path.0, -0.5, header.steps));
    }
}
