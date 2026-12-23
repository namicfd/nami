//! Reading a `.ndf` output, after checking it (ADR-20261217-0003, point 7).
//!
//! Before it trusts anything, [`Output::open`] checks the block table's magic, that
//! `record_bytes` is at least 32, that the counts of blocks and files match the table, that the
//! keys are distinct and in the tree's order, that each record's length is its variables'
//! sizes and its offset the sum of the lengths before it in its file, and that each record
//! file's size is the sum of its records' lengths. It refuses another major version and a
//! `[requires]` feature it does not know (ADR-20261217-0001, point 6). Each refusal names the
//! file and the fix. [`Output::values`] then reads one variable of one block in one read, and
//! refuses a value that is not finite, since NaN is always a bug (ADR-0005). The reader
//! allocates: only readers outside the time loop use it.

use std::fs::{self, File, Metadata};
use std::io;
use std::os::unix::fs::FileExt as _;
use std::path::{Path, PathBuf};

use crate::blocks::{self, BlockNumber, Record};
use crate::error::{Error, FIX_READ, Problem};
use crate::index::{self, Index, ValueType, VariableNumber};
use crate::names::{
    CONFIGURATION_FILE, INDEX_FILE, RECORD_FILE_PREFIX, RecordFileName, TABLE_FILE,
};
use crate::toml::Source;

/// A `.ndf` output time, opened and checked.
#[derive(Debug)]
pub struct Output {
    /// What its index says.
    pub index: Index,
    /// Each block's record, in the tree's order.
    pub records: Box<[Record]>,
    /// The resolved configuration, `configuration.toml`, as the writer was given it.
    pub configuration: Box<str>,
    /// The output time's directory, `NNNNNN.ndf`.
    directory: PathBuf,
    /// The record files, open for reading.
    files: Box<[File]>,
}

/// One variable of one block as read: its values in its declared type, `i` fastest, then `j`,
/// then `k`.
#[derive(Clone, Debug, PartialEq)]
pub enum Stored {
    /// The values of a variable of type `f64`.
    F64(Box<[f64]>),
    /// The values of a variable of type `f32`.
    F32(Box<[f32]>),
}

impl Output {
    /// Opens the output time whose directory is `directory`, `NNNNNN.ndf`, and checks it.
    ///
    /// # Errors
    ///
    /// [`Reason::System`](crate::error::Reason::System) when a file cannot be read,
    /// [`Reason::Version`](crate::error::Reason::Version) for another major version,
    /// [`Reason::Feature`](crate::error::Reason::Feature) for a feature that this build does
    /// not know, and [`Reason::Damaged`](crate::error::Reason::Damaged) when a check fails.
    pub fn open(directory: &Path) -> Result<Self, Error> {
        let index_path = directory.join(INDEX_FILE);
        let index_text = text_read(&index_path)?;
        let shown = index_path.to_string_lossy();
        let source = Source { file: &shown, text: &index_text };
        let index =
            index::read(source).map_err(|problem| Error::from_problem(&index_path, &problem))?;
        let table_path = directory.join(TABLE_FILE);
        let table = fs::read(&table_path)
            .map_err(|refusal| Error::system(&table_path, &refusal, FIX_READ))?;
        let records = blocks::decode(&table, index.table)
            .map_err(|text| Error::from_problem(&table_path, &Problem::damaged(text)))?;
        let lengths = layout_check(&index, &records)
            .map_err(|problem| Error::from_problem(&table_path, &problem))?;
        let mut files = Vec::with_capacity(lengths.len());
        // #[gamma::skip(range.exclusive_to_inclusive, reason = "the lengths end first")]
        let numbers = 0..index.file_count;
        for (file, &length) in numbers.zip(&lengths) {
            let name = RecordFileName { file, count: index.file_count };
            let path = directory.join(name.to_string());
            files.push(record_file_open(&path, length)?);
        }
        let configuration_path = directory.join(CONFIGURATION_FILE);
        let configuration = text_read(&configuration_path)?.into_boxed_str();
        assert_eq!(files.len(), lengths.len(), "one open file per record file");
        let blocks = u64::try_from(records.len()).expect("a length fits in u64");
        assert_eq!(blocks, u64::from(index.table.count), "one record per block");
        let opened = files.into_boxed_slice();
        Ok(Self {
            index,
            records,
            configuration,
            directory: directory.to_path_buf(),
            files: opened,
        })
    }

    /// The values of `variable` of `block`, read in one read.
    ///
    /// # Errors
    ///
    /// [`Reason::System`](crate::error::Reason::System) when the record file cannot be read,
    /// and [`Reason::Damaged`](crate::error::Reason::Damaged) when a value is not finite.
    pub fn values(&self, block: BlockNumber, variable: VariableNumber) -> Result<Stored, Error> {
        let block_position = usize::try_from(block.value()).expect("a u32 fits in usize");
        let record = self.records.get(block_position).expect("the block is the output's");
        let description = &self.index.description;
        let variable_position = usize::try_from(variable.value()).expect("a u32 fits in usize");
        let declared = description.variables.get(variable_position).expect("the output's");
        let (start, count) = description.variable_extent(variable);
        let length = count * declared.value_type.bytes();
        assert!(start + length <= record.length, "the variable lies inside its record");
        let file_position = usize::try_from(record.file.value()).expect("a u32 fits in usize");
        let file = self.files.get(file_position).expect("the reader opened every record file");
        let path = || {
            let name = RecordFileName { file: record.file.value(), count: self.index.file_count };
            self.directory.join(name.to_string())
        };
        let mut bytes = vec![0_u8; usize::try_from(length).expect("a variable fits in memory")];
        file.read_exact_at(&mut bytes, record.offset + start)
            .map_err(|refusal| Error::system(&path(), &refusal, FIX_READ))?;
        let stored = match declared.value_type {
            ValueType::F64 => Stored::F64(decode(&bytes, f64::from_le_bytes)),
            ValueType::F32 => Stored::F32(decode(&bytes, f32::from_le_bytes)),
        };
        assert_eq!(stored.count(), count, "the read holds the variable's values");
        if let Some(place) = stored.unfinite() {
            let text = format!(
                "block {} holds a value of `{}` that is not finite at index {place}: NaN and \
                 infinity are bugs (ADR-0005)",
                block.value(),
                declared.name
            );
            return Err(Error::from_problem(&path(), &Problem::damaged(text)));
        }
        Ok(stored)
    }

    /// The output time's directory.
    #[must_use]
    pub fn directory(&self) -> &Path {
        assert!(!self.directory.as_os_str().is_empty(), "an output has a directory");
        &self.directory
    }
}

impl Stored {
    /// The count of values.
    #[must_use]
    pub fn count(&self) -> u64 {
        let count = match self {
            Self::F64(values) => values.len(),
            Self::F32(values) => values.len(),
        };
        let counted = u64::try_from(count).expect("a length fits in u64");
        assert!(counted > 0, "a variable holds values");
        counted
    }

    /// The index of the first value that is not finite, if one is not.
    fn unfinite(&self) -> Option<u64> {
        let found = match self {
            Self::F64(values) => values.iter().position(|value| !value.is_finite()),
            Self::F32(values) => values.iter().position(|value| !value.is_finite()),
        };
        let place = found.map(|index| u64::try_from(index).expect("an index fits in u64"));
        if let Some(index) = place {
            assert!(index < self.count(), "the value lies inside the values");
        }
        place
    }
}

/// The values that `bytes` hold, each the `BYTES` bytes that `from` reads.
fn decode<Value, const BYTES: usize, From>(bytes: &[u8], from: From) -> Box<[Value]>
where
    From: Fn([u8; BYTES]) -> Value,
{
    let (words, rest) = bytes.as_chunks::<BYTES>();
    assert!(rest.is_empty(), "a variable's bytes are whole values");
    let values: Box<[Value]> = words.iter().map(|word| from(*word)).collect();
    assert_eq!(values.len() * BYTES, bytes.len(), "every value is read");
    values
}

/// The text of the file at `path`.
fn text_read(path: &Path) -> Result<String, Error> {
    let bytes = fs::read(path).map_err(|refusal| Error::system(path, &refusal, FIX_READ))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        Error::from_problem(path, &Problem::damaged("the file is not UTF-8".to_owned()))
    })?;
    assert!(path.file_name().is_some(), "a text file has a name");
    assert!(path.extension().is_some_and(|extension| extension == "toml"), "a text is TOML");
    Ok(text)
}

/// Opens the record file at `path`, and checks that it holds `length` bytes, the sum of its
/// records' lengths.
fn record_file_open(path: &Path, length: u64) -> Result<File, Error> {
    let named =
        path.file_name().is_some_and(|name| name.to_string_lossy().starts_with(RECORD_FILE_PREFIX));
    assert!(named, "the file is a record file");
    let file = File::open(path).map_err(|refusal| Error::system(path, &refusal, FIX_READ))?;
    size_check(path, file.metadata(), length)?;
    Ok(file)
}

/// Checks that the record file at `path` holds `length` bytes, as `metadata` says, which is the
/// operating system's answer for the open file.
fn size_check(path: &Path, metadata: io::Result<Metadata>, length: u64) -> Result<(), Error> {
    assert!(path.file_name().is_some(), "a record file has a name");
    let held = metadata.map_err(|refusal| Error::system(path, &refusal, FIX_READ))?.len();
    if held != length {
        let text = format!(
            "the record file holds {held} bytes, but its records hold {length}: it was cut \
             short or written over"
        );
        return Err(Error::from_problem(path, &Problem::damaged(text)));
    }
    Ok(())
}

/// Checks that `records` fit what `index` says: the count of record files is the table's, each
/// record's length is its variables' sizes, and its offset the sum of the lengths before it in
/// its file. Returns each record file's length.
fn layout_check(index: &Index, records: &[Record]) -> Result<Box<[u64]>, Problem> {
    let named = records.iter().map(|record| record.file.value()).max().expect("a block");
    if u64::from(named) + 1 != u64::from(index.file_count) {
        let text = format!(
            "the index says the output has {} record files, but the block table names {}",
            index.file_count,
            u64::from(named) + 1
        );
        return Err(Problem::damaged(text));
    }
    let expected = index.description.record_length();
    let mut lengths = vec![0_u64; usize::try_from(index.file_count).expect("a u32 fits")];
    // #[gamma::skip(range.exclusive_to_inclusive, reason = "the records end first")]
    let numbers = 0..index.table.count;
    for (number, record) in numbers.zip(records) {
        if record.length != expected {
            let text = format!(
                "record {number} is {} bytes long, but its variables take {expected}",
                record.length
            );
            return Err(Problem::damaged(text));
        }
        let position = usize::try_from(record.file.value()).expect("a u32 fits in usize");
        let end = lengths.get_mut(position).expect("the file is below the count");
        if record.offset != *end {
            let text = format!(
                "record {number} starts at byte {} of record file {}, but the records before \
                 it in that file end at byte {end}",
                record.offset,
                record.file.value()
            );
            return Err(Problem::damaged(text));
        }
        *end += record.length;
    }
    assert_eq!(records.len(), usize::try_from(index.table.count).expect("fits"), "one per block");
    let total = lengths.iter().sum::<u64>();
    assert_eq!(total, u64::from(index.table.count) * expected, "the files hold every record");
    Ok(lengths.into_boxed_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Reason;

    // Goal: when the operating system opens a record file but refuses to give its size, as a file
    // system on the network may, the reader returns an error that names the file.
    #[test]
    fn a_record_file_whose_size_cannot_be_read_is_refused() {
        let path = Path::new("restart/000000.ndf/data-000");
        let refusal = io::Error::from(io::ErrorKind::StaleNetworkFileHandle);
        let error = size_check(path, Err(refusal), 8).expect_err("the size is refused");
        assert_eq!(error.reason, Reason::System, "{error}");
        assert!(error.to_string().contains("restart/000000.ndf/data-000"), "{error}");
    }
}
