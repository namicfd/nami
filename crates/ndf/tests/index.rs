//! The public API of `ndf::index`: the exact text of an index and what it reads back as, each
//! refusal of the reader with its problem and line, and the bounds on what an index may hold.

use ndf::blocks::TableShape;
use ndf::error::{Problem, Reason};
use ndf::index::{
    Axis, BuildFields, Centring, Coordinates, Description, Index, Mesh, Moment, OutputSection,
    Parameter, ProblemSection, VARIABLES_MAX, ValueType, Variable, VariableNumber, moment_write,
    read, text_around_moment,
};
use ndf::toml::{Source, Value};

/// The index that these tests write, read and change, written out by hand. Every line that a
/// test changes occurs once.
const INDEX: &str = r#"[format]
name = "ndf"
major = 1
minor = 0

[output]
name = "density_cast"
kind = "cast"
precision = "single"
time = 1.25e-1
steps = 48

[problem]
name = "orszag_tang"
system = "mhd"

[mesh]
coordinates = "cartesian"
lower.x = -5e-1
lower.y = -2.5e-1
lower.z = -1.25e-1
upper.x = 1.5e0
upper.y = 7.5e-1
upper.z = 3.75e-1
cells.x = 8
cells.y = 6
cells.z = 4
block_cells.x = 4
block_cells.y = 3
block_cells.z = 2
levels = 1

[variable.density]
position = 0
centring = "cell"
type = "f32"

[variable.b_y]
position = 1
centring = "face_y"
type = "f64"
component = "y"

[variable.b_z]
position = 2
centring = "face_z"
type = "f64"
component = "z"

[blocks]
count = 8
record_bytes = 32

[files]
count = 2

[build]
results_version = 4
commit = "0123456789abcdef"
tree = "dirty"
rustc = "rustc 1.94.0"
cargo_lock = "fedcba9876543210"
target = "aarch64-apple-darwin"
cpu_flags = "+neon"
combination = "Mhd, Plm, Hlld, Rk2"
different_build = "commit,tree"
"#;

/// The `[variable.<name>]` sections of [`INDEX`].
const VARIABLES: &str = r#"[variable.density]
position = 0
centring = "cell"
type = "f32"

[variable.b_y]
position = 1
centring = "face_y"
type = "f64"
component = "y"

[variable.b_z]
position = 2
centring = "face_z"
type = "f64"
component = "z""#;

/// The cells of a block of [`INDEX`].
const BLOCK_CELLS: &str = "block_cells.x = 4\nblock_cells.y = 3\nblock_cells.z = 2";

/// A `f64` variable at the cells' centres.
fn cell_f64(name: &str) -> Variable {
    assert!(!name.is_empty(), "a variable has a name");
    Variable {
        name: name.into(),
        centring: Centring::Centre,
        value_type: ValueType::F64,
        component: None,
    }
}

/// What [`INDEX`] describes.
fn description() -> Description {
    let face = |name: &str, axis| Variable {
        name: name.into(),
        centring: Centring::Face(axis),
        value_type: ValueType::F64,
        component: Some(axis),
    };
    let density = Variable { value_type: ValueType::F32, ..cell_f64("density") };
    let precision = Parameter { name: "precision".into(), value: Value::Text("single".into()) };
    let description = Description {
        output: OutputSection {
            name: "density_cast".into(),
            kind: "cast".into(),
            parameters: Box::new([precision]),
        },
        problem: ProblemSection {
            name: "orszag_tang".into(),
            system: "mhd".into(),
            parameters: Box::new([]),
        },
        mesh: Mesh {
            coordinates: Coordinates::Cartesian,
            lower: [-0.5, -0.25, -0.125],
            upper: [1.5, 0.75, 0.375],
            cells: [8, 6, 4],
            block_cells: [4, 3, 2],
            levels: 1,
        },
        variables: Box::new([density, face("b_y", Axis::AlongY), face("b_z", Axis::AlongZ)]),
        build: BuildFields {
            results_version: 4,
            commit: "0123456789abcdef".into(),
            tree: "dirty".into(),
            rustc: "rustc 1.94.0".into(),
            cargo_lock: "fedcba9876543210".into(),
            target: "aarch64-apple-darwin".into(),
            cpu_flags: "+neon".into(),
            combination: "Mhd, Plm, Hlld, Rk2".into(),
            different_build: "commit,tree".into(),
        },
    };
    let bytes = 4 * 3 * 2 * 4 + 4 * 4 * 2 * 8 + 4 * 3 * 3 * 8;
    assert_eq!(description.record_length(), bytes, "cells of 4 bytes, faces of 8");
    description
}

/// The description of [`INDEX`] with blocks of `block_cells` and `variables` instead.
fn description_of(block_cells: [u32; 3], variables: Vec<Variable>) -> Description {
    assert!(!variables.is_empty(), "an output holds a variable");
    let mut description = description();
    description.mesh.block_cells = block_cells;
    description.variables = variables.into_boxed_slice();
    description
}

/// The whole text that `ndf` writes for `description`, with the moment, the table and the record
/// files of [`INDEX`].
fn written(description: &Description) -> String {
    let table = TableShape { count: 8, record_bytes: 32 };
    let (mut text, tail) = text_around_moment(description, table, 2);
    moment_write(Moment { time: 0.125, steps: 48 }, &mut text).expect("a String holds the lines");
    text.push_str(&tail);
    assert!(text.starts_with("[format]\n"), "the index starts with its format");
    text
}

/// `count` variables, `v0`, `v1` and so on.
fn variables_many(count: u32) -> Vec<Variable> {
    assert!(count > 0, "an output holds a variable");
    (0..count).map(|number| cell_f64(&format!("v{number}"))).collect()
}

/// `text` with its lines `from` replaced by `into`, and the number of the first of them.
#[track_caller]
fn edited(text: &str, from: &str, into: &str) -> (String, u32) {
    let (from_lines, into_lines) = (format!("\n{from}\n"), format!("\n{into}\n"));
    assert_eq!(text.matches(&from_lines).count(), 1, "the index holds {from:?} once");
    let before = text.split(&from_lines).next().expect("a split yields a part");
    let line = u32::try_from(before.matches('\n').count()).expect("a short text") + 2;
    (text.replacen(&from_lines, &into_lines, 1), line)
}

/// [`INDEX`] with each of `edits`, lines and what replaces them, made in turn.
#[track_caller]
fn edited_in_turn(edits: &[(&str, &str)]) -> String {
    assert!(!edits.is_empty(), "an edit changes the index");
    edits.iter().fold(INDEX.into(), |text: String, (from, into)| edited(&text, from, into).0)
}

/// The index that `text` reads as.
#[track_caller]
fn index_of(text: &str) -> Index {
    read(Source { file: "index.toml", text }).expect("the index is read")
}

/// Asserts that the reader refuses `text` for `reason`, on `line`, with exactly `problem`.
#[track_caller]
fn assert_refused(text: &str, reason: Reason, line: Option<u32>, problem: &str) {
    let refusal = read(Source { file: "index.toml", text }).expect_err("the index is refused");
    let expected = Problem { reason, line, text: problem.into() };
    assert_eq!(refusal, expected, "the refusal of the index");
}

/// Asserts that the reader refuses `text` as damaged, on `line`, with exactly `problem`.
#[track_caller]
fn assert_damaged(text: &str, line: Option<u32>, problem: &str) {
    assert_refused(text, Reason::Damaged, line, problem);
}

// Goal: `ndf` writes exactly the text of an index and reads exactly its description back, with
// bounds that differ from zero and between the axes, faces along y and z, and no
// `[problem.parameters]`, which an output without them does not write.
#[test]
fn an_index_is_written_and_read_exactly() {
    assert_eq!(written(&description()), INDEX, "the text written");
    let expected = Index {
        minor: 0,
        moment: Moment { time: 0.125, steps: 48 },
        description: description(),
        table: TableShape { count: 8, record_bytes: 32 },
        file_count: 2,
    };
    assert_eq!(index_of(INDEX), expected, "the index read");
}

// Goal: an axis's position is its place in the mesh's arrays.
#[test]
fn an_axis_has_its_place_in_the_arrays() {
    assert_eq!(Axis::AlongX.position(), 0, "x");
    assert_eq!(Axis::AlongY.position(), 1, "y");
    assert_eq!(Axis::AlongZ.position(), 2, "z");
}

// Goal: a variable is found by its name alone, and one that the output does not hold is none.
#[test]
fn a_variable_is_found_by_its_name() {
    let description = description();
    assert_eq!(description.variable("b_z"), Some(VariableNumber::new(2)), "the third variable");
    assert_eq!(description.variable("pressure"), None, "the output holds no pressure");
}

// Goal: a variable's extent is its start in the record and its count of values, also where the
// record holds a single value.
#[test]
fn a_variable_extent_is_its_start_and_its_count() {
    let single = description_of([1, 1, 1], vec![cell_f64("u")]);
    assert_eq!(single.variable_extent(VariableNumber::new(0)), (0, 1), "one value");
    let extent = description().variable_extent(VariableNumber::new(2));
    assert_eq!(extent, (4 * 3 * 2 * 4 + 4 * 4 * 2 * 8, 4 * 3 * 3), "after `density` and `b_y`");
}

// Goal: the record length of a description whose variable has more values than `u64` counts is
// a programmer error, which names the length.
#[test]
#[should_panic(expected = "a record's length fits in u64")]
fn a_record_length_of_uncountable_values_is_a_programmer_error() {
    let length = description_of([u32::MAX; 3], vec![cell_f64("u")]).record_length();
    assert_eq!(length, 0, "the length is refused before this");
}

// Goal: the same where each variable's bytes fit in `u64`, 2⁶³ of them, but not their sum.
#[test]
#[should_panic(expected = "a record's length fits in u64")]
fn a_record_length_whose_sum_overflows_is_a_programmer_error() {
    let variables = vec![cell_f64("u"), cell_f64("v")];
    let length = description_of([1 << 30, 1 << 30, 1], variables).record_length();
    assert_eq!(length, 0, "the length is refused before this");
}

// Goal: the writer takes as many variables as an output may hold, and writes the last one.
#[test]
fn the_most_variables_are_written_and_read() {
    let description = description_of([4, 3, 2], variables_many(VARIABLES_MAX));
    let text = written(&description);
    assert!(text.contains("\n[variable.v1023]\nposition = 1023\n"), "the last of 1024 variables");
    assert_eq!(index_of(&text).description, description, "every variable is read");
}

// Goal: one variable more is a programmer error of the writer.
#[test]
#[should_panic(expected = "an output holds at most 1024 variables")]
fn writing_too_many_variables_is_a_programmer_error() {
    let text = written(&description_of([4, 3, 2], variables_many(VARIABLES_MAX + 1)));
    assert!(text.is_empty(), "the variables are refused before this");
}

// Goal: a parameter of the output's kind below one of the section's own keys, which would make
// that key a value and a table at once, is a programmer error of the writer.
#[test]
#[should_panic(expected = "`time.step` is a key of its section")]
fn a_parameter_below_a_key_of_the_section_is_a_programmer_error() {
    let mut description = description();
    let parameter = Parameter { name: "time.step".into(), value: Value::Integer(1) };
    description.output.parameters = Box::new([parameter]);
    assert!(written(&description).is_empty(), "the parameter is refused before this");
}

// Goal: a parameter below another one, which would make that one a value and a table at once, is a
// programmer error of the writer.
#[test]
#[should_panic(expected = "the parameter `cast` has a value and is no table")]
fn a_parameter_below_another_is_a_programmer_error() {
    let mut description = description();
    let parameter = |name: &str| Parameter { name: name.into(), value: Value::Integer(1) };
    description.output.parameters = Box::new([parameter("cast.step"), parameter("cast")]);
    assert!(written(&description).is_empty(), "the parameters are refused before this");
}

// Goal: a single build field that the subset cannot hold is a programmer error of the writer.
#[test]
#[should_panic(expected = "the subset holds the build's strings")]
fn a_build_field_with_a_control_character_is_a_programmer_error() {
    let mut description = description();
    description.build.rustc = "rustc \x07".into();
    assert!(written(&description).is_empty(), "the field is refused before this");
}

// Goal: an index without one of the keys that the reader asks for is refused, naming the key.
// Method: each line of `INDEX` with such a key removed, but `component`, which is optional.
#[test]
fn a_missing_key_is_refused_by_its_name() {
    let mut section = "";
    let mut removed = 0;
    for (number, line_text) in INDEX.lines().enumerate() {
        if let Some(header) = line_text.strip_prefix('[') {
            section = header.strip_suffix(']').expect("a header ends with a bracket");
        }
        let Some((key, _)) = line_text.split_once(" = ") else { continue };
        if key == "component" || key == "precision" {
            continue;
        }
        let kept = INDEX.split_inclusive('\n').enumerate().filter(|&(other, _)| other != number);
        let text: String = kept.map(|(_, kept_text)| kept_text).collect();
        assert_damaged(&text, None, &format!("`{section}.{key}` is missing"));
        removed += 1;
    }
    assert_eq!(removed, 44, "every key that the reader asks for");
}

// Goal: a key whose value has the wrong type or is out of range is refused on its line, saying
// what it is and what it must be. Method: each refusal of each type that the reader asks for.
#[test]
fn a_value_of_the_wrong_type_or_range_is_refused_on_its_line() {
    let cases = [
        ("kind = \"cast\"", "kind = 7", "`output.kind` is an integer, but must be a string"),
        ("steps = 48", "steps = 4.8e1", "`output.steps` is a float, but must be an integer"),
        (
            "steps = 48",
            "steps = -1",
            "`output.steps` is an integer, but must be an integer that is not negative",
        ),
        (
            "levels = 1",
            "levels = 4294967296",
            "`mesh.levels` is an integer, but must be an integer that fits in 32 bits",
        ),
        (
            "levels = 1",
            "levels = 0",
            "`mesh.levels` is an integer, but must be a count of at least 1",
        ),
        ("upper.x = 1.5e0", "upper.x = 2", "`mesh.upper.x` is an integer, but must be a float"),
        (
            "upper.x = 1.5e0",
            "upper.x = inf",
            "`mesh.upper.x` is a float, but must be a finite float",
        ),
        (
            "time = 1.25e-1",
            "time = -1e0",
            "`output.time` is a float, but must be a float that is not negative",
        ),
    ];
    for (from, into, problem) in cases {
        let (text, line) = edited(INDEX, from, into);
        assert_damaged(&text, Some(line), problem);
    }
}

// Goal: a value that this build does not know, or a size beyond the format's bounds, is refused
// on its line, and so is a line that the subset does not read.
#[test]
fn an_unknown_value_or_size_is_refused_on_its_line() {
    let cases = [
        (
            "name = \"ndf\"",
            "name = \"hdf\"",
            "`format.name` is \"hdf\", not \"ndf\": the file is not an ndf index",
        ),
        (
            "coordinates = \"cartesian\"",
            "coordinates = \"polar\"",
            "`mesh.coordinates` is \"polar\", which this build does not know",
        ),
        (
            "centring = \"cell\"",
            "centring = \"corner\"",
            "`variable.density.centring` is \"corner\", which this build does not know",
        ),
        (
            "type = \"f32\"",
            "type = \"f16\"",
            "`variable.density.type` is \"f16\", which this build does not know",
        ),
        (
            "component = \"z\"",
            "component = \"w\"",
            "`variable.b_z.component` is \"w\", which this build does not know",
        ),
        (
            "record_bytes = 32",
            "record_bytes = 31",
            "`blocks.record_bytes` is 31, fewer than the 32 of version 1.0",
        ),
        ("count = 2", "count = 100001", "`files.count` is 100001, more than 100000"),
        ("tree = \"dirty\"", "tree = maybe", "`maybe` is not a value nami reads"),
    ];
    for (from, into, problem) in cases {
        let (text, line) = edited(INDEX, from, into);
        assert_damaged(&text, Some(line), problem);
    }
    let (text, _) = edited(INDEX, "count = 2", "count = 100000");
    assert_eq!(index_of(&text).file_count, 100_000, "the most record files");
}

// Goal: another major version and a required feature are refused as such, on their lines, so
// that the reader's error can say to read it with a build that reads it.
#[test]
fn another_version_and_a_required_feature_are_refused_as_such() {
    let (other_major, major_line) = edited(INDEX, "major = 1", "major = 2");
    let version = "the output is of ndf major version 2, and this build reads major version 1 only";
    assert_refused(&other_major, Reason::Version, Some(major_line), version);
    let section = "[requires]\nrefinement = true\n\n[files]";
    let (requiring, section_line) = edited(INDEX, "[files]", section);
    let feature = "the output requires the feature `refinement`, which this build does not know";
    assert_refused(&requiring, Reason::Feature, Some(section_line + 1), feature);
}

// Goal: blocks whose cells make a count overflow `u64` are refused on the line of the first
// count of `block_cells`, whether a variable's values or the record's bytes overflow.
#[test]
fn uncountable_block_cells_are_refused_on_their_line() {
    let cases = [
        (
            "block_cells.x = 4294967295\nblock_cells.y = 4294967295\nblock_cells.z = 4294967295",
            "`mesh.block_cells` gives each block 4294967295 × 4294967295 × 4294967295 cells: its \
             values of `density` are more than a 64-bit count holds",
        ),
        (
            "block_cells.x = 4294967295\nblock_cells.y = 1073741824\nblock_cells.z = 1",
            "`mesh.block_cells` gives each block 4294967295 × 1073741824 × 1 cells: the bytes of \
             its record are more than a 64-bit count holds",
        ),
    ];
    for (cells, problem) in cases {
        let (text, line) = edited(INDEX, BLOCK_CELLS, cells);
        assert_damaged(&text, Some(line), problem);
    }
}

// Goal: the bytes of all records may be as many as `u64` counts, and no more. Method: records of
// 2⁶² bytes, of which three fit and four do not.
#[test]
fn as_many_records_as_a_64_bit_count_holds_are_read() {
    let variable = "[variable.u]\nposition = 0\ncentring = \"cell\"\ntype = \"f64\"";
    let cells = "block_cells.x = 1073741824\nblock_cells.y = 536870912\nblock_cells.z = 1";
    let text = edited_in_turn(&[(VARIABLES, variable), (BLOCK_CELLS, cells)]);
    let (three, _) = edited(&text, "count = 8", "count = 3");
    let index = index_of(&three);
    assert_eq!(index.table.count, 3, "three records are read");
    assert_eq!(index.description.record_length(), 1 << 62, "the bytes of a record");
    let (four, line) = edited(&text, "count = 8", "count = 4");
    let problem = "`blocks.count` is 4, of records of 4611686018427387904 bytes: their bytes in \
                   all are more than a 64-bit count holds";
    assert_damaged(&four, Some(line), problem);
}

// Goal: an index names from 1 to 1024 variables, and none or one more is refused with the count.
#[test]
fn no_variable_and_too_many_are_refused() {
    let (none, _) = edited(INDEX, VARIABLES, "");
    assert_damaged(&none, None, "the index names 0 variables, not 1 to 1024");
    let section = |number: u32| {
        format!("[variable.v{number}]\nposition = {number}\ncentring = \"cell\"\ntype = \"f64\"")
    };
    let sections: Vec<String> = (0..=VARIABLES_MAX).map(section).collect();
    let (many, _) = edited(INDEX, VARIABLES, &sections.join("\n"));
    assert_damaged(&many, None, "the index names 1025 variables, not 1 to 1024");
}

// Goal: variables are read in the order of their positions, not of their sections, and positions
// that are not 0, 1, 2 and so on are refused on the line of the first wrong one.
#[test]
fn variables_are_read_in_the_order_of_their_positions() {
    let swapped = edited_in_turn(&[
        ("position = 0", "position = 9"),
        ("position = 2", "position = 0"),
        ("position = 9", "position = 2"),
    ]);
    let read_back = index_of(&swapped).description;
    let names: Vec<&str> = read_back.variables.iter().map(|variable| &*variable.name).collect();
    assert_eq!(names, ["b_z", "b_y", "density"], "the order of the positions");
    let (text, line) = edited(INDEX, "position = 2", "position = 7");
    let problem = "the variables' positions are not 0 to 2, each once: `b_z` has 7";
    assert_damaged(&text, Some(line), problem);
}
