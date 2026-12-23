//! The block table of a `.ndf` output, the file `blocks` (ADR-20261217-0003, point 3).
//!
//! The eight bytes `NDFBLOCK`, then one record per block in the tree's order, `record_bytes`
//! each. In version 1.0 a record is 32 bytes, little-endian: the block's Morton key, its record
//! file, its offset in that file and its length in bytes, each a `u64`. A reader steps by
//! `record_bytes` and skips the bytes after the fields it knows.
//!
//! A [`Key`] is ADR-0038's, point 2: the logical coordinates of the block's lowest corner, in
//! blocks of the run's finest level, 19 bits per direction, interleaved with x in the lowest
//! bit of each triple, above a 5-bit field that holds the block's level. Sorted keys are the
//! tree's order. Until refinement every block is at level 0, and a run of one block has the
//! single key 0. No other crate encodes keys yet. The outputs plan has the solver write its
//! blocks' keys with this one, and the viewer place blocks with it and the index's `[mesh]`.
//! When `mesh` gains Morton keys, its plan moves this encoder to a crate both can depend on, so
//! that there is one.

/// The eight bytes that the file `blocks` starts with.
pub const MAGIC: [u8; 8] = *b"NDFBLOCK";

/// The bytes of a record in version 1.0: the least that a reader accepts.
pub const RECORD_BYTES: u32 = 32;

/// The bits of a key's level field, below its coordinates.
const LEVEL_BITS: u32 = 5;

/// The bits of each coordinate of a block's corner.
pub const COORDINATE_BITS: u32 = 19;

/// The finest level that a key may hold: a single root block refined 19 times has 2¹⁹ blocks
/// per direction (ADR-0038, point 2).
pub const LEVEL_MAX: u32 = 19;

/// A block's Morton key: its level and the lowest corner's coordinates, interleaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(u64);

/// A block's place in the tree's order, counted from zero: its record's place in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockNumber(u32);

/// A record file's number, counted from zero: `data-000` is file 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileNumber(u32);

/// One block's record in the table: where its values are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    /// The block's key.
    pub key: Key,
    /// The record file that holds the block's values.
    pub file: FileNumber,
    /// Where the block's values start in that file, in bytes.
    pub offset: u64,
    /// The bytes of the block's values.
    pub length: u64,
}

/// What the index says of the table: its records and the bytes of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableShape {
    /// The records, one per block.
    pub count: u32,
    /// The bytes of each record: [`RECORD_BYTES`] in version 1.0, more in a later minor
    /// version.
    pub record_bytes: u32,
}

impl Key {
    /// The key of the block at `level` whose lowest corner lies at `corner`, x, y and z, in
    /// blocks of the run's finest level.
    #[must_use]
    pub fn new(level: u32, corner: [u32; 3]) -> Self {
        assert!(level <= LEVEL_MAX, "a key's level is at most {LEVEL_MAX}: {level}");
        let limit = 1_u32 << COORDINATE_BITS;
        assert!(corner.iter().all(|&coordinate| coordinate < limit), "{corner:?} has 19 bits");
        let mut bits = u64::from(level);
        for bit in 0..COORDINATE_BITS {
            for (axis, &coordinate) in [0_u32, 1, 2].iter().zip(&corner) {
                let set = u64::from((coordinate >> bit) & 1);
                bits |= set << (LEVEL_BITS + 3 * bit + axis);
            }
        }
        let key = Self(bits);
        assert_eq!(key.level(), level, "the level field holds the level");
        key
    }

    /// The key whose stored bits are `bits`, as the table holds it.
    #[must_use]
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// The key's bits, as the table stores them.
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// The block's level, from the key's level field.
    #[must_use]
    pub fn level(self) -> u32 {
        let field = self.0 & ((1 << LEVEL_BITS) - 1);
        let level = u32::try_from(field).expect("five bits fit in u32");
        assert!(level < 1 << LEVEL_BITS, "the field holds five bits");
        let position = self.0 >> LEVEL_BITS << LEVEL_BITS;
        assert_eq!(position | u64::from(level), self.0, "the level and the position are the key");
        level
    }

    /// The coordinates of the block's lowest corner, x, y and z, in blocks of the run's finest
    /// level.
    #[must_use]
    pub fn corner(self) -> [u32; 3] {
        let mut corner = [0_u32; 3];
        for bit in 0..COORDINATE_BITS {
            for (axis, coordinate) in [0_u32, 1, 2].into_iter().zip(&mut corner) {
                let set = (self.0 >> (LEVEL_BITS + 3 * bit + axis)) & 1;
                *coordinate |= u32::try_from(set).expect("one bit fits in u32") << bit;
            }
        }
        // #[gamma::skip(literal.int_increment, reason = "the loop sets only 19 bits")]
        let limit = 1_u32 << COORDINATE_BITS;
        assert!(corner.iter().all(|&coordinate| coordinate < limit), "{corner:?} has 19 bits");
        corner
    }
}

impl BlockNumber {
    /// The block number of raw value `value`.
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

impl FileNumber {
    /// The file number of raw value `value`.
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

/// The file `blocks` of `records`, in the tree's order: the magic, then each record in 32
/// bytes.
#[must_use]
pub fn encode(records: &[Record]) -> Box<[u8]> {
    assert!(!records.is_empty(), "an output holds at least one block");
    let sorted = records.is_sorted_by(|before, after| before.key < after.key);
    assert!(sorted, "the records follow the tree's order, each key once");
    let record_bytes = usize::try_from(RECORD_BYTES).expect("a u32 fits in usize");
    // #[gamma::skip(arith.add_to_mul, arith.mul_to_add, arith.mul_to_div, reason = "a Vec grows")]
    let mut table = Vec::with_capacity(MAGIC.len() + records.len() * record_bytes);
    table.extend_from_slice(&MAGIC);
    for record in records {
        let fields = [record.key.0, u64::from(record.file.0), record.offset, record.length];
        for field in fields {
            table.extend_from_slice(&field.to_le_bytes());
        }
    }
    assert_eq!(table.len(), MAGIC.len() + records.len() * record_bytes, "32 bytes per record");
    table.into_boxed_slice()
}

/// The records of `table`, the bytes of a file `blocks` that holds `shape`'s records.
///
/// It refuses a wrong magic, a record size below 32, another count of records, a key that
/// ADR-0038 cannot produce, a file number past `u32`, and keys that repeat or are out of the
/// tree's order.
///
/// # Errors
///
/// The problem, in words, when a check fails.
pub fn decode(table: &[u8], shape: TableShape) -> Result<Box<[Record]>, String> {
    let TableShape { count, record_bytes } = shape;
    if table.get(..MAGIC.len()) != Some(&MAGIC[..]) {
        return Err("the block table does not start with `NDFBLOCK`".to_owned());
    }
    if record_bytes < RECORD_BYTES {
        return Err(format!("a record holds {record_bytes} bytes, fewer than {RECORD_BYTES}"));
    }
    let records = table.get(MAGIC.len()..).expect("the table starts with the magic");
    let held = u64::try_from(records.len()).expect("a length fits in u64");
    let stride = u64::from(record_bytes);
    let whole = held.div_euclid(stride);
    if !held.is_multiple_of(stride) || whole != u64::from(count) {
        return Err(format!(
            "the block table holds {held} bytes of records of {record_bytes} bytes, {whole} \
             whole records, but the index says it holds {count}"
        ));
    }
    let records_count = usize::try_from(count).expect("a u32 fits in usize");
    let mut decoded: Vec<Record> = Vec::with_capacity(records_count);
    let step = usize::try_from(record_bytes).expect("a u32 fits in usize");
    // #[gamma::skip(range.exclusive_to_inclusive, reason = "the chunks end first")]
    let numbers = 0..count;
    for (number, record) in numbers.zip(records.chunks_exact(step)) {
        let next = record_decode(record, number)?;
        order_check(&decoded, next.key, number)?;
        decoded.push(next);
    }
    assert_eq!(decoded.len(), records_count, "one record per block");
    // #[gamma::skip(relational.lt_to_le, reason = "order_check refuses a repeated key")]
    let sorted = decoded.is_sorted_by(|before, after| before.key < after.key);
    assert!(sorted, "the records follow the tree's order, each key once");
    Ok(decoded.into_boxed_slice())
}

/// The fields of the record `number`, the bytes `record`, which hold at least 32, or what is
/// wrong with them: a key that ADR-0038 cannot produce, or a file number past `u32`.
fn record_decode(record: &[u8], number: u32) -> Result<Record, String> {
    let known = usize::try_from(RECORD_BYTES).expect("a u32 fits in usize");
    let fields = record.get(..known).expect("a record holds at least 32 bytes");
    let (words, rest) = fields.as_chunks::<8>();
    assert!(rest.is_empty(), "32 bytes are four words");
    let [key, file, offset, length] = words else {
        panic!("32 bytes are four words, not {}", words.len());
    };
    let key_field = u64::from_le_bytes(*key);
    key_check(key_field, number)?;
    let file_field = u64::from_le_bytes(*file);
    let Ok(file_number) = u32::try_from(file_field) else {
        return Err(format!("record {number} names record file {file_field}, past `u32`"));
    };
    let decoded = Record {
        key: Key(key_field),
        file: FileNumber(file_number),
        offset: u64::from_le_bytes(*offset),
        length: u64::from_le_bytes(*length),
    };
    assert_eq!(u64::from(decoded.file.0), file_field, "the file number is the field's");
    Ok(decoded)
}

/// Whether `bits`, the key of record `number`, is one that ADR-0038 can produce, or what is
/// wrong with it: a level above [`LEVEL_MAX`], or a bit set above the 62 that the level and the
/// three coordinates take. [`Key::corner`] drops those bits, so such a key would name the same
/// block as another.
fn key_check(bits: u64, number: u32) -> Result<(), String> {
    let used = LEVEL_BITS + 3 * COORDINATE_BITS;
    assert_eq!(used, 62, "a key takes 5 bits of level and 3 × 19 of coordinates");
    let level = Key(bits).level();
    if level > LEVEL_MAX {
        return Err(format!(
            "record {number}'s key {bits:#x} has the level {level}, above the {LEVEL_MAX} of \
             ADR-0038"
        ));
    }
    if bits >> used != 0 {
        return Err(format!(
            "record {number}'s key {bits:#x} sets a bit above the {used} that ADR-0038 uses"
        ));
    }
    assert_eq!(Key::new(level, Key(bits).corner()).0, bits, "the key is its level and corner");
    Ok(())
}

/// Whether the key `next` of record `number` follows the last of `decoded`, the records before
/// it, in the tree's order, or what is wrong: it repeats that key, or comes before it.
fn order_check(decoded: &[Record], next: Key, number: u32) -> Result<(), String> {
    let Some(previous) = decoded.last() else {
        assert_eq!(number, 0, "only the first record has none before it");
        return Ok(());
    };
    assert!(number > 0, "a record after the first");
    let (before, after) = (previous.key.0, next.0);
    if after == before {
        return Err(format!("record {number} repeats the key {after:#x} of the record before it"));
    }
    // #[gamma::skip(relational.lt_to_le, reason = "equal keys have returned above")]
    let misplaced = after < before;
    if misplaced {
        return Err(format!(
            "record {number}'s key {after:#x} comes before the key {before:#x} of the record \
             before it: the records are out of the tree's order"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: a key gives back the level and the corner it was made from, at the extremes of
    // both fields and in between, so that no bit of one leaks into the other.
    #[test]
    fn a_key_round_trips_its_level_and_position() {
        let largest = (1 << COORDINATE_BITS) - 1;
        let cases = [
            (0, [0, 0, 0]),
            (0, [1, 0, 0]),
            (0, [0, 1, 0]),
            (0, [0, 0, 1]),
            (3, [5, 6, 7]),
            (LEVEL_MAX, [largest, 0, largest]),
            (LEVEL_MAX, [largest, largest, largest]),
            (7, [0x5_5555, 0x2_AAAA, 0x7_0F0F]),
        ];
        for (level, corner) in cases {
            let key = Key::new(level, corner);
            assert_eq!((key.level(), key.corner()), (level, corner), "{key:?}");
            assert_eq!(Key::from_bits(key.bits()), key, "the bits are the key");
        }
        assert_eq!(Key::new(0, [0, 0, 0]).bits(), 0, "one block at level 0 has the key 0");
        assert_eq!(Key::new(0, [1, 0, 0]).bits(), 1 << LEVEL_BITS, "x is the lowest bit");
        assert_eq!(Key::new(0, [0, 0, 1]).bits(), 4 << LEVEL_BITS, "z is the highest");
    }

    // Goal: level-0 keys sort in the Morton order, the z-order curve with x fastest, so that
    // sorted keys are the tree's order: in a 4 × 2 × 2 root grid, the first 2 × 2 × 2 cube,
    // then the next.
    #[test]
    fn level_0_keys_sort_in_morton_order() {
        let corners = (0..16).map(|cell: u32| [cell & 3, (cell >> 2) & 1, cell >> 3]);
        let mut keys: Vec<Key> = corners.map(|corner| Key::new(0, corner)).collect();
        assert_eq!(keys.len(), 16, "a 4 × 2 × 2 root grid");
        keys.sort_unstable();
        let order: Vec<[u32; 3]> = keys.iter().map(|key| key.corner()).collect();
        let expected = [
            [0, 0, 0],
            [1, 0, 0],
            [0, 1, 0],
            [1, 1, 0],
            [0, 0, 1],
            [1, 0, 1],
            [0, 1, 1],
            [1, 1, 1],
            [2, 0, 0],
            [3, 0, 0],
            [2, 1, 0],
            [3, 1, 0],
            [2, 0, 1],
            [3, 0, 1],
            [2, 1, 1],
            [3, 1, 1],
        ];
        assert_eq!(order, expected, "x fastest, then y, then z, cube by cube");
    }

    // Goal: a table decodes to the records it was encoded from, and a later minor version's
    // longer records decode too, their extra bytes skipped.
    #[test]
    fn a_table_decodes_to_its_records_at_any_record_size() {
        let records = [
            Record { key: Key::new(0, [0, 0, 0]), file: FileNumber(0), offset: 0, length: 16 },
            Record { key: Key::new(0, [1, 0, 0]), file: FileNumber(1), offset: 0, length: 16 },
        ];
        let table = encode(&records);
        let shape = TableShape { count: 2, record_bytes: RECORD_BYTES };
        assert_eq!(decode(&table, shape).as_deref(), Ok(&records[..]));
        let mut longer = MAGIC.to_vec();
        for record in table.get(8..).expect("the records").as_chunks::<32>().0 {
            longer.extend_from_slice(record);
            longer.extend_from_slice(&[0xAB; 8]);
        }
        let shape_longer = TableShape { count: 2, record_bytes: 40 };
        assert_eq!(decode(&longer, shape_longer).as_deref(), Ok(&records[..]));
    }

    // Goal: a key that ADR-0038 cannot produce is refused, so that no two keys name one block:
    // a level above 19, and a bit set above the 62 of the level and the coordinates.
    #[test]
    fn a_key_that_adr_0038_cannot_produce_is_refused() {
        let shape = TableShape { count: 1, record_bytes: RECORD_BYTES };
        let refused = [
            (20, "has the level 20, above the 19"),
            (1 << 62, "sets a bit above the 62"),
            (1 << 63, "sets a bit above the 62"),
        ];
        for (bits, words) in refused {
            let mut table = MAGIC.to_vec();
            for field in [bits, 0, 0, 16] {
                table.extend_from_slice(&u64::to_le_bytes(field));
            }
            let found = decode(&table, shape).expect_err("the key is refused");
            assert!(found.contains(words), "{bits:#x}: {found}");
        }
        let highest = Key::new(LEVEL_MAX, [(1 << COORDINATE_BITS) - 1; 3]);
        assert!(key_check(highest.bits(), 0).is_ok(), "the highest key ADR-0038 makes is kept");
    }

    // Goal: a corner past the 19 bits of a coordinate is the caller's bug, which an assertion
    // stops, since the key would name another block.
    #[test]
    #[should_panic(expected = "has 19 bits")]
    fn a_corner_past_19_bits_is_refused() {
        let key = Key::new(0, [1 << COORDINATE_BITS, 0, 0]);
        panic!("the key was made: {key:?}");
    }

    // Goal: two records with one key are the writer's bug, which an assertion stops before a
    // reader has to refuse the table.
    #[test]
    #[should_panic(expected = "each key once")]
    fn encoding_a_repeated_key_is_refused() {
        let key = Key::new(0, [0, 0, 0]);
        let record = Record { key, file: FileNumber(0), offset: 0, length: 16 };
        drop(encode(&[record, record]));
    }

    // Goal: a table whose size does not fit the index's shape is refused, saying what it holds:
    // records of fewer than 32 bytes, and a last record that is cut short although the whole
    // ones are as many as the index counts.
    #[test]
    fn a_table_that_does_not_fit_its_shape_is_refused() {
        let table = |bytes: usize| [&MAGIC[..], &vec![0; bytes]].concat();
        let short = decode(&table(24), TableShape { count: 1, record_bytes: 24 });
        assert_eq!(short, Err("a record holds 24 bytes, fewer than 32".to_owned()));
        let cut = decode(&table(62), TableShape { count: 1, record_bytes: RECORD_BYTES });
        let expected = "the block table holds 62 bytes of records of 32 bytes, 1 whole records, \
                        but the index says it holds 1";
        assert_eq!(cut, Err(expected.to_owned()));
    }

    // Goal: a refused record is named by its own number, for its key and for its file.
    #[test]
    fn a_refused_record_is_named_by_its_number() {
        let shape = TableShape { count: 2, record_bytes: RECORD_BYTES };
        let refusal = |second: [u64; 4]| {
            let mut table = MAGIC.to_vec();
            for field in [[0, 0, 0, 16], second].concat() {
                table.extend_from_slice(&field.to_le_bytes());
            }
            decode(&table, shape).expect_err("the second record is refused")
        };
        let key = refusal([20, 0, 16, 16]);
        assert_eq!(key, "record 1's key 0x14 has the level 20, above the 19 of ADR-0038");
        let file = refusal([1 << LEVEL_BITS, 1 << 32, 0, 16]);
        assert_eq!(file, "record 1 names record file 4294967296, past `u32`");
    }
}
