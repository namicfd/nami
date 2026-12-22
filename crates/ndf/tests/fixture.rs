//! The committed `.ndf` fixture, `tests/fixtures/000000.ndf/`, which the code owner owns
//! (ADR-20261217-0003, Enforcement): `ndf` must still write it byte for byte, so that a change
//! to the bytes it writes shows as a change to the fixture, which the code owner approves. A
//! reader outside nami, such as the numpy reader once it exists in `tools/`, tests against it.
//!
//! The fixture shows what a reader must handle:
//!
//! - four blocks of a 2 × 2 root grid, whose keys set the x and the y bit;
//! - three record files, the first holding two blocks, so that a record starts past offset 0;
//! - a face-centred variable, and an `f32` variable beside the `f64` ones;
//! - a parameter of the output's kind;
//! - an unknown key and an unknown section in the index, which the test adds to what `ndf` writes,
//!   since `ndf` writes neither.
//!
//! Its `[build]` fields are fixed values, so that the fixture does not change with every commit.
//!
//! When the bytes change on purpose, the test fails, leaves what it wrote in its scratch
//! directory below TMPDIR and names it: copy those files over the fixture's, and the pull
//! request waits for the code owner. Under `bazel test`, TMPDIR is inside the test's sandbox,
//! which goes when the test ends: to keep the files, run the test binary itself with a TMPDIR of
//! your own, `TMPDIR=<directory> bazel run //crates/ndf:fixture_test_bin`.

use std::path::{Path, PathBuf};
use std::{env, fs, process};

use ndf::blocks::{BlockNumber, Key};
use ndf::index::{
    Axis, BuildFields, Centring, Coordinates, Description, Mesh, Moment, OutputSection, Parameter,
    ProblemSection, ValueType, Variable, VariableNumber,
};
use ndf::read::{Output, Stored};
use ndf::toml::Value;
use ndf::write::{Layout, Values, Writer};

/// The fixture's files.
const FIXTURE: [&str; 6] =
    ["index.toml", "configuration.toml", "blocks", "data-000", "data-001", "data-002"];

/// The fixture's directory, as cargo runs the test: in the package's directory.
const FIXTURE_CARGO: &str = "tests/fixtures/000000.ndf";

/// The fixture's directory, as Bazel runs the test: in the root of its runfiles, where the
/// package's `data` lies at its path in the tree.
const FIXTURE_BAZEL: &str = "crates/ndf/tests/fixtures/000000.ndf";

/// The configuration that the fixture records.
const CONFIGURATION: &str = "[advection]\nspeed = 1.0\n\n[mesh]\ncells_x = 4\n";

/// The unknown key that the test adds to `[mesh]`.
const UNKNOWN_KEY: &str = "refinement_ratio = 2\n";

/// The unknown section that the test adds at the end of the index.
const UNKNOWN_SECTION: &str = "\n[units]\nlength = \"m\"\n";

/// The fixture's output: a 2 × 2 grid of root blocks of 2 × 2 × 1 cells each, with a
/// cell-centred `f64` variable, a face-centred one along x and an `f32` one.
fn description() -> Description {
    let variable = |name: &str, centring, value_type, component| Variable {
        name: name.into(),
        centring,
        value_type,
        component,
    };
    let variables = [
        variable("u", Centring::Centre, ValueType::F64, None),
        variable("b_x", Centring::Face(Axis::AlongX), ValueType::F64, Some(Axis::AlongX)),
        variable("density", Centring::Centre, ValueType::F32, None),
    ];
    let description = Description {
        output: OutputSection {
            name: "sample".into(),
            kind: "fixture".into(),
            parameters: Box::new([Parameter {
                name: "purpose".into(),
                value: Value::Text("the reader tests of ndf".into()),
            }]),
        },
        problem: ProblemSection {
            name: "advection".into(),
            system: "advection".into(),
            parameters: Box::new([
                Parameter { name: "advection.speed".into(), value: Value::Float(1.0) },
                Parameter { name: "advection.pulse_start".into(), value: Value::Float(0.25) },
            ]),
        },
        mesh: Mesh {
            coordinates: Coordinates::Cartesian,
            lower: [0.0, 0.0, 0.0],
            upper: [1.0, 1.0, 0.25],
            cells: [4, 4, 1],
            block_cells: [2, 2, 1],
            levels: 1,
        },
        variables: Box::new(variables),
        build: build(),
    };
    assert_eq!(description.record_length(), 4 * 8 + 6 * 8 + 4 * 4, "a small record");
    let face = description.variable("b_x");
    assert_eq!(face, Some(VariableNumber::new(1)), "the face-centred variable is the second");
    description
}

/// The fixture's build fields: fixed values, not this build's.
fn build() -> BuildFields {
    let build = BuildFields {
        results_version: 1,
        commit: "0000000000000000000000000000000000000000".into(),
        tree: "clean".into(),
        rustc: "rustc 0.0.0 (fixed for the fixture)".into(),
        cargo_lock: "0000000000000000".into(),
        target: "x86_64-unknown-linux-gnu".into(),
        cpu_flags: "+sse2".into(),
        combination: "Advection, DonorCell, LocalLaxFriedrichs, ForwardEuler".into(),
        different_build: "".into(),
    };
    assert!(build.different_build.is_empty(), "no restart let a field differ");
    assert_eq!(build.results_version, 1, "the first results");
    build
}

/// The values of `variable` of `block`: small numbers that a reader can check by hand, the
/// block's number in the hundreds and the variable's in the tens, then the value's place.
fn values(description: &Description, block: BlockNumber, variable: VariableNumber) -> Stored {
    let (block_number, variable_number) = (block.value(), variable.value());
    let position = usize::try_from(variable_number).expect("a u32 fits in usize");
    let declared = description.variables.get(position).expect("the fixture's variable");
    let count = u32::try_from(description.mesh.values(declared.centring)).expect("few values");
    assert!(count >= 4, "a block holds four cells");
    let base = f64::from(block_number) * 100.0 + f64::from(variable_number) * 10.0;
    let values = (0..count).map(|place| base + f64::from(place) * 0.5);
    let stored = match declared.value_type {
        ValueType::F64 => Stored::F64(values.collect()),
        ValueType::F32 => {
            let narrow = (0..count).map(|place| {
                let whole = u16::try_from(block_number * 100 + variable_number * 10 + place)
                    .expect("small");
                f32::from(whole) + 0.25
            });
            Stored::F32(narrow.collect())
        }
    };
    assert_eq!(stored.count(), u64::from(count), "the variable's values");
    stored
}

/// Writes the fixture's output time into the output directory `directory`, adds the unknown
/// key and section to its index, and returns its path.
fn write(directory: &Path) -> PathBuf {
    let description = description();
    let corners = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0]];
    let keys = corners.map(|corner| Key::new(0, corner));
    assert!(keys.is_sorted(), "the corners are listed in the tree's order");
    let layout = Layout { keys: &keys, file_count: 3 };
    let mut writer = Writer::new(directory, &description, layout, CONFIGURATION);
    let output = writer.begin(0, Moment { time: 0.5, steps: 7 }).expect("the fixture begins");
    for block in 0..4 {
        for variable in 0..3 {
            let place = (BlockNumber::new(block), VariableNumber::new(variable));
            let stored = values(&description, place.0, place.1);
            let given = match &stored {
                Stored::F64(values) => Values::F64(values),
                Stored::F32(values) => Values::F32(values),
            };
            output.write(place.0, place.1, given).expect("the fixture's values are written");
        }
    }
    output.finish().expect("the fixture is finished");
    let path = directory.join("000000.ndf");
    assert!(path.is_dir(), "the output time is in place: {}", path.display());
    let index = path.join("index.toml");
    let text = fs::read_to_string(&index).expect("the index can be read");
    assert_eq!(text.matches("[mesh]\n").count(), 1, "one `[mesh]`");
    let edited = text.replacen("[mesh]\n", &format!("[mesh]\n{UNKNOWN_KEY}"), 1);
    fs::write(&index, format!("{edited}{UNKNOWN_SECTION}")).expect("the index can be written");
    path
}

/// The committed fixture's directory. Bazel runs a test in the root of its runfiles and sets
/// `TEST_SRCDIR` in every test; cargo runs it in the package's directory and does not.
fn fixture_directory() -> PathBuf {
    let bazel = env::var_os("TEST_SRCDIR").is_some();
    let directory = PathBuf::from(if bazel { FIXTURE_BAZEL } else { FIXTURE_CARGO });
    let shown = directory.display();
    assert!(directory.is_dir(), "the committed fixture lies at {shown} as the test runs");
    let complete = FIXTURE.iter().all(|name| directory.join(name).is_file());
    assert!(complete, "every file of the fixture is at {shown}: the package's data lists it");
    directory
}

// Goal: `ndf` writes the committed fixture byte for byte, every file of it and no other, and
// reads it back despite its unknown key and section. A change to the index's text, the block
// table or a record's layout fails here, and so needs the code owner's approval of the new
// fixture.
#[test]
fn the_committed_fixture_is_what_ndf_writes() {
    let scratch = env::temp_dir().join(format!("nami-ndf-fixture-{}", process::id()));
    if scratch.exists() {
        fs::remove_dir_all(&scratch).expect("an old scratch directory can be removed");
    }
    fs::create_dir_all(&scratch).expect("the scratch directory can be created");
    let path = write(&scratch.join("sample"));
    let mut written: Vec<String> = fs::read_dir(&path)
        .expect("the output time can be listed")
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("UTF-8"))
        .collect();
    written.sort_unstable();
    let mut committed = FIXTURE;
    committed.sort_unstable();
    assert_eq!(written, committed, "ndf writes the fixture's files and no other");
    let fixture = fixture_directory();
    for name in FIXTURE {
        let bytes = fs::read(fixture.join(name)).expect("the committed fixture can be read");
        let new = fs::read(path.join(name)).expect("a written file can be read");
        let shorter = new.len().min(bytes.len());
        let longer = (new.len() != bytes.len()).then_some(shorter);
        let first = new.iter().zip(&bytes).position(|(left, right)| left != right).or(longer);
        assert_eq!(
            first,
            None,
            "ndf no longer writes the fixture's {name}: the first differing byte is given, of {} \
             bytes against {}. If the change is meant, copy {} over \
             crates/ndf/tests/fixtures/000000.ndf/ and ask the code owner to approve it. Under \
             `bazel test` that directory goes with the test's sandbox: run `TMPDIR=<directory> \
             bazel run //crates/ndf:fixture_test_bin` to keep it",
            new.len(),
            bytes.len(),
            path.display()
        );
    }
    let output = Output::open(&path).expect("the fixture reads");
    assert_eq!(output.index.description, description(), "the unknown key and section are ignored");
    let read = output.values(BlockNumber::new(1), VariableNumber::new(2)).expect("a read");
    let expected = values(&description(), BlockNumber::new(1), VariableNumber::new(2));
    assert_eq!(read, expected, "the f32 variable of the second block");
    fs::remove_dir_all(&scratch).expect("the scratch directory can be removed");
}
