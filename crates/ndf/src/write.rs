//! Writing a `.ndf` output, complete or not at all (ADR-20261217-0003, points 5 and 6).
//!
//! A [`Layout`] gives every block record's file and offset before anything is written: the
//! blocks are dealt to the record files in contiguous ranges of the tree's order, as even as
//! they can be, and within a file each record follows the one before it. One [`Writer`] per
//! output, made at init, does all the allocation: it holds the index's text
//! around the time and the steps, the block table, the configuration, each block's record and
//! a flag per variable of each block. [`Writer::begin`], [`OutputWrite::write`] and
//! [`OutputWrite::finish`] then allocate nothing unless they fail (ADR-0003): they build each
//! path on the stack, below the 384 bytes that the standard library converts on the stack, and
//! take the caller's buffers of values.
//!
//! The steps of a write, for the output time `NNNNNN`:
//!
//! 1. [`Writer::begin`] creates the output's directory `<run>/<name>/` if it is missing, removes a
//!    `NNNNNN.ndf.partial/` or `NNNNNN.ndf.old/` that a crash left, and creates
//!    `NNNNNN.ndf.partial/` and its record files, each at its length;
//! 2. [`OutputWrite::write`] writes one variable of one block with `write_at`, in any order, and
//!    from any thread that shares the [`OutputWrite`];
//! 3. [`OutputWrite::finish`] writes `blocks`, `configuration.toml` and `index.toml`, syncs every
//!    file, renames an existing `NNNNNN.ndf/` to `NNNNNN.ndf.old/`, renames the new directory into
//!    place and removes the old one (ADR-20261217-0001, point 7).
//!
//! A directory is removed file by file, with `fs::remove_file` for each file that a writer
//! names and then `fs::remove_dir`, since `fs::remove_dir_all` allocates. The record files go
//! whatever count of them the left output time had: in each width of name, from `data-000`,
//! `data-0000` or `data-00000`, they are counted up to the first that is missing and removed
//! from the last down, so that a removal a crash stops leaves no gap for the next one. An
//! output directory holds only such files, so one that holds another is an error that names it.

use core::fmt::{self, Write as _};
use core::sync::atomic::{AtomicBool, Ordering};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::FileExt as _;
use std::path::Path;

use crate::blocks::{self, BlockNumber, FileNumber, Key, RECORD_BYTES, Record, TableShape};
use crate::error::{Error, FIX_FOREIGN, FIX_WRITE, Place, Reason};
use crate::index::{self, Description, MOMENT_BYTES_MAX, Moment, ValueType, VariableNumber};
use crate::names::{
    CONFIGURATION_FILE, DIRECTORY_NAME_BYTES_MAX, DirectoryName, FILE_NAME_BYTES_MAX, INDEX_FILE,
    NUMBER_MAX, OLD_SUFFIX, PARTIAL_SUFFIX, RECORD_FILES_MAX, RecordFileName, TABLE_FILE,
};
use crate::toml::Source;

/// The bytes that every path the writer opens stays under: the standard library opens a
/// shorter path from a buffer on the stack, and copies a longer one to the heap.
pub const PATH_BYTES_LIMIT: u32 = 384;

/// The bytes of the buffer that a path is built in.
const PATH_BUFFER_BYTES: usize = 384;

/// The bytes that [`OutputWrite::write`] converts per write: the length of its buffer on the
/// stack.
const CHUNK_BYTES: usize = 4096;

/// For each width of a record file's number, three, four and five digits, the most record files
/// whose names take it: a removal tries each width, since a left output time may have had any
/// count.
const RECORD_FILE_WIDTH_COUNTS: [u32; 3] = [1_000, 10_000, RECORD_FILES_MAX];

/// How an output's blocks are stored: their keys and the count of record files.
#[derive(Clone, Copy, Debug)]
pub struct Layout<'keys> {
    /// Each block's key, in the tree's order: sorted, each once.
    pub keys: &'keys [Key],
    /// The record files, from 1 to the count of blocks: one per node (ADR-20261217-0001,
    /// point 4).
    pub file_count: u32,
}

/// The values of one variable of one block, in the type that the variable declares, `i`
/// fastest, then `j`, then `k`: the caller's buffer.
#[derive(Clone, Copy, Debug)]
pub enum Values<'values> {
    /// Values of a variable of type `f64`.
    F64(&'values [f64]),
    /// Values of a variable of type `f32`.
    F32(&'values [f32]),
}

/// What every output time of one output shares, made once at init.
#[derive(Debug)]
pub struct Writer {
    /// The output's directory, `<run>/<name>`, as the operating system's bytes.
    directory: Box<[u8]>,
    /// The index's lines before `time`.
    head: Box<[u8]>,
    /// The index's lines after `steps`.
    tail: Box<[u8]>,
    /// The file `blocks`.
    table: Box<[u8]>,
    /// The file `configuration.toml`.
    configuration: Box<[u8]>,
    /// Each block's record, in the tree's order.
    records: Box<[Record]>,
    /// Each variable's place in a block's record.
    variables: Box<[Extent]>,
    /// Each record file's length in bytes.
    file_lengths: Box<[u64]>,
    /// The record files of the output time being written.
    files: Box<[Option<File>]>,
    /// Whether each variable of each block of the output time being written has been written,
    /// block by block.
    written: Box<[AtomicBool]>,
}

/// One output time being written: its record files are created and its blocks not yet all
/// written.
#[derive(Debug)]
pub struct OutputWrite<'writer> {
    /// The output's writer, which holds the files and the flags.
    writer: &'writer mut Writer,
    /// The output time's number.
    number: u32,
    /// The time and the steps that its index records.
    moment: Moment,
}

/// Where a variable's values lie in a block's record.
#[derive(Clone, Copy, Debug)]
struct Extent {
    /// The byte, in the record, at which its values start.
    start: u64,
    /// Its values.
    values: u64,
    /// Their type.
    value_type: ValueType,
}

/// A file of an output time's directory.
#[derive(Clone, Copy, Debug)]
enum FileName {
    /// `index.toml`.
    Index,
    /// `configuration.toml`.
    Configuration,
    /// `blocks`.
    Table,
    /// A record file.
    Record(FileNumber),
}

/// Text built in a buffer on the stack, so that building it allocates nothing: a path, or the
/// index's lines of the time and the steps.
struct StackText {
    /// The text's bytes, then unused ones.
    bytes: [u8; PATH_BUFFER_BYTES],
    /// The text's length in bytes.
    length: u32,
    /// The bytes that the text stays under.
    limit: u32,
}

impl fmt::Write for StackText {
    /// Appends `s`, or fails when the text would not stay under its limit.
    fn write_str(&mut self, s: &str) -> fmt::Result {
        assert!(self.length < self.limit, "the text is under its limit");
        let start = usize::try_from(self.length).expect("a u32 fits in usize");
        let end = start + s.len();
        let limit = usize::try_from(self.limit).expect("a u32 fits in usize");
        let slot = self.bytes.get_mut(start..end).filter(|_| end < limit).ok_or(fmt::Error)?;
        slot.copy_from_slice(s.as_bytes());
        self.length = u32::try_from(end).expect("a text below the limit fits in u32");
        assert!(self.length < self.limit, "the text stays under its limit");
        Ok(())
    }
}

impl StackText {
    /// The text `start`, which stays under `limit` bytes as it grows.
    fn new(start: &[u8], limit: u32) -> Self {
        assert!(limit <= PATH_BYTES_LIMIT, "the buffer holds {PATH_BYTES_LIMIT} bytes");
        let below = usize::try_from(limit).expect("a u32 fits in usize");
        assert!(start.len() < below, "the start of a text stays under its limit");
        let mut bytes = [0_u8; PATH_BUFFER_BYTES];
        let slot = bytes.get_mut(..start.len()).expect("the start fits the buffer");
        slot.copy_from_slice(start);
        let length = u32::try_from(start.len()).expect("the start's length fits in u32");
        Self { bytes, length, limit }
    }

    /// The text built so far.
    fn bytes(&self) -> &[u8] {
        let length = usize::try_from(self.length).expect("a u32 fits in usize");
        let bytes = self.bytes.get(..length).expect("the length is inside the buffer");
        assert!(self.length < self.limit, "the text stays under its limit");
        assert!(self.limit <= PATH_BYTES_LIMIT, "the limit is inside the buffer");
        bytes
    }

    /// The text built so far, as a path.
    fn path(&self) -> &Path {
        let bytes = self.bytes();
        assert!(!bytes.is_empty(), "a path is not empty");
        assert!(!bytes.contains(&0), "a path holds no NUL byte");
        Path::new(OsStr::from_bytes(bytes))
    }
}

/// The records of blocks of `record_length` bytes with the keys `keys`, dealt to `file_count`
/// record files in contiguous ranges of the tree's order, the first files taking one block
/// more when the count does not divide evenly; and each file's length.
fn records_deal(keys: &[Key], file_count: u32, record_length: u64) -> (Box<[Record]>, Box<[u64]>) {
    let count = u32::try_from(keys.len()).expect("the writer checked the count of blocks");
    assert!((1..=count).contains(&file_count), "each record file holds a block");
    let (share, extra) = (count.div_euclid(file_count), count.rem_euclid(file_count));
    let mut records = Vec::with_capacity(keys.len());
    let mut lengths = Vec::with_capacity(usize::try_from(file_count).expect("a u32 fits"));
    let mut remaining = keys.iter();
    for file in 0..file_count {
        let held = share + u32::from(file < extra);
        let mut offset = 0_u64;
        for &key in remaining.by_ref().take(usize::try_from(held).expect("a u32 fits")) {
            let file_number = FileNumber::new(file);
            records.push(Record { key, file: file_number, offset, length: record_length });
            offset += record_length;
        }
        lengths.push(offset);
    }
    assert_eq!(records.len(), keys.len(), "every block has a record");
    assert!(remaining.next().is_none(), "every block is dealt to a file");
    (records.into_boxed_slice(), lengths.into_boxed_slice())
}

/// The paths of one output's directories and files, each built on the stack.
#[derive(Clone, Copy, Debug)]
struct Paths<'directory> {
    /// The output's directory, `<run>/<name>`, as the operating system's bytes.
    directory: &'directory [u8],
    /// The record files of each output time.
    file_count: u32,
}

impl Paths<'_> {
    /// The path of the output time `number`'s directory, its name followed by `suffix`.
    fn directory(self, number: u32, suffix: &str) -> StackText {
        let mut path = StackText::new(self.directory, PATH_BYTES_LIMIT);
        let name = DirectoryName { number, suffix };
        let built = write!(path, "/{name}");
        assert!(built.is_ok(), "the writer checked the longest path at init");
        assert!(path.bytes().starts_with(self.directory), "the path is in the output's");
        path
    }

    /// The path of the file `name` in the output time `number`'s directory, whose name is
    /// followed by `suffix`.
    fn file(self, number: u32, suffix: &str, name: FileName) -> StackText {
        let mut path = self.directory(number, suffix);
        let built = match name {
            FileName::Index => write!(path, "/{INDEX_FILE}"),
            FileName::Configuration => write!(path, "/{CONFIGURATION_FILE}"),
            FileName::Table => write!(path, "/{TABLE_FILE}"),
            FileName::Record(file) => {
                let count = self.file_count;
                write!(path, "/{}", RecordFileName { file: file.value(), count })
            }
        };
        assert!(built.is_ok(), "the writer checked the longest path at init");
        assert!(path.bytes().starts_with(self.directory), "the path is in the output's");
        path
    }

    /// Removes the output time `number`'s directory whose name is followed by `suffix`, file by
    /// file, and says whether there was one. It removes the record files of any count, not only
    /// this writer's, since the output time there may have been written with another.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses a removal, and [`Reason::Foreign`]
    /// when the directory holds a file that no writer names.
    fn directory_remove(self, number: u32, suffix: &str) -> Result<bool, Error> {
        let left = [PARTIAL_SUFFIX, OLD_SUFFIX].contains(&suffix);
        assert!(left, "only a partial or an old output time is removed: {suffix:?}");
        for name in [FileName::Index, FileName::Configuration, FileName::Table] {
            let _: bool = file_remove(self.file(number, suffix, name).path())?;
        }
        for count in RECORD_FILE_WIDTH_COUNTS {
            Self { file_count: count, ..self }.records_remove(number, suffix)?;
        }
        let directory = self.directory(number, suffix);
        let removed = match fs::remove_dir(directory.path()) {
            Ok(()) => true,
            Err(refusal) if refusal.kind() == io::ErrorKind::NotFound => false,
            Err(refusal) if refusal.kind() == io::ErrorKind::DirectoryNotEmpty => {
                return Err(foreign(directory.path(), &refusal));
            }
            Err(refusal) => return Err(Error::system(directory.path(), &refusal, FIX_WRITE)),
        };
        assert!(!directory.path().exists(), "the directory is gone");
        Ok(removed)
    }

    /// Removes the record files of the output time `number`'s directory whose name is followed
    /// by `suffix`, in the width of name that `file_count` record files take: it counts them from
    /// file 0 up to the first that is missing, then removes them from the last down. The record
    /// files that a writer leaves have no gap: [`Writer::begin`] creates them from file 0 up and
    /// this removes them from the last down, so a crash in either leaves files 0 to some k.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses to look a file up or remove it.
    fn records_remove(self, number: u32, suffix: &str) -> Result<(), Error> {
        assert!(RECORD_FILE_WIDTH_COUNTS.contains(&self.file_count), "a width's largest count");
        let record = |file: u32| self.file(number, suffix, FileName::Record(FileNumber::new(file)));
        let mut held = 0_u32;
        for file in 0..self.file_count {
            let path = record(file);
            match fs::symlink_metadata(path.path()) {
                Ok(_) => held += 1,
                Err(refusal) if refusal.kind() == io::ErrorKind::NotFound => break,
                Err(refusal) => return Err(Error::system(path.path(), &refusal, FIX_WRITE)),
            }
        }
        for file in (0..held).rev() {
            let _: bool = file_remove(record(file).path())?;
        }
        assert!(held <= self.file_count, "at most the width's files are removed");
        Ok(())
    }
}

/// Removes the file at `path`, and says whether there was one.
///
/// # Errors
///
/// [`Reason::System`] when the operating system refuses the removal.
fn file_remove(path: &Path) -> Result<bool, Error> {
    assert!(path.file_name().is_some(), "a file to remove has a name");
    let limit = usize::try_from(PATH_BYTES_LIMIT).expect("a u32 fits in usize");
    let stacked = path.as_os_str().len() < limit;
    assert!(stacked, "the path stays under the {PATH_BYTES_LIMIT} bytes converted on the stack");
    let removed = match fs::remove_file(path) {
        Ok(()) => true,
        Err(refusal) if refusal.kind() == io::ErrorKind::NotFound => false,
        Err(refusal) => return Err(Error::system(path, &refusal, FIX_WRITE)),
    };
    Ok(removed)
}

impl Writer {
    /// Makes the writer of the output whose directory is `directory`, `<run>/<name>`, which
    /// `description` and `layout` describe and whose resolved configuration is `configuration`.
    /// All the allocation of its writes happens here, at init.
    #[must_use]
    pub fn new(
        directory: &Path,
        description: &Description,
        layout: Layout<'_>,
        configuration: &str,
    ) -> Self {
        let Layout { keys, file_count } = layout;
        assert!(!configuration.is_empty(), "every output records its configuration");
        let held = u32::try_from(keys.len()).ok().filter(|&count| count > 0);
        let Some(count) = held else {
            panic!("an output holds 1 to {} blocks, not {}", u32::MAX, keys.len());
        };
        assert!(keys.is_sorted_by(|before, after| before < after), "keys in the tree's order");
        assert!(file_count <= RECORD_FILES_MAX, "at most {RECORD_FILES_MAX} record files");
        let bytes: Box<[u8]> = directory.as_os_str().as_bytes().into();
        let names = DIRECTORY_NAME_BYTES_MAX + FILE_NAME_BYTES_MAX;
        let longest = bytes.len() + 2 + usize::try_from(names).expect("a u32 fits in usize");
        let limit = usize::try_from(PATH_BYTES_LIMIT).expect("a u32 fits in usize");
        let shown = directory.display();
        assert!(longest < limit, "an output's paths stay under {PATH_BYTES_LIMIT} bytes: {shown}");
        let record_length = description.record_length();
        let (records, file_lengths) = records_deal(keys, file_count, record_length);
        let shape = TableShape { count, record_bytes: RECORD_BYTES };
        let (head, tail) = index::text_around_moment(description, shape, file_count);
        text_check(description, &head, &tail);
        let variables = extents(description);
        let flags = keys.len() * variables.len();
        Self {
            directory: bytes,
            head: head.into_bytes().into_boxed_slice(),
            tail: tail.into_bytes().into_boxed_slice(),
            table: blocks::encode(&records),
            configuration: configuration.as_bytes().into(),
            records,
            variables,
            file_lengths,
            files: (0..file_count).map(|_| None).collect(),
            written: (0..flags).map(|_| AtomicBool::new(false)).collect(),
        }
    }

    /// Starts writing the output time `number` at `moment`: creates the output's directory
    /// `<run>/<name>/` if it is missing, in the run's directory, which must exist; removes a
    /// partial or old directory of that number that a crash left; and creates
    /// `NNNNNN.ndf.partial/` and each record file at its length.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses to remove, create or size a file
    /// or a directory, and [`Reason::Foreign`] when a directory to remove holds a file that the
    /// writer does not name.
    pub fn begin(&mut self, number: u32, moment: Moment) -> Result<OutputWrite<'_>, Error> {
        assert!(number <= NUMBER_MAX, "an output time's number has six digits: {number}");
        let mut lines = StackText::new(&[], MOMENT_BYTES_MAX);
        assert!(index::moment_write(moment, &mut lines).is_ok(), "the moment fits its bytes");
        for flag in &self.written {
            flag.store(false, Ordering::Relaxed);
        }
        let file_count = u32::try_from(self.files.len()).expect("at most 100000 files");
        let paths = Paths { directory: &self.directory, file_count };
        let output = StackText::new(&self.directory, PATH_BYTES_LIMIT);
        match fs::create_dir(output.path()) {
            Ok(()) => {}
            Err(refusal) if refusal.kind() == io::ErrorKind::AlreadyExists => {}
            Err(refusal) => return Err(Error::system(output.path(), &refusal, FIX_WRITE)),
        }
        // A crash may or may not have left either directory: both are gone after this.
        let _: bool = paths.directory_remove(number, PARTIAL_SUFFIX)?;
        let _: bool = paths.directory_remove(number, OLD_SUFFIX)?;
        let partial = paths.directory(number, PARTIAL_SUFFIX);
        fs::create_dir(partial.path())
            .map_err(|refusal| Error::system(partial.path(), &refusal, FIX_WRITE))?;
        let slots = self.files.iter_mut().zip(&self.file_lengths);
        for (position, (slot, &length)) in (0..file_count).zip(slots) {
            let name = FileName::Record(FileNumber::new(position));
            let path = paths.file(number, PARTIAL_SUFFIX, name);
            let refused = |refusal: io::Error| Error::system(path.path(), &refusal, FIX_WRITE);
            let file = File::create(path.path()).map_err(refused)?;
            file.set_len(length).map_err(refused)?;
            *slot = Some(file);
        }
        Ok(OutputWrite { writer: self, number, moment })
    }

    /// The paths of the output's directories and files.
    fn paths(&self) -> Paths<'_> {
        let file_count = u32::try_from(self.files.len()).expect("at most 100000 files");
        assert!(file_count >= 1, "an output has a record file");
        Paths { directory: &self.directory, file_count }
    }
}

/// The error for `directory`, which the writer would remove but which holds a file that it does
/// not name: the error names the file if it can find one. This runs only on failure, so it may
/// allocate.
fn foreign(directory: &Path, refusal: &io::Error) -> Error {
    assert_eq!(refusal.kind(), io::ErrorKind::DirectoryNotEmpty, "the directory holds a file");
    let Ok(entries) = fs::read_dir(directory) else {
        return Error::system(directory, refusal, FIX_WRITE);
    };
    let first = entries.take(1).find_map(Result::ok);
    let Some(entry) = first else {
        return Error::system(directory, refusal, FIX_WRITE);
    };
    let path = entry.path();
    let problem = "the writer removes this directory, but does not write this file in it";
    let place = Place { path: &path, line: None };
    let error = Error::new(Reason::Foreign, place, problem, FIX_FOREIGN);
    assert_eq!(error.reason, Reason::Foreign, "a foreign file's error");
    error
}

/// Where each variable of `description` lies in a block's record.
fn extents(description: &Description) -> Box<[Extent]> {
    let count = u32::try_from(description.variables.len()).expect("at most 1024 variables");
    let extents: Box<[Extent]> = (0..count)
        .zip(&description.variables)
        .map(|(position, variable)| {
            let (start, values) = description.variable_extent(VariableNumber::new(position));
            Extent { start, values, value_type: variable.value_type }
        })
        .collect();
    let last = extents.last().expect("an output holds a variable");
    let end = last.start + last.values * last.value_type.bytes();
    assert_eq!(end, description.record_length(), "the variables fill the record");
    let mut ends =
        extents.iter().map(|extent| extent.start + extent.values * extent.value_type.bytes());
    let follow = extents.iter().skip(1).all(|after| ends.next() == Some(after.start));
    assert!(follow, "each variable starts where the one before it ends");
    extents
}

/// Whether the index's text, `head` and `tail` around a moment, reads back as `description`:
/// a check at init that the writer writes what the reader reads.
fn text_check(description: &Description, head: &str, tail: &str) {
    let moment = Moment { time: 0.0, steps: 0 };
    let mut lines = StackText::new(&[], MOMENT_BYTES_MAX);
    assert!(index::moment_write(moment, &mut lines).is_ok(), "the moment fits its bytes");
    let between = str::from_utf8(lines.bytes()).expect("the moment is UTF-8");
    let text = format!("{head}{between}{tail}");
    let read = index::read(Source { file: INDEX_FILE, text: &text });
    let Ok(index) = read else {
        panic!("the index's text must read back: {read:?}\n{text}");
    };
    assert_eq!(index.description, *description, "the index reads back as written:\n{text}");
    assert_eq!(index.moment, moment, "the moment reads back as written");
}

impl OutputWrite<'_> {
    /// Writes `values`, the values of `variable` of `block`, at their place in the block's
    /// record, without allocating unless the write fails. Each variable of each block is
    /// written once, in any order, from any thread that shares this. A write that fails leaves
    /// the variable unwritten: it may be written again, and [`OutputWrite::finish`] asserts that
    /// it was, as it does for every variable of every block.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses the write.
    pub fn write(
        &self,
        block: BlockNumber,
        variable: VariableNumber,
        values: Values<'_>,
    ) -> Result<(), Error> {
        let writer: &Writer = self.writer;
        let block_position = usize::try_from(block.value()).expect("a u32 fits in usize");
        let variable_position = usize::try_from(variable.value()).expect("a u32 fits in usize");
        let record = writer.records.get(block_position).expect("the block is the output's");
        let extent = writer.variables.get(variable_position).expect("the output's variable");
        let (value_type, length, finite) = match values {
            Values::F64(slice) => {
                (ValueType::F64, slice.len(), slice.iter().all(|value| value.is_finite()))
            }
            Values::F32(slice) => {
                (ValueType::F32, slice.len(), slice.iter().all(|value| value.is_finite()))
            }
        };
        assert_eq!(value_type, extent.value_type, "{variable:?} is stored as its declared type");
        assert_eq!(u64::try_from(length).ok(), Some(extent.values), "the values fill it");
        assert!(finite, "a value to write is not finite: NaN and infinity are bugs (ADR-0005)");
        let flag = block_position * writer.variables.len() + variable_position;
        let once = writer.written.get(flag).expect("each variable of each block has a flag");
        assert!(!once.swap(true, Ordering::Relaxed), "{block:?} {variable:?} is written once");
        let file_position = usize::try_from(record.file.value()).expect("a u32 fits in usize");
        let slot = writer.files.get(file_position).expect("the record's file is the output's");
        let file = slot.as_ref().expect("begin created every record file");
        values_write(file, record.offset + extent.start, values).map_err(|refusal| {
            once.store(false, Ordering::Relaxed);
            let name = FileName::Record(record.file);
            let path = writer.paths().file(self.number, PARTIAL_SUFFIX, name);
            Error::system(path.path(), &refusal, FIX_WRITE)
        })
    }

    /// Writes `blocks`, `configuration.toml` and `index.toml`, syncs every file, and puts the
    /// output time in place: an existing one becomes `NNNNNN.ndf.old/`, the new one
    /// `NNNNNN.ndf/`, and the old one is removed. Every variable of every block must have been
    /// written.
    ///
    /// # Errors
    ///
    /// [`Reason::System`] when the operating system refuses a write, a sync, a rename or a
    /// removal, and [`Reason::Foreign`] when the replaced output time holds a file that the
    /// writer does not name.
    pub fn finish(self) -> Result<(), Error> {
        let Self { writer, number, moment } = self;
        let unwritten = writer.written.iter().position(|flag| !flag.load(Ordering::Relaxed));
        assert_eq!(unwritten, None, "every variable of every block is written before finish");
        let mut lines = StackText::new(&[], MOMENT_BYTES_MAX);
        assert!(index::moment_write(moment, &mut lines).is_ok(), "the moment fits its bytes");
        let paths = Paths { directory: &writer.directory, file_count: writer.paths().file_count };
        let texts: [(FileName, [&[u8]; 3]); 3] = [
            (FileName::Table, [&writer.table, &[], &[]]),
            (FileName::Configuration, [&writer.configuration, &[], &[]]),
            (FileName::Index, [&writer.head, lines.bytes(), &writer.tail]),
        ];
        for (name, pieces) in texts {
            file_write(paths.file(number, PARTIAL_SUFFIX, name).path(), pieces)?;
        }
        for (position, slot) in (0..paths.file_count).zip(&mut *writer.files) {
            let file = slot.take().expect("begin created every record file");
            file.sync_all().map_err(|refusal| {
                let name = FileName::Record(FileNumber::new(position));
                Error::system(paths.file(number, PARTIAL_SUFFIX, name).path(), &refusal, FIX_WRITE)
            })?;
        }
        output_time_replace(paths, number)
    }
}

/// Puts the written output time `number` in place: renames an existing `NNNNNN.ndf/` to
/// `NNNNNN.ndf.old/`, renames `NNNNNN.ndf.partial/` to `NNNNNN.ndf/`, and removes the old one
/// (ADR-20261217-0001, point 7).
fn output_time_replace(paths: Paths<'_>, number: u32) -> Result<(), Error> {
    let finished = paths.directory(number, "");
    let old = paths.directory(number, OLD_SUFFIX);
    let replaced = match fs::rename(finished.path(), old.path()) {
        Ok(()) => true,
        Err(refusal) if refusal.kind() == io::ErrorKind::NotFound => false,
        Err(refusal) => return Err(Error::system(finished.path(), &refusal, FIX_WRITE)),
    };
    let partial = paths.directory(number, PARTIAL_SUFFIX);
    fs::rename(partial.path(), finished.path())
        .map_err(|refusal| Error::system(partial.path(), &refusal, FIX_WRITE))?;
    if replaced {
        let removed = paths.directory_remove(number, OLD_SUFFIX)?;
        assert!(removed, "the old output time was there to remove");
    }
    assert!(finished.path().is_dir(), "the output time is in place");
    Ok(())
}

/// Creates the file at `path` holding `pieces` one after the other, and syncs it.
fn file_write(path: &Path, pieces: [&[u8]; 3]) -> Result<(), Error> {
    let first = pieces.first().expect("three pieces");
    assert!(!first.is_empty(), "a file the writer writes is not empty");
    let refused = |refusal: io::Error| Error::system(path, &refusal, FIX_WRITE);
    let file = File::create(path).map_err(refused)?;
    let mut position = 0_u64;
    for piece in pieces {
        file.write_all_at(piece, position).map_err(refused)?;
        position += u64::try_from(piece.len()).expect("a length fits in u64");
    }
    file.sync_all().map_err(refused)?;
    assert!(position > 0, "the file holds bytes");
    Ok(())
}

/// Writes `values`, little-endian, at `position` in `file`, through a buffer on the stack.
fn values_write(file: &File, position: u64, values: Values<'_>) -> io::Result<()> {
    let count = match values {
        Values::F64(slice) => slice.len(),
        Values::F32(slice) => slice.len(),
    };
    assert!(count > 0, "a variable holds values");
    let end = match values {
        Values::F64(slice) => chunks_write(file, position, slice, f64::to_le_bytes)?,
        Values::F32(slice) => chunks_write(file, position, slice, f32::to_le_bytes)?,
    };
    assert!(end > position, "the values take bytes");
    Ok(())
}

/// Writes `values`, each as the `BYTES` bytes that `encode` gives, at `position` in `file`, a
/// buffer of [`CHUNK_BYTES`] at a time, and returns where they end.
fn chunks_write<Value, const BYTES: usize, Encode>(
    file: &File,
    position: u64,
    values: &[Value],
    encode: Encode,
) -> io::Result<u64>
where
    Value: Copy,
    Encode: Fn(Value) -> [u8; BYTES],
{
    assert!(BYTES == 4 || BYTES == 8, "a value is an f32 or an f64");
    let mut buffer = [0_u8; CHUNK_BYTES];
    let mut next = position;
    for chunk in values.chunks(CHUNK_BYTES.div_euclid(BYTES)) {
        let (slots, _) = buffer.as_chunks_mut::<BYTES>();
        for (slot, &value) in slots.iter_mut().zip(chunk) {
            *slot = encode(value);
        }
        let used = chunk.len() * BYTES;
        let bytes = buffer.get(..used).expect("a chunk fits in the buffer");
        file.write_all_at(bytes, next)?;
        next += u64::try_from(used).expect("a chunk's bytes fit in u64");
    }
    let total = u64::try_from(values.len() * BYTES).expect("the values' bytes fit in u64");
    assert_eq!(next, position + total, "every value is written");
    Ok(next)
}
