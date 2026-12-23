//! The `.ndf` container: the writer and the reader of `ndf`, the checks the reader makes before
//! it trusts an output, and the listing of a run's finished outputs (ADR-20261217-0001, points
//! 3, 5, 6 and 7; ADR-20261217-0003, points 2 to 7).

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{env, fs, io, process, thread};

use ndf::blocks::{BlockNumber, Key, MAGIC};
use ndf::error::{Error, Place, Reason};
use ndf::index::{
    Axis, BuildFields, Centring, Coordinates, Description, Mesh, Moment, OutputSection, Parameter,
    ProblemSection, ValueType, Variable, VariableNumber,
};
use ndf::listing;
use ndf::read::{Output, Stored};
use ndf::toml::Value;
use ndf::write::{Layout, OutputWrite, Values, Writer};

/// The configuration that every output of these tests records.
const CONFIGURATION: &str = "[advection]\nspeed = 1.0\n";

/// The fix of every refusal of a damaged output.
const FIX_DAMAGED: &str = "write the output again";

/// A directory that is removed when the test ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    /// Removes the directory. A removal that fails is reported on stderr, since a drop cannot
    /// fail the test.
    fn drop(&mut self) {
        let temporary = self.0.starts_with(env::temp_dir());
        assert!(temporary, "a scratch directory is a temporary one: {}", self.0.display());
        if let Err(error) = fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("cannot remove the scratch directory {}: {error}", self.0.display());
        }
    }
}

/// A fresh, empty scratch directory for the test `test`.
fn scratch(test: &str) -> Scratch {
    assert!(!test.contains('/'), "a test's name is one path component: {test}");
    let directory = env::temp_dir().join(format!("nami-ndf-{}-{test}", process::id()));
    if directory.exists() {
        fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&directory).expect("the scratch directory can be created");
    let empty = fs::read_dir(&directory).expect("the scratch directory can be read").next();
    assert!(empty.is_none(), "the scratch directory starts empty");
    Scratch(directory)
}

/// An output of blocks of 4 × 2 × 1 cells with `variables`, in a mesh of `blocks` blocks
/// along x.
fn description(variables: Vec<Variable>, blocks: u32) -> Description {
    assert!(blocks >= 1, "an output holds a block");
    assert!(!variables.is_empty(), "an output holds a variable");
    Description {
        output: OutputSection {
            name: "restart".into(),
            kind: "checkpoint".into(),
            parameters: Box::new([]),
        },
        problem: ProblemSection {
            name: "advection".into(),
            system: "advection".into(),
            parameters: Box::new([
                Parameter { name: "advection.speed".into(), value: Value::Float(1.0) },
                Parameter { name: "advection.profile".into(), value: Value::Text("pulse".into()) },
            ]),
        },
        mesh: Mesh {
            coordinates: Coordinates::Cartesian,
            lower: [0.0, 0.0, 0.0],
            upper: [1.0, 0.25, 0.125],
            cells: [4 * blocks, 2, 1],
            block_cells: [4, 2, 1],
            levels: 1,
        },
        variables: variables.into_boxed_slice(),
        build: build(),
    }
}

/// The build fields of these tests: fixed values, not this build's.
fn build() -> BuildFields {
    let build = BuildFields {
        results_version: 1,
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        tree: "clean".into(),
        rustc: "rustc 1.94.0".into(),
        cargo_lock: "fedcba9876543210".into(),
        target: "x86_64-unknown-linux-gnu".into(),
        cpu_flags: "+sse2".into(),
        combination: "Advection, DonorCell, LocalLaxFriedrichs, ForwardEuler".into(),
        different_build: "".into(),
    };
    assert!(build.different_build.is_empty(), "no restart let a field differ");
    assert_eq!(build.results_version, 1, "the first results");
    build
}

/// A variable of type `f64` at the cells' centres.
fn cell_f64(name: &str) -> Variable {
    assert!(!name.is_empty(), "a variable has a name");
    let variable = Variable {
        name: name.into(),
        centring: Centring::Centre,
        value_type: ValueType::F64,
        component: None,
    };
    assert_eq!(&*variable.name, name, "the variable keeps its name");
    variable
}

/// The keys of `count` level-0 blocks along x, in the tree's order.
fn keys(count: u32) -> Vec<Key> {
    let keys: Vec<Key> = (0..count).map(|block| Key::new(0, [block, 0, 0])).collect();
    assert!(keys.is_sorted(), "blocks along x are in the tree's order");
    keys
}

/// `count` values of `f64` that differ between blocks and variables, and among them the bits a
/// careless writer loses: a negative zero, a subnormal, the largest finite value and a value
/// that no short decimal gives.
fn values_f64(block: BlockNumber, variable: VariableNumber, count: u64) -> Vec<f64> {
    let special = [-0.0, f64::from_bits(1), f64::MAX, 0.1 + 0.2];
    assert!(count > 4, "the values hold the special ones");
    let base = f64::from(block.value()) * 1.0e3 + f64::from(variable.value()) * 1.0e2;
    let values: Vec<f64> = (0..count)
        .map(|value| {
            let place = usize::try_from(value).expect("a test's count fits in usize");
            special.get(place).copied().unwrap_or_else(|| {
                base + f64::from(u32::try_from(value).expect("a test's count fits")) / 3.0
            })
        })
        .collect();
    assert_eq!(u64::try_from(values.len()).ok(), Some(count), "the count of values");
    values
}

/// `count` values of `f32`, with a negative zero and a subnormal among them.
fn values_f32(block: BlockNumber, count: u64) -> Vec<f32> {
    let special = [-0.0_f32, f32::from_bits(1), f32::MAX];
    assert!(count > 3, "the values hold the special ones");
    let base = f32::from(u16::try_from(block.value()).expect("few blocks"));
    let values: Vec<f32> = (0..count)
        .map(|value| {
            let place = usize::try_from(value).expect("a test's count fits in usize");
            special.get(place).copied().unwrap_or_else(|| {
                base + f32::from(u16::try_from(value).expect("a test's count fits")) / 7.0
            })
        })
        .collect();
    assert_eq!(u64::try_from(values.len()).ok(), Some(count), "the count of values");
    values
}

/// The values of `variable` of `block`, as the writer is given them and the reader returns them.
fn stored(description: &Description, block: BlockNumber, variable: VariableNumber) -> Stored {
    let position = usize::try_from(variable.value()).expect("a u32 fits in usize");
    let declared = description.variables.get(position).expect("the output's variable");
    let count = description.mesh.values(declared.centring);
    let held = match declared.value_type {
        ValueType::F64 => Stored::F64(values_f64(block, variable, count).into_boxed_slice()),
        ValueType::F32 => Stored::F32(values_f32(block, count).into_boxed_slice()),
    };
    assert_eq!(held.count(), count, "the variable's values");
    held
}

/// Writes the output time `number` of `description`, in `file_count` record files, into the
/// output directory `directory`, every value from [`stored`], and returns its path. Two threads
/// write, each every other block, from the last block back, so that neither the order of the
/// writes nor the thread matters.
fn write(directory: &Path, number: u32, description: &Description, file_count: u32) -> PathBuf {
    let blocks = description.mesh.cells[0].div_euclid(4);
    assert!(blocks >= file_count, "each record file holds a block");
    let block_keys = keys(blocks);
    let layout = Layout { keys: &block_keys, file_count };
    let mut writer = Writer::new(directory, description, layout, CONFIGURATION);
    let moment = Moment { time: 0.25, steps: 40 };
    let output = writer.begin(number, moment).expect("the output time can be begun");
    let shared = &output;
    let every_other = move |first: u32| {
        let numbers = (first..blocks).step_by(2).rev().map(BlockNumber::new);
        move || numbers.for_each(|block| block_write(shared, description, block))
    };
    thread::scope(|scope| {
        let handles = [0, 1].map(|first| scope.spawn(every_other(first)));
        for handle in handles {
            handle.join().expect("a writing thread ends without a panic");
        }
    });
    output.finish().expect("the output time can be finished");
    let path = directory.join(format!("{number:06}.ndf"));
    assert!(path.is_dir(), "the output time is in place: {}", path.display());
    path
}

/// Writes every variable of `block` of `description` into `output`, from [`stored`].
fn block_write(output: &OutputWrite<'_>, description: &Description, block: BlockNumber) {
    let variables = u32::try_from(description.variables.len()).expect("few variables");
    assert!(variables > 0, "an output holds a variable");
    let blocks = description.mesh.cells[0].div_euclid(4);
    assert!(block.value() < blocks, "{block:?} is one of the output's {blocks}");
    for variable in (0..variables).map(VariableNumber::new) {
        let held = stored(description, block, variable);
        let given = match &held {
            Stored::F64(slice) => Values::F64(slice),
            Stored::F32(slice) => Values::F32(slice),
        };
        output.write(block, variable, given).expect("a variable can be written");
    }
}

/// Checks that the output time at `path` reads back as [`write`] wrote it, bit for bit.
fn read_back(path: &Path, description: &Description, file_count: u32) -> Output {
    let output = Output::open(path).expect("a written output time can be read");
    assert_eq!(output.index.description, *description, "the index reads back as written");
    assert_eq!(output.index.moment, Moment { time: 0.25, steps: 40 }, "the time and the steps");
    assert_eq!(output.index.file_count, file_count, "the record files");
    assert_eq!(&*output.configuration, CONFIGURATION, "the configuration is kept byte for byte");
    let blocks = u32::try_from(output.records.len()).expect("few blocks");
    let variables = u32::try_from(description.variables.len()).expect("few variables");
    for block in 0..blocks {
        for variable in 0..variables {
            let read = output
                .values(BlockNumber::new(block), VariableNumber::new(variable))
                .expect("a variable can be read");
            let expected =
                stored(description, BlockNumber::new(block), VariableNumber::new(variable));
            assert_eq!(bits(&read), bits(&expected), "block {block}, variable {variable}");
        }
    }
    output
}

/// The bits of each value, so that a comparison tells `-0.0` from `0.0`.
fn bits(stored: &Stored) -> Vec<u64> {
    let bits: Vec<u64> = match stored {
        Stored::F64(values) => values.iter().map(|value| value.to_bits()).collect(),
        Stored::F32(values) => values.iter().map(|value| u64::from(value.to_bits())).collect(),
    };
    assert_eq!(u64::try_from(bits.len()).ok(), Some(stored.count()), "one word per value");
    bits
}

/// The output of the refusal tests: three blocks in two record files, of two variables.
fn refusal_description() -> Description {
    description(vec![cell_f64("u"), cell_f64("v")], 3)
}

/// The error of opening the output that [`refusal_description`] describes, written in the
/// scratch directory of `test` and then changed by `edit`.
fn refused<Edit: FnOnce(&Path)>(test: &str, edit: Edit) -> Error {
    let directory = scratch(test);
    let path = write(&directory.0.join("restart"), 0, &refusal_description(), 2);
    edit(&path);
    let error = Output::open(&path).expect_err("the changed output is refused");
    assert_ne!(error.reason, Reason::System, "the output is refused, not the system: {error}");
    error
}

/// Replaces `from` with `into`, once, in the index of the output time at `path`.
fn index_edit(path: &Path, from: &str, into: &str) {
    assert_ne!(from, into, "an edit changes the index");
    let index = path.join("index.toml");
    let text = fs::read_to_string(&index).expect("the index can be read");
    assert_eq!(text.matches(from).count(), 1, "the index holds {from:?} once:\n{text}");
    fs::write(&index, text.replacen(from, into, 1)).expect("the index can be written");
}

/// Changes the block table of the output time at `path` with `edit`.
fn table_edit<Edit: FnOnce(&mut Vec<u8>)>(path: &Path, edit: Edit) {
    let table = path.join("blocks");
    let mut bytes = fs::read(&table).expect("the table can be read");
    let before = bytes.clone();
    edit(&mut bytes);
    assert_ne!(bytes, before, "an edit changes the table");
    fs::write(&table, bytes).expect("the table can be written");
}

/// Checks that `error` is a damaged output's, names `file` and says `words` and the fix.
fn damaged(error: &Error, file: &str, words: &str) {
    assert_eq!(error.reason, Reason::Damaged, "{}", error.message);
    assert!(error.message.contains(file), "the error names {file}: {}", error.message);
    assert!(error.message.contains(words), "the error says {words:?}: {}", error.message);
    assert!(error.message.ends_with(FIX_DAMAGED), "the error names the fix: {}", error.message);
}

/// The names of the entries of `directory`, sorted.
fn names(directory: &Path) -> Vec<String> {
    assert!(directory.is_dir(), "{} is a directory", directory.display());
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the directory can be read")
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("UTF-8"))
        .collect();
    names.sort_unstable();
    names
}

/// Gives each block of the output time at `path`, which [`refusal_description`] describes with
/// blocks of 4 × 2 × 1 cells, `cells` in its index instead.
fn block_cells_edit(path: &Path, cells: [u32; 3]) {
    let written = [4, 2, 1];
    assert_ne!(cells, written, "an edit changes the cells");
    for ((axis, from), into) in ["x", "y", "z"].into_iter().zip(written).zip(cells) {
        if from != into {
            let key = format!("block_cells.{axis} = ");
            index_edit(path, &format!("{key}{from}\n"), &format!("{key}{into}\n"));
        }
    }
    let text = fs::read_to_string(path.join("index.toml")).expect("the index can be read");
    assert!(text.contains(&format!("block_cells.x = {}\n", cells[0])), "the edit is in the index");
}

/// A writer of the output that [`refusal_description`] describes, three blocks in two record
/// files, into the output directory `directory`.
fn refusal_writer(directory: &Path, description: &Description) -> Writer {
    let block_keys = keys(3);
    assert_eq!(description.mesh.cells[0], 12, "three blocks of four cells along x");
    let writer = Writer::new(
        directory,
        description,
        Layout { keys: &block_keys, file_count: 2 },
        CONFIGURATION,
    );
    assert!(!directory.exists(), "making a writer touches no file: begin makes the directory");
    writer
}

// Goal: an output time of two blocks in one record file reads back bit for bit: its index as
// written, the configuration byte for byte, and every value, a negative zero and a subnormal
// among them. A writer or reader that lost a bit, swapped two blocks or two variables, or
// misplaced a record fails.
#[test]
fn a_write_reads_back_bitwise_with_one_record_file() {
    let directory = scratch("one-file");
    let description = description(vec![cell_f64("u"), cell_f64("p")], 2);
    let path = write(&directory.0.join("restart"), 0, &description, 1);
    let output = read_back(&path, &description, 1);
    assert_eq!(names(&path), ["blocks", "configuration.toml", "data-000", "index.toml"]);
    let length = description.record_length();
    let places: Vec<(u32, u64)> =
        output.records.iter().map(|record| (record.file.value(), record.offset)).collect();
    assert_eq!(places, [(0, 0), (0, length)], "the records follow each other in one file");
}

// Goal: five blocks dealt to two record files go in contiguous ranges of the tree's order, the
// first file taking the extra block, each record right after the one before it in its file
// (ADR-20261217-0003, point 5), and read back bit for bit.
#[test]
fn a_write_reads_back_bitwise_with_several_record_files() {
    let directory = scratch("several-files");
    let description = description(vec![cell_f64("u"), cell_f64("p")], 5);
    let path = write(&directory.0.join("restart"), 0, &description, 2);
    let output = read_back(&path, &description, 2);
    let length = description.record_length();
    let places: Vec<(u32, u64)> =
        output.records.iter().map(|record| (record.file.value(), record.offset)).collect();
    let expected = [(0, 0), (0, length), (0, 2 * length), (1, 0), (1, length)];
    assert_eq!(places, expected, "blocks 0 to 2 in data-000, 3 and 4 in data-001");
    let sizes: Vec<u64> = ["data-000", "data-001"]
        .iter()
        .map(|name| fs::metadata(path.join(name)).expect("the file exists").len())
        .collect();
    assert_eq!(sizes, [3 * length, 2 * length], "each file holds its records and nothing else");
}

// Goal: a variable stored as `f32` beside `f64` ones reads back bit for bit, negative zero and
// subnormal included, so that a cast needs no change to `ndf`.
#[test]
fn an_f32_variable_reads_back_bitwise() {
    let directory = scratch("f32");
    let single = Variable {
        name: "density".into(),
        centring: Centring::Centre,
        value_type: ValueType::F32,
        component: None,
    };
    let description = description(vec![cell_f64("u"), single, cell_f64("p")], 2);
    let path = write(&directory.0.join("cast"), 3, &description, 1);
    let output = read_back(&path, &description, 1);
    let values = output.values(BlockNumber::new(1), VariableNumber::new(1)).expect("a read");
    assert!(matches!(values, Stored::F32(_)), "an f32 variable reads as f32: {values:?}");
    assert_eq!(description.record_length(), 8 * 8 + 8 * 4 + 8 * 8, "four bytes per f32 value");
}

// Goal: a face-centred variable holds one more value along its axis than the cells, and only
// there, and its record's length counts them (ADR-20261217-0003, point 4).
#[test]
fn a_face_centred_variable_has_one_more_value_along_its_axis() {
    let directory = scratch("face");
    let field = |axis: Axis| Variable {
        name: format!("b_{}", axis.name()).into(),
        centring: Centring::Face(axis),
        value_type: ValueType::F64,
        component: Some(axis),
    };
    let variables = vec![field(Axis::AlongX), field(Axis::AlongY), field(Axis::AlongZ)];
    let description = description(variables, 2);
    let counts: Vec<u64> = description
        .variables
        .iter()
        .map(|variable| description.mesh.values(variable.centring))
        .collect();
    assert_eq!(counts, [5 * 2, 4 * 3, 4 * 2 * 2], "4 × 2 × 1 cells, one face more along the axis");
    assert_eq!(description.mesh.values(Centring::Centre), 4 * 2, "one value per cell");
    let path = write(&directory.0.join("restart"), 0, &description, 1);
    let output = read_back(&path, &description, 1);
    let length = output.records.first().expect("a record").length;
    assert_eq!(length, (10 + 12 + 16) * 8, "the record holds every face");
}

// Goal: a block table that does not start with `NDFBLOCK` is refused, naming the table and the
// fix.
#[test]
fn a_wrong_magic_is_refused() {
    let error = refused("magic", |path| table_edit(path, |bytes| bytes[0] = b'X'));
    damaged(&error, "blocks", "does not start with `NDFBLOCK`");
}

// Goal: an index whose records are shorter than the 32 bytes of version 1.0 is refused, naming
// the index's line.
#[test]
fn a_record_size_below_32_is_refused() {
    let error = refused("record-size", |path| {
        index_edit(path, "record_bytes = 32", "record_bytes = 24");
    });
    damaged(&error, "index.toml:", "fewer than the 32");
}

// Goal: an index that counts more blocks than the table holds is refused, saying both counts.
#[test]
fn a_block_count_that_differs_from_the_table_is_refused() {
    let error = refused("block-count", |path| {
        index_edit(path, "[blocks]\ncount = 3", "[blocks]\ncount = 4");
    });
    damaged(&error, "blocks", "3 whole records, but the index says it holds 4");
}

// Goal: an index that counts more record files than the table names is refused.
#[test]
fn a_file_count_that_differs_from_the_table_is_refused() {
    let error = refused("file-count", |path| {
        index_edit(path, "[files]\ncount = 2", "[files]\ncount = 3");
    });
    damaged(&error, "blocks", "has 3 record files, but the block table names 2");
}

// Goal: a record whose length is not its variables' sizes is refused, naming the record.
#[test]
fn a_record_length_that_differs_from_its_variables_is_refused() {
    let error = refused("record-length", |path| {
        table_edit(path, |bytes| bytes[8 + 32 + 24] += 8);
    });
    damaged(&error, "blocks", "record 1 is 136 bytes long, but its variables take 128");
}

// Goal: a record file cut short is refused, naming the file, so that a reader never reads past
// its end.
#[test]
fn a_truncated_record_file_is_refused() {
    let error = refused("truncated", |path| {
        let file = fs::OpenOptions::new().write(true).open(path.join("data-001")).expect("open");
        file.set_len(100).expect("the file can be cut");
    });
    damaged(&error, "data-001", "holds 100 bytes, but its records hold 128");
}

// Goal: a record whose offset does not follow the records before it in its file is refused,
// naming the record, so that no two records overlap and none leaves a hole.
#[test]
fn a_record_offset_that_does_not_follow_the_one_before_is_refused() {
    let error = refused("offset", |path| {
        table_edit(path, |bytes| bytes[8 + 32 + 16] = 0);
    });
    damaged(&error, "blocks", "record 1 starts at byte 0 of record file 0, but the records");
    assert!(error.message.contains("end at byte 128"), "{}", error.message);
}

// Goal: a stored value that is not finite is refused when it is read, naming the block, the
// variable, the value's index and the record file: NaN is always a bug (ADR-0005). The other
// variable of that block still reads.
#[test]
fn a_stored_value_that_is_not_finite_is_refused() {
    let directory = scratch("not-finite");
    let description = refusal_description();
    let path = write(&directory.0.join("restart"), 0, &description, 2);
    let record = path.join("data-000");
    let mut bytes = fs::read(&record).expect("the record file can be read");
    let place = 8 * 8 + 2 * 8;
    bytes[place..place + 8].copy_from_slice(&f64::NAN.to_le_bytes());
    fs::write(&record, bytes).expect("the record file can be written");
    let output = Output::open(&path).expect("the output's layout still holds");
    let read = output.values(BlockNumber::new(0), VariableNumber::new(1));
    let error = read.expect_err("the NaN is refused");
    damaged(&error, "data-000", "block 0 holds a value of `v` that is not finite at index 2");
    let other = output.values(BlockNumber::new(0), VariableNumber::new(0));
    assert!(other.is_ok(), "the other variable of the block reads: {other:?}");
}

// Goal: an index whose blocks have more cells than a 64-bit count of a variable's values
// holds is refused, naming the line, not a panic of the reader's arithmetic.
#[test]
fn block_cells_whose_values_overflow_a_64_bit_count_are_refused() {
    let error = refused("values-overflow", |path| block_cells_edit(path, [u32::MAX; 3]));
    damaged(&error, "index.toml:", "its values of `u` are more than a 64-bit count holds");
}

// Goal: an index whose blocks' values fit a 64-bit count but whose record's bytes do not is
// refused, naming the line, not a panic of the reader's arithmetic.
#[test]
fn block_cells_whose_record_bytes_overflow_a_64_bit_count_are_refused() {
    let error = refused("bytes-overflow", |path| block_cells_edit(path, [u32::MAX, u32::MAX, 1]));
    damaged(&error, "index.toml:", "the bytes of its record are more than a 64-bit count holds");
}

// Goal: an index whose records fit a 64-bit count each but whose bytes over all the blocks do
// not is refused, naming `blocks.count`, so that the reader's sums over the records cannot
// overflow.
#[test]
fn block_cells_whose_records_overflow_a_64_bit_count_in_all_are_refused() {
    let error = refused("total-overflow", |path| block_cells_edit(path, [1 << 30, 1 << 29, 1]));
    damaged(&error, "index.toml:", "`blocks.count` is 3, of records of 9223372036854775808 bytes");
    assert!(error.message.contains("their bytes in all are more than a 64-bit count holds"));
}

// Goal: keys that are out of the tree's order are refused.
#[test]
fn block_keys_out_of_tree_order_are_refused() {
    let error = refused("order", |path| {
        table_edit(path, |bytes| {
            let (first, second) = (8..16, 8 + 32..16 + 32);
            let key: Vec<u8> = bytes[first.clone()].to_vec();
            bytes.copy_within(second.clone(), first.start);
            bytes[second].copy_from_slice(&key);
        });
    });
    damaged(&error, "blocks", "out of the tree's order");
}

// Goal: a key that two records share is refused.
#[test]
fn a_repeated_block_key_is_refused() {
    let error = refused("repeated", |path| {
        table_edit(path, |bytes| bytes.copy_within(8 + 32..16 + 32, 8 + 64));
    });
    damaged(&error, "blocks", "record 2 repeats the key");
}

// Goal: unknown keys and sections of the index, and record bytes past the 32 that a reader
// knows, are ignored, so that a later minor version reads (ADR-20261217-0001, point 6).
#[test]
fn unknown_keys_sections_and_record_bytes_are_ignored() {
    let directory = scratch("unknown");
    let description = refusal_description();
    let path = write(&directory.0.join("restart"), 0, &description, 2);
    index_edit(&path, "[mesh]\n", "[mesh]\nshape.kind = \"box\"\n");
    index_edit(&path, "minor = 0", "minor = 7");
    index_edit(&path, "record_bytes = 32", "record_bytes = 40");
    let index = path.join("index.toml");
    let mut text = fs::read_to_string(&index).expect("the index can be read");
    text.push_str("\n[units]\nlength = \"m\"\n");
    fs::write(&index, text).expect("the index can be written");
    table_edit(&path, |bytes| {
        let mut longer = MAGIC.to_vec();
        for record in bytes[8..].chunks(32) {
            longer.extend_from_slice(record);
            longer.extend_from_slice(&[0xA5; 8]);
        }
        *bytes = longer;
    });
    let output = read_back(&path, &description, 2);
    assert_eq!(output.index.minor, 7, "any minor version reads");
    assert_eq!(output.index.table.record_bytes, 40, "the longer records are stepped over");
}

// Goal: a `[requires]` feature that this build does not know is refused, and the message names
// it and the fix.
#[test]
fn an_unknown_required_feature_is_refused_by_name() {
    let error = refused("feature", |path| {
        let index = path.join("index.toml");
        let mut text = fs::read_to_string(&index).expect("the index can be read");
        text.push_str("\n[requires]\ncompression = true\n");
        fs::write(&index, text).expect("the index can be written");
    });
    assert_eq!(error.reason, Reason::Feature, "{}", error.message);
    assert!(error.message.contains("the feature `compression`"), "{}", error.message);
    assert!(error.message.ends_with("read it with a build of nami that reads it"));
}

// Goal: another major version is refused by its number, before any key but the format's name
// is read.
#[test]
fn another_major_version_is_refused() {
    let error = refused("major", |path| {
        index_edit(path, "major = 1", "major = 2");
        index_edit(path, "[mesh]\n", "[grid]\n");
    });
    assert_eq!(error.reason, Reason::Version, "{}", error.message);
    assert!(
        error.message.contains("index.toml:3: the output is of ndf major version 2"),
        "{}",
        error.message
    );
    assert!(error.message.ends_with("read it with a build of nami that reads it"));
}

// Goal: a write of a number that a finished output time already has replaces it, and leaves
// only the new output time: no `.partial` or `.old` directory (ADR-20261217-0001, point 7).
#[test]
fn a_write_over_an_existing_number_leaves_only_the_new_output() {
    let directory = scratch("over-existing");
    let output_directory = directory.0.join("restart");
    let first = description(vec![cell_f64("u")], 2);
    let path = write(&output_directory, 4, &first, 1);
    let second = description(vec![cell_f64("u"), cell_f64("p")], 3);
    assert_eq!(write(&output_directory, 4, &second, 2), path, "the same output time");
    assert_eq!(names(&output_directory), ["000004.ndf"], "only the new output time is left");
    let output = read_back(&path, &second, 2);
    assert_eq!(output.records.len(), 3, "the new output time's blocks");
}

// Goal: a write over a `.partial` and an `.old` directory that a crash left, with some of the
// files the writer names, removes both and leaves only the new output time.
#[test]
fn a_write_over_a_left_partial_or_old_directory_leaves_only_the_new_output() {
    let directory = scratch("over-left");
    let output_directory = directory.0.join("restart");
    for (left, files) in [
        ("000002.ndf.partial", &["data-000", "data-001"][..]),
        ("000002.ndf.old", &["index.toml", "blocks", "configuration.toml", "data-000"][..]),
    ] {
        fs::create_dir_all(output_directory.join(left)).expect("a left directory");
        for file in files {
            fs::write(output_directory.join(left).join(file), b"left by a crash").expect("a file");
        }
    }
    let description = refusal_description();
    let path = write(&output_directory, 2, &description, 2);
    assert_eq!(names(&output_directory), ["000002.ndf"], "only the new output time is left");
    drop(read_back(&path, &description, 2));
}

// Goal: a write in fewer record files than the output time it replaces, and than a `.partial`
// directory that a crash left with four-digit names, removes every record file of both and
// leaves only the new output time. A writer that removed only the record files of its own
// count would refuse `data-002` and `data-0000` as foreign.
#[test]
fn a_write_in_fewer_record_files_over_an_existing_number_leaves_only_the_new_output() {
    let directory = scratch("fewer-files");
    let output_directory = directory.0.join("restart");
    let description = refusal_description();
    let first = write(&output_directory, 5, &description, 3);
    let three = ["blocks", "configuration.toml", "data-000", "data-001", "data-002", "index.toml"];
    assert_eq!(names(&first), three, "the first output time has three record files");
    let partial = output_directory.join("000005.ndf.partial");
    fs::create_dir_all(&partial).expect("a left directory");
    for file in ["data-0000", "data-0001", "blocks"] {
        fs::write(partial.join(file), b"left by a crash").expect("a left file");
    }
    assert_eq!(write(&output_directory, 5, &description, 1), first, "the same output time");
    let one = ["blocks", "configuration.toml", "data-000", "index.toml"];
    assert_eq!(names(&first), one, "the new output time has one record file");
    assert_eq!(names(&output_directory), ["000005.ndf"], "only the new output time is left");
    drop(read_back(&first, &description, 1));
}

// Goal: a left directory that holds a file the writer does not write is not removed: the
// error names the file, so that nothing a person put there is lost.
#[test]
fn a_left_directory_holding_another_file_is_refused_by_name() {
    let directory = scratch("foreign");
    let output_directory = directory.0.join("restart");
    let partial = output_directory.join("000000.ndf.partial");
    fs::create_dir_all(&partial).expect("a left directory");
    fs::write(partial.join("notes.txt"), b"mine").expect("a file");
    let description = refusal_description();
    let block_keys = keys(3);
    let layout = Layout { keys: &block_keys, file_count: 2 };
    let mut writer = Writer::new(&output_directory, &description, layout, CONFIGURATION);
    let error = writer.begin(0, Moment { time: 0.0, steps: 0 }).expect_err("refused");
    assert_eq!(error.reason, Reason::Foreign, "{}", error.message);
    assert!(error.message.contains("000000.ndf.partial/notes.txt"), "{}", error.message);
    assert!(partial.join("notes.txt").exists(), "the file is kept");
}

// Goal: the listing shows each output's finished output times in number order, and its
// scalars files, but never a `.partial` or `.old` directory, nor other files.
#[test]
fn a_listing_shows_no_partial_or_old_directory() {
    let directory = scratch("listing");
    let run = &directory.0;
    let description = refusal_description();
    for number in [2, 0, 10] {
        drop(write(&run.join("restart"), number, &description, 2));
    }
    for left in ["000011.ndf.partial", "000012.ndf.old", "13.ndf", "notes"] {
        fs::create_dir_all(run.join("restart").join(left)).expect("another directory");
    }
    fs::create_dir_all(run.join("cast").join("000000.ndf.partial")).expect("a partial output");
    for file in ["scalars.jsonl", "Bad.jsonl", "notes.txt"] {
        fs::write(run.join(file), b"{}\n").expect("a file");
    }
    let listed = listing::list(run).expect("the run can be listed");
    let outputs: Vec<(&str, Vec<u32>)> = listed
        .outputs
        .iter()
        .map(|output| (&*output.name, output.times.iter().map(|time| time.number).collect()))
        .collect();
    assert_eq!(outputs, [("restart", vec![0, 2, 10])], "finished output times only");
    let paths: Vec<&Path> = listed.outputs[0].times.iter().map(|time| &*time.path).collect();
    assert_eq!(paths[2], run.join("restart").join("000010.ndf"));
    let scalars: Vec<&str> = listed.scalars.iter().map(|scalars| &*scalars.name).collect();
    assert_eq!(scalars, ["scalars"], "a file named by the rule");
}

// Goal: values of the wrong length for their variable are the caller's bug, which an assertion
// stops before anything is written.
#[test]
#[should_panic(expected = "the values fill it")]
fn values_of_the_wrong_length_are_refused() {
    let directory = scratch("wrong-length");
    let description = refusal_description();
    let mut writer = refusal_writer(&directory.0.join("restart"), &description);
    let output = writer.begin(0, Moment { time: 0.25, steps: 40 }).expect("the output begins");
    let values = values_f64(BlockNumber::new(0), VariableNumber::new(0), 7);
    let written = output.write(BlockNumber::new(0), VariableNumber::new(0), Values::F64(&values));
    written.expect("the write panics before it returns");
}

// Goal: a block past the layout's is the caller's bug, which an assertion stops.
#[test]
#[should_panic(expected = "the block is the output's")]
fn a_block_past_the_layout_is_refused() {
    let directory = scratch("past-layout");
    let description = refusal_description();
    let mut writer = refusal_writer(&directory.0.join("restart"), &description);
    let output = writer.begin(0, Moment { time: 0.25, steps: 40 }).expect("the output begins");
    let values = values_f64(BlockNumber::new(3), VariableNumber::new(0), 8);
    let written = output.write(BlockNumber::new(3), VariableNumber::new(0), Values::F64(&values));
    written.expect("the write panics before it returns");
}

// Goal: a variable of a block written twice is the caller's bug, which an assertion stops, so
// that two threads never write one record's values.
#[test]
#[should_panic(expected = "is written once")]
fn a_variable_written_twice_is_refused() {
    let directory = scratch("twice");
    let description = refusal_description();
    let mut writer = refusal_writer(&directory.0.join("restart"), &description);
    let output = writer.begin(0, Moment { time: 0.25, steps: 40 }).expect("the output begins");
    let values = values_f64(BlockNumber::new(1), VariableNumber::new(0), 8);
    for _ in 0..2 {
        let written =
            output.write(BlockNumber::new(1), VariableNumber::new(0), Values::F64(&values));
        written.expect("the first write succeeds, and the second panics");
    }
}

// Goal: finishing an output time before every variable of every block is written is the
// caller's bug, which an assertion stops, since the hole would read as zeros in an output time
// that looks complete.
#[test]
#[should_panic(expected = "every variable of every block is written before finish")]
fn finishing_before_every_variable_is_written_is_refused() {
    let directory = scratch("early-finish");
    let description = refusal_description();
    let mut writer = refusal_writer(&directory.0.join("restart"), &description);
    let output = writer.begin(0, Moment { time: 0.25, steps: 40 }).expect("the output begins");
    for block in [0, 1].map(BlockNumber::new) {
        block_write(&output, &description, block);
    }
    output.finish().expect("the finish panics before it returns");
}

// Goal: an error's problem with a line break is the caller's bug, which an assertion stops, so
// that every error stays one line (ADR-0041).
#[test]
#[should_panic(expected = "an output error is one line")]
fn a_problem_with_a_line_break_is_refused() {
    let place = Place { path: Path::new("restart/000000.ndf/index.toml"), line: Some(3) };
    let error = Error::new(Reason::Damaged, place, "the first line\nand the second", FIX_DAMAGED);
    panic!("the error was made: {error}");
}

/// The time and the steps that [`write`] gives an output time.
const MOMENT: Moment = Moment { time: 0.25, steps: 40 };

/// An output's directory below `scratch` whose path takes `bytes` bytes. Its parent exists, and
/// it does not.
fn long_directory(scratch: &Path, bytes: u32) -> PathBuf {
    let length = usize::try_from(bytes).expect("a u32 fits in usize");
    let mut directory = scratch.to_path_buf();
    // A name takes at most 255 bytes, so the path is padded by a parent and by its own name.
    let missing = length - directory.as_os_str().len() - 2;
    let half = missing.div_euclid(2);
    directory.push("p".repeat(half));
    fs::create_dir(&directory).expect("the parent can be created");
    directory.push("o".repeat(missing - half));
    assert_eq!(directory.as_os_str().len(), length, "the path's bytes");
    assert!(!directory.exists(), "begin makes the output's directory");
    directory
}

/// Checks that `error` is the operating system's and names the path that ends in `place`.
fn system_refused(error: &Error, place: &str) {
    assert_eq!(error.reason, Reason::System, "{}", error.message);
    assert!(error.message.contains(&format!("{place}: ")), "names {place}: {}", error.message);
}

/// Leaves the output time directory `name` in the output directory `output`, with `files` in it.
fn left(output: &Path, name: &str, files: &[&str]) -> PathBuf {
    assert!(!output.exists(), "the test leaves the output's only directory");
    let directory = output.join(name);
    fs::create_dir_all(&directory).expect("a left directory");
    for file in files {
        fs::write(directory.join(file), b"left by a crash").expect("a left file");
    }
    assert_eq!(names(&directory).len(), files.len(), "the files are there");
    directory
}

// Goal: begin gives each record file the length of its records, before any value is written.
#[test]
fn a_begun_output_time_has_its_record_files_at_their_length() {
    let directory = scratch("begun");
    let output_directory = directory.0.join("restart");
    let description = refusal_description();
    let mut writer = refusal_writer(&output_directory, &description);
    let _: OutputWrite<'_> = writer.begin(0, MOMENT).expect("the output begins");
    let partial = output_directory.join("000000.ndf.partial");
    let sizes = ["data-000", "data-001"]
        .map(|name| fs::metadata(partial.join(name)).expect("the file exists").len());
    let length = description.record_length();
    assert_eq!(sizes, [2 * length, length], "two records, then one");
}

// Goal: an output of a single block, the fewest there can be, reads back bit for bit.
#[test]
fn an_output_of_one_block_reads_back_bitwise() {
    let directory = scratch("one-block");
    let description = description(vec![cell_f64("u")], 1);
    let path = write(&directory.0.join("restart"), 0, &description, 1);
    let output = read_back(&path, &description, 1);
    assert_eq!(output.records.len(), 1, "one block");
}

// Goal: an output without blocks is the caller's bug, which an assertion names.
#[test]
#[should_panic(expected = "an output holds 1 to 4294967295 blocks, not 0")]
fn an_output_without_blocks_is_refused() {
    let layout = Layout { keys: &[], file_count: 1 };
    let directory = Path::new("restart");
    drop(Writer::new(directory, &refusal_description(), layout, CONFIGURATION));
}

// Goal: an output's directory may take 345 bytes: with the longest names of a directory and a
// file in it, 18 bytes each, and two separators, a path then takes 383, one below the limit.
#[test]
fn an_output_whose_paths_stay_just_under_the_limit_is_written() {
    let directory = scratch("longest");
    let output_directory = long_directory(&directory.0, 345);
    let description = refusal_description();
    let path = write(&output_directory, 7, &description, 2);
    drop(read_back(&path, &description, 2));
}

// Goal: an output's directory of 346 bytes, whose longest path would reach the limit of 384, is
// refused at init, not at the first write.
#[test]
#[should_panic(expected = "an output's paths stay under 384 bytes")]
fn an_output_whose_paths_reach_the_limit_is_refused() {
    let directory = scratch("too-long");
    drop(refusal_writer(&long_directory(&directory.0, 346), &refusal_description()));
}

// Goal: a description whose index the reader would refuse, here since the bytes of its blocks
// in all are more than a 64-bit count holds, is refused at init, not once a run has written it.
#[test]
#[should_panic(expected = "the index's text must read back")]
fn a_description_that_does_not_read_back_is_refused() {
    let mut description = refusal_description();
    description.mesh.block_cells = [1 << 30, 1 << 29, 1];
    assert_eq!(description.record_length(), 1 << 63, "one record's bytes fit");
    let layout = Layout { keys: &keys(3), file_count: 3 };
    drop(Writer::new(Path::new("restart"), &description, layout, CONFIGURATION));
}

// Goal: a left directory with 1000 record files, as many as three digits number, is removed
// whole, and nothing past them is looked for by a name of three digits.
#[test]
fn a_left_directory_with_a_thousand_record_files_is_removed() {
    let directory = scratch("thousand-left");
    let output_directory = directory.0.join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    let numbered: Vec<String> = (0..1000).map(|file| format!("data-{file:03}")).collect();
    let files: Vec<&str> = numbered.iter().map(String::as_str).collect();
    let old = left(&output_directory, "000000.ndf.old", &files);
    let _: OutputWrite<'_> = writer.begin(0, MOMENT).expect("the output begins");
    assert!(!old.exists(), "the left directory is gone");
}

// Goal: record files past a gap in the numbers, which no writer leaves, are kept, and the error
// says that the directory holds a file that the writer does not write.
#[test]
fn record_files_past_a_gap_are_kept() {
    let directory = scratch("gap");
    let output_directory = directory.0.join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    let files = ["data-000", "data-002", "data-003"];
    let old = left(&output_directory, "000000.ndf.old", &files);
    let error = writer.begin(0, MOMENT).expect_err("the files past the gap are foreign");
    assert_eq!(error.reason, Reason::Foreign, "{}", error.message);
    assert_eq!(names(&old), ["data-002", "data-003"], "the files past the gap are kept");
}

// Goal: a removal that the system refuses partway, here of a directory in a file's place, is an
// error that names it, and the index went first: what is left has no index to read.
#[test]
fn a_refused_removal_of_a_file_is_an_error_after_the_index_is_gone() {
    let directory = scratch("refused-file");
    let output_directory = directory.0.join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    let old = left(&output_directory, "000000.ndf.old", &["blocks", "index.toml"]);
    fs::create_dir(old.join("configuration.toml")).expect("a directory in the file's place");
    let error = writer.begin(0, MOMENT).expect_err("a directory is not removed as a file");
    system_refused(&error, "/000000.ndf.old/configuration.toml");
    assert_eq!(names(&old), ["blocks", "configuration.toml"], "only the index is gone");
}

// Goal: record files are removed from the last down, so that a removal that stops partway
// leaves no gap in the numbers, and the refusal is an error that names the file.
#[test]
fn a_refused_removal_of_a_record_file_leaves_no_gap() {
    let directory = scratch("refused-record");
    let output_directory = directory.0.join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    let old = left(&output_directory, "000000.ndf.old", &["data-000", "data-002"]);
    fs::create_dir(old.join("data-001")).expect("a directory in the file's place");
    let error = writer.begin(0, MOMENT).expect_err("a directory is not removed as a file");
    system_refused(&error, "/000000.ndf.old/data-001");
    assert_eq!(names(&old), ["data-000", "data-001"], "only the last file is gone");
}

// Goal: a left directory that the system refuses to remove for another reason than a file in
// it, here since it is a symbolic link, is the system's error, not a foreign file's.
#[test]
fn a_link_in_the_place_of_a_left_directory_is_an_error() {
    let directory = scratch("link");
    let output_directory = directory.0.join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    let target = left(&output_directory, "elsewhere", &[]);
    symlink(&target, output_directory.join("000000.ndf.old")).expect("a link can be made");
    let error = writer.begin(0, MOMENT).expect_err("a link is not removed as a directory");
    system_refused(&error, "/000000.ndf.old");
    assert!(target.is_dir(), "the link's target is kept");
}

// Goal: an output in a run's directory that does not exist is an error that names the output's
// directory, which begin could not create.
#[test]
fn an_output_in_a_missing_run_directory_is_an_error() {
    let directory = scratch("no-run");
    let output_directory = directory.0.join("run").join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    let error = writer.begin(0, MOMENT).expect_err("the run's directory is missing");
    system_refused(&error, "/run/restart");
}

// Goal: a partial directory that cannot be created, here since the output's directory is a link
// to nothing, is an error that names it, not a panic.
#[test]
fn a_partial_directory_that_cannot_be_created_is_an_error() {
    let directory = scratch("dangling");
    let output_directory = directory.0.join("restart");
    let mut writer = refusal_writer(&output_directory, &refusal_description());
    symlink(directory.0.join("missing"), &output_directory).expect("a link can be made");
    let error = writer.begin(0, MOMENT).expect_err("the output's directory leads nowhere");
    system_refused(&error, "/restart/000000.ndf.partial");
}

// Goal: a block table whose file cannot be created is an error that names it, and no output time
// is put in place.
#[test]
fn a_table_that_cannot_be_created_is_an_error() {
    let directory = scratch("no-table");
    let output_directory = directory.0.join("restart");
    let description = refusal_description();
    let mut writer = refusal_writer(&output_directory, &description);
    let output = writer.begin(0, MOMENT).expect("the output begins");
    (0..3).for_each(|block| block_write(&output, &description, BlockNumber::new(block)));
    let partial = output_directory.join("000000.ndf.partial");
    fs::create_dir(partial.join("blocks")).expect("a directory in the file's place");
    let error = output.finish().expect_err("a directory is there");
    system_refused(&error, "/000000.ndf.partial/blocks");
    assert_eq!(names(&output_directory), ["000000.ndf.partial"], "nothing is put in place");
}

// Goal: an output time that cannot be moved aside, here since a file has the old one's name, is
// an error that names it, and it stays in place with its bytes.
#[test]
fn an_output_time_that_cannot_be_moved_aside_stays_in_place() {
    let directory = scratch("not-aside");
    let output_directory = directory.0.join("restart");
    let description = refusal_description();
    let mut writer = refusal_writer(&output_directory, &description);
    let path = write(&output_directory, 4, &description, 2);
    let output = writer.begin(4, MOMENT).expect("the output begins");
    (0..3).for_each(|block| block_write(&output, &description, BlockNumber::new(block)));
    fs::write(output_directory.join("000004.ndf.old"), b"a file").expect("a file");
    let error = output.finish().expect_err("a directory does not replace a file");
    system_refused(&error, "/restart/000004.ndf");
    drop(read_back(&path, &description, 2));
}

// Goal: an output time that a write replaces keeps a file that the writer does not write, in the
// `.old` directory, and the error names the file and says why; the new output time is in place.
#[test]
fn a_replaced_output_time_keeps_another_file() {
    let directory = scratch("replaced-foreign");
    let output_directory = directory.0.join("restart");
    let description = refusal_description();
    let mut writer = refusal_writer(&output_directory, &description);
    let path = write(&output_directory, 4, &description, 2);
    fs::write(path.join("notes.txt"), b"mine").expect("a file");
    let output = writer.begin(4, MOMENT).expect("the output begins");
    (0..3).for_each(|block| block_write(&output, &description, BlockNumber::new(block)));
    let error = output.finish().expect_err("the old output time holds another file");
    assert_eq!(error.reason, Reason::Foreign, "{}", error.message);
    let words = "/000004.ndf.old/notes.txt: the writer removes this directory, but does not write \
                 this file in it: ";
    assert!(error.message.contains(words), "{}", error.message);
    assert_eq!(names(&output_directory.join("000004.ndf.old")), ["notes.txt"], "it is kept");
    drop(read_back(&path, &description, 2));
}

/// Writes `values` as the first block's variable `variable` of an output of an `f64` and an
/// `f32` one, in the scratch directory of `test`.
fn block_write_first(test: &str, variable: u32, values: Values<'_>) -> Result<(), Error> {
    let directory = scratch(test);
    let single = Variable { value_type: ValueType::F32, ..cell_f64("v") };
    let description = description(vec![cell_f64("u"), single], 3);
    let mut writer = refusal_writer(&directory.0.join("restart"), &description);
    let output = writer.begin(0, MOMENT).expect("the output begins");
    output.write(BlockNumber::new(0), VariableNumber::new(variable), values)
}

// Goal: one `f64` that is not finite among finite ones is a bug, which an assertion stops before
// it is written (ADR-0005).
#[test]
#[should_panic(expected = "a value to write is not finite")]
fn one_f64_that_is_not_finite_is_refused() {
    let values = [1.0, 2.0, 3.0, f64::NAN, 5.0, 6.0, 7.0, 8.0];
    let written = block_write_first("nan-f64", 0, Values::F64(&values));
    panic!("the values were taken: {written:?}");
}

// Goal: one `f32` that is not finite among finite ones is a bug, which an assertion stops before
// it is written (ADR-0005).
#[test]
#[should_panic(expected = "a value to write is not finite")]
fn one_f32_that_is_not_finite_is_refused() {
    let values = [1.0, 2.0, 3.0, f32::INFINITY, 5.0, 6.0, 7.0, 8.0];
    let written = block_write_first("infinite-f32", 1, Values::F32(&values));
    panic!("the values were taken: {written:?}");
}

// Goal: an output time that lacks one of its files is an error that names the file and the fix,
// not a panic of the reader.
#[test]
fn a_missing_file_is_refused_by_name() {
    let directory = scratch("missing-file");
    let path = write(&directory.0.join("restart"), 0, &refusal_description(), 2);
    for name in ["index.toml", "blocks", "configuration.toml", "data-001"] {
        let (file, aside) = (path.join(name), directory.0.join(name));
        fs::rename(&file, &aside).expect("the file can be moved out");
        let error = Output::open(&path).expect_err("the output lacks a file");
        assert_eq!(error.reason, Reason::System, "{error}");
        assert!(error.message.starts_with(&format!("{}: ", file.display())), "{error}");
        assert!(error.message.ends_with("names an output that you may read"), "{error}");
        fs::rename(&aside, &file).expect("the file can be moved back");
    }
    assert!(Output::open(&path).is_ok(), "with every file back, the output opens");
}

// Goal: a text file that is not UTF-8 is refused as damaged, naming it, not a panic of the reader.
#[test]
fn a_configuration_that_is_not_utf_8_is_refused() {
    let error = refused("not-utf-8", |path| {
        fs::write(path.join("configuration.toml"), [0xFF]).expect("the file can be written");
    });
    damaged(&error, "configuration.toml", ": the file is not UTF-8: ");
}

// Goal: a record file that is cut short after the output was opened is an error of the read,
// which names the file, not a panic or values made up.
#[test]
fn a_record_file_cut_after_opening_is_refused_when_it_is_read() {
    let directory = scratch("cut-open");
    let path = write(&directory.0.join("restart"), 0, &refusal_description(), 2);
    let output = Output::open(&path).expect("the output is whole");
    let record = path.join("data-000");
    let file = fs::OpenOptions::new().write(true).open(&record).expect("the file can be opened");
    file.set_len(100).expect("the file can be cut");
    let read = output.values(BlockNumber::new(0), VariableNumber::new(1));
    let error = read.expect_err("the variable is cut short");
    assert_eq!(error.reason, Reason::System, "{error}");
    assert!(error.message.starts_with(&format!("{}: ", record.display())), "{error}");
    let first = output.values(BlockNumber::new(0), VariableNumber::new(0));
    assert!(first.is_ok(), "the variable before the cut reads: {first:?}");
}
