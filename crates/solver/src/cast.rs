//! The output kind `cast`: chosen variables of the state, each cast to `f32` or `f64`
//! (ADR-20261217-0001, point 1; ADR-20261222-2149).
//!
//! It costs less than a checkpoint, so a run can write it more often. Besides its interval, its
//! table holds:
//!
//! - `variables`: the variables of the state to write, by name, separated by commas, as in
//!   `"density, energy"`. The subset of TOML has no arrays. A record holds them in this order.
//! - `precision`: `"f32"` or `"f64"`, the type that every one of them is stored in.
//!
//! The index records the kind and `precision`, for a person who reads it. A program reads each
//! variable's own `type`, as `ndf::read` does.
//!
//! **The cast** rounds to nearest, ties to even, as IEEE 754 defines it, and this module adds no
//! flush and no floor to that. A value of magnitude at most 2⁻¹⁵⁰, half of `f32`'s smallest
//! subnormal, becomes a zero of its sign, and a larger one below 2⁻¹²⁶ the nearest multiple
//! of 2⁻¹⁴⁹, with part of its precision: a subnormal, or 2⁻¹²⁶ itself from just below it. A value
//! of magnitude above `f32::MAX` is refused with an error that names the variable, the cell and the
//! fix, also one just above it that would round to `f32::MAX`: storing that would be a clamp. In
//! `f64` every value is stored bit for bit.

use base::index::CellCount;
use ndf::blocks::BlockNumber;
use ndf::index::{Centring, Parameter, ValueType, Variable, VariableNumber};
use ndf::toml::Value;

use crate::config::{Declaration, KIND_CAST, OutputKey, OutputValue, alternatives, echo};
use crate::output::{FieldOutput, Fields, Request, Slot, StateLayout, ValuesMut};

/// The key of the variables that a cast writes.
const VARIABLES: &str = "variables";

/// The key of the type that a cast stores its variables in.
const PRECISION: &str = "precision";

/// The kind `cast` and its keys, as the configuration spells them.
pub const DECLARATION: Declaration = Declaration {
    name: KIND_CAST,
    keys: &[
        OutputKey {
            name: VARIABLES,
            value: OutputValue::Text,
            meaning: "the variables to write, separated by commas",
        },
        OutputKey {
            name: PRECISION,
            value: OutputValue::Text,
            meaning: "the type to store them in, \"f32\" or \"f64\"",
        },
    ],
};

/// The types that a cast may store its variables in.
const PRECISIONS: [ValueType; 2] = [ValueType::F32, ValueType::F64];

/// One output of kind `cast`.
#[derive(Clone, Debug)]
pub struct Cast {
    /// The output's name, which a refusal names.
    output: Box<str>,
    /// The state's variables that it writes, in the order of its record.
    sources: Box<[Source]>,
    /// A block's interior cells along x, y and z.
    block_cells: [u32; 3],
    /// One variable's interior cells of one block, gathered before they are cast to `f32`: none
    /// for a cast to `f64`, which gathers them in the caller's buffer.
    cells: Box<[f64]>,
}

/// A variable of the state that a cast writes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    /// Its number in the state.
    number: VariableNumber,
    /// Its name.
    name: Box<str>,
}

impl FieldOutput for Cast {
    /// Reads `variables` and `precision`.
    fn init(request: Request<'_>) -> Result<(Self, Fields), String> {
        let Request { output, state, .. } = request;
        let reduction = request.reduction();
        assert_eq!(reduction.declaration, DECLARATION, "`{output}` is a cast");
        let value_type = precision_read(output, reduction.text(PRECISION))?;
        let sources = sources_read(output, reduction.text(VARIABLES), state)?;
        let stored = |source: &Source| {
            let mut named = state.variables.iter().filter(|variable| variable.name == source.name);
            let variable = named.next().expect("the source is a variable of the state");
            assert_eq!(variable.centring, Centring::Centre, "the state is cell-centred");
            assert_eq!(variable.value_type, ValueType::F64, "the state is held in f64");
            Variable { value_type, ..variable.clone() }
        };
        let fields = Fields {
            parameters: Box::new([Parameter {
                name: PRECISION.into(),
                value: Value::Text(value_type.name().into()),
            }]),
            variables: sources.iter().map(stored).collect(),
        };
        let gathered = match value_type {
            ValueType::F32 => state.values_largest().to_usize(),
            ValueType::F64 => 0,
        };
        let cells = vec![f64::NAN; gathered].into_boxed_slice();
        let block_cells = state.mesh.block_cells;
        Ok((Self { output: output.into(), sources, block_cells, cells }, fields))
    }

    /// Gathers the variable's interior cells and casts them.
    fn fill<Gather>(&mut self, slot: Slot<'_>, gather: &Gather) -> Result<(), String>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
    {
        let Slot { block, variable, values } = slot;
        let Self { output, sources, block_cells, cells } = self;
        let position = usize::try_from(variable.value()).expect("a u32 fits in usize");
        let source = sources.get(position).expect("the variable is one of the cast's");
        let interior = CellCount::new(block_cells.iter().product());
        assert_eq!(values.count(), interior, "a value to fill per interior cell");
        assert!(interior.value() > 0, "a block has interior cells");
        let singles = match values {
            ValuesMut::F64(doubles) => {
                gather(block, source.number, doubles);
                return Ok(());
            }
            ValuesMut::F32(singles) => singles,
        };
        assert_eq!(singles.len(), cells.len(), "each cell has a value to fill");
        gather(block, source.number, cells);
        for (cell, (single, &value)) in (0_u32..).zip(singles.iter_mut().zip(&*cells)) {
            let Some(rounded) = single_of(value) else {
                let [along_x, along_y, along_z] = cell_position(cell, *block_cells);
                let left_out = left_out_fix(output, sources, &source.name);
                return Err(format!(
                    "the variable `{}` is {value:e} at cell ({along_x}, {along_y}, {along_z}) of \
                     block {}, beyond the largest f32, {:e}, so the output `{output}` cannot hold \
                     it; set output.{output}.{PRECISION} = \"f64\"{left_out}, in the \
                     configuration or with --set on a restart",
                    source.name,
                    block.value(),
                    f32::MAX,
                ));
            };
            *single = rounded;
        }
        Ok(())
    }
}

/// The second fix of a refused value of the variable `name`, for the end of the first: to leave the
/// variable out of the list of the output `output`. Empty when `sources` has no other variable,
/// since a cast of none is refused.
fn left_out_fix(output: &str, sources: &[Source], name: &str) -> String {
    assert!(!output.is_empty(), "an output has a name");
    assert!(sources.iter().any(|source| &*source.name == name), "the cast lists `{name}`");
    if sources.len() == 1 {
        return String::new();
    }
    format!(", or leave `{name}` out of output.{output}.{VARIABLES}")
}

/// The type that `text`, the value of `precision` of the output `output`, names.
fn precision_read(output: &str, text: &str) -> Result<ValueType, String> {
    assert!(!output.is_empty(), "an output has a name");
    let names = PRECISIONS.map(ValueType::name);
    let found = PRECISIONS.into_iter().find(|value_type| value_type.name() == text);
    assert_eq!(found.is_some(), names.contains(&text), "each type is found by its name");
    found.ok_or_else(|| {
        format!(
            "output.{output}.{PRECISION} = {text:?} is not a type of a cast; set it to {}",
            alternatives(&names)
        )
    })
}

/// The variables of `state` that `text`, the value of `variables` of the output `output`, lists,
/// in its order.
fn sources_read(output: &str, text: &str, state: &StateLayout) -> Result<Box<[Source]>, String> {
    assert!(!state.variables.is_empty(), "an equation system has a variable");
    let key = format!("output.{output}.{VARIABLES}");
    let known: Vec<&str> = state.variables.iter().map(|variable| &*variable.name).collect();
    let mut sources: Vec<Source> = Vec::new();
    for name in text.split(',').map(str::trim) {
        let mut numbered = (0_u32..).zip(&known);
        let Some((number, _)) = numbered.find(|(_, other)| **other == name) else {
            return Err(format!(
                "{key} = {text:?} lists `{}`, which is not a variable of the state; list one or \
                 more of `{}`, separated by commas",
                echo(name),
                known.join("`, `")
            ));
        };
        if sources.iter().any(|source| &*source.name == name) {
            return Err(format!("{key} = {text:?} lists `{name}` twice; list it once"));
        }
        sources.push(Source { number: VariableNumber::new(number), name: name.into() });
    }
    assert!(!sources.is_empty(), "a text has a first part");
    assert!(sources.len() <= known.len(), "each variable is listed once");
    Ok(sources.into_boxed_slice())
}

/// The position along x, y and z of the interior cell numbered `cell`, x fastest, of a block of
/// `block_cells` interior cells.
fn cell_position(cell: u32, block_cells: [u32; 3]) -> [u32; 3] {
    let [cells_x, cells_y, cells_z] = block_cells;
    let row = cell.div_euclid(cells_x);
    let position = [cell.rem_euclid(cells_x), row.rem_euclid(cells_y), row.div_euclid(cells_y)];
    let [along_x, along_y, along_z] = position;
    assert!(along_z < cells_z, "the cell is in the block: {cell}");
    assert_eq!((along_z * cells_y + along_y) * cells_x + along_x, cell, "x runs fastest");
    position
}

/// `value` rounded to the nearest `f32`, or `None` when its magnitude is beyond `f32::MAX`.
fn single_of(value: f64) -> Option<f32> {
    assert!(value.is_finite(), "the state is finite: {value} is a bug (ADR-0005)");
    if value.abs() > f64::from(f32::MAX) {
        return None;
    }
    let single = single_nearest(value);
    assert!(single.is_finite(), "a value within the range of f32 rounds to a finite one: {value}");
    Some(single)
}

/// `value` rounded to the nearest `f32`, ties to even, as IEEE 754 defines the conversion.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "`as` is Rust's only conversion from f64 to f32, and the rounding is the purpose of \
              the output kind `cast` (ADR-20261217-0001, point 1)"
)]
fn single_nearest(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::{env, fs, process};

    use ndf::blocks::{BlockNumber, Key as BlockKey};
    use ndf::index::{Moment, ProblemSection, ValueType, VariableNumber};
    use ndf::read::{Output as Opened, Stored};

    use super::{Cast, cell_position, precision_read, single_of, sources_read};
    use crate::build_fields::BuildFields;
    use crate::cli::KEY_OUTPUTS;
    use crate::config::{Config, Input, Key, OutputTable};
    use crate::output::{
        Contents, FieldOutput as _, FieldWriter, Provenance, Request, Slot, StateLayout, ValuesMut,
        initialise, unit_mesh, variables,
    };

    // `assert_no_allocations` sees allocations through the counting allocator that the crate
    // root declares for the whole test binary.

    /// A state with three variables.
    fn state() -> StateLayout {
        let state = StateLayout {
            mesh: unit_mesh([4, 3, 2]),
            variables: variables(&["density", "momentum_x", "energy"]),
        };
        assert_eq!(state.variables.len(), 3, "three variables");
        assert_eq!(state.values_largest().value(), 24, "one value per cell");
        state
    }

    // Goal: the cast rounds to nearest with ties to even, keeps the sign of a zero, and refuses
    // exactly the magnitudes above `f32::MAX`. Method: values on both sides of the midpoint
    // between 1 and the next `f32`, 1 + 2⁻²³, and the midpoint itself, whose neighbour with an
    // even last bit is 1; and `f32::MAX` with the `f64` after it, which rounds to it.
    #[test]
    fn the_cast_rounds_to_nearest_and_refuses_what_is_beyond_the_range() {
        let bits = |value: f64| single_of(value).map(f32::to_bits);
        let midpoint = 1.0 + f64::from(f32::EPSILON) / 2.0;
        let after = 1.0_f32.next_up();
        assert_eq!(bits(midpoint), Some(1.0_f32.to_bits()), "a tie goes to the even neighbour");
        assert_eq!(bits(midpoint.next_down()), Some(1.0_f32.to_bits()), "below it, down");
        assert_eq!(bits(midpoint.next_up()), Some(after.to_bits()), "above it, up");
        assert_eq!(bits(-0.0), Some((-0.0_f32).to_bits()), "a zero keeps its sign");
        let largest = f64::from(f32::MAX);
        for sign in [1.0_f32, -1.0] {
            let signed = f64::from(sign);
            assert_eq!(bits(signed * largest), Some((sign * f32::MAX).to_bits()), "{sign}: MAX");
            assert_eq!(bits(signed * largest.next_up()), None, "{sign}: above it, refused");
            assert_eq!(bits(signed * f64::MAX), None, "{sign}: far beyond");
        }
    }

    // Goal: a tie goes to the even neighbour also when that is the one further from zero, which
    // rounding half toward zero would miss. Method: 1 + 3·2⁻²⁴ is the midpoint between the `f32`s
    // 1 + 2⁻²³, whose last bit is odd, and 1 + 2⁻²², whose last bit is even.
    #[test]
    fn a_tie_goes_to_the_even_neighbour_away_from_zero() {
        let odd = 1.0_f32.next_up();
        let even = odd.next_up();
        assert!(even.to_bits().is_multiple_of(2), "the further neighbour is the even one");
        let midpoint = f64::midpoint(f64::from(odd), f64::from(even));
        for sign in [1.0_f32, -1.0] {
            let rounded = single_of(f64::from(sign) * midpoint).map(f32::to_bits);
            assert_eq!(rounded, Some((sign * even).to_bits()), "{sign}: the tie goes to even");
        }
    }

    // Goal: a value that is not finite is a bug of the solver, not a value to refuse (ADR-0005).
    #[test]
    #[should_panic(expected = "the state is finite")]
    fn a_nan_in_the_state_is_a_bug() {
        assert_eq!(single_of(f64::NAN), None, "not reached: the assertion fires first");
    }

    // Goal: the variables are listed by name, in any order and with blanks around the commas, and
    // numbered as in the state; a name that the state lacks, an empty one included, and one listed
    // twice are refused with the key, the name and the fix.
    #[test]
    fn the_variables_are_a_list_of_names_of_the_state() {
        let read = |text: &str| {
            sources_read("small", text, &state()).map(|sources| {
                let pairs = sources.iter().map(|source| (source.number.value(), &*source.name));
                pairs.map(|(number, name)| format!("{number} {name}")).collect::<Vec<_>>()
            })
        };
        assert_eq!(read("energy"), Ok(vec!["2 energy".to_owned()]), "one name");
        let two = vec!["2 energy".to_owned(), "0 density".to_owned()];
        assert_eq!(read(" energy ,density"), Ok(two), "in the order listed");
        for (text, name) in [("pressure", "pressure"), ("density,", ""), ("", "")] {
            let expected = format!(
                "output.small.variables = {text:?} lists `{name}`, which is not a variable of the \
                 state; list one or more of `density`, `momentum_x`, `energy`, separated by commas"
            );
            assert_eq!(read(text), Err(expected), "{text:?}");
        }
        let twice = "output.small.variables = \"energy,energy\" lists `energy` twice; list it once";
        assert_eq!(read("energy,energy"), Err(twice.to_owned()), "a name listed twice");
    }

    // Goal: a precision is `f32` or `f64`, and any other text is refused with both.
    #[test]
    fn a_precision_is_a_type_of_the_container() {
        for name in ["f32", "f64"] {
            let read = precision_read("small", name).map(ValueType::name);
            assert_eq!(read, Ok(name), "the type of that name");
        }
        let refused = "output.small.precision = \"f16\" is not a type of a cast; set it to \"f32\" \
                       or \"f64\"";
        assert_eq!(precision_read("small", "f16"), Err(refused.to_owned()), "another type");
    }

    /// The directory of an output of one test, in the temporary directory.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        /// Removes the directory with the output times in it.
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    // Goal: a cast written after init allocates nothing (ADR-0003), and stores the variables that
    // it lists and no other, in its order and not the state's, in both precisions. Method: two
    // variables of three, in the opposite order, are written under the allocation guard and read
    // back.
    #[test]
    fn writing_a_cast_after_init_does_not_allocate() {
        let (_singles_directory, singles) = written("f32");
        for (position, value) in [(0, 2.1_f32), (1, 0.1)] {
            let stored = singles.values(BlockNumber::new(0), VariableNumber::new(position));
            let Ok(Stored::F32(cells)) = stored else { panic!("the variable is in f32") };
            assert_eq!(cells.len(), 24, "a value per cell");
            let same = cells.iter().all(|cell| cell.to_bits() == value.to_bits());
            assert!(same, "variable {position} is {value}: {cells:?}");
        }
        let (_doubles_directory, doubles) = written("f64");
        for (position, value) in [(0, 2.1_f64), (1, 0.1)] {
            let stored = doubles.values(BlockNumber::new(0), VariableNumber::new(position));
            let Ok(Stored::F64(cells)) = stored else { panic!("the variable is in f64") };
            assert_eq!(cells.len(), 24, "a value per cell");
            let same = cells.iter().all(|cell| cell.to_bits() == value.to_bits());
            assert!(same, "variable {position} is {value}: {cells:?}");
        }
    }

    /// A cast to `precision` of the last and the first variable of [`state`], in that order,
    /// written under the allocation guard and read back, with the directory that holds it. Each
    /// cell of a variable holds its number in the state plus 0.1.
    fn written(precision: &str) -> (Scratch, Opened) {
        const SCHEMA: &[Key] = &[KEY_OUTPUTS];
        assert!(precision.starts_with('f'), "a precision is a float type: {precision}");
        let text = format!(
            "[output.small]\nkind = \"cast\"\ntime_interval = 0.5\n\
             variables = \"energy, density\"\nprecision = \"{precision}\"\n"
        );
        let input = Input { file: "cast.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, SCHEMA).expect("the output parses");
        let [OutputTable { name, kind }] = config.outputs() else { panic!("one output") };
        let layout = state();
        let request = Request { output: name, kind, config: &config, state: &layout };
        let initialised = initialise::<Cast>(request).expect("the state has the variables");
        let contents = Contents {
            output: name,
            initialised,
            problem: ProblemSection {
                name: "test".into(),
                system: "test".into(),
                parameters: Box::default(),
            },
            mesh: layout.mesh.clone(),
            provenance: Provenance {
                build: &BuildFields::current(),
                combination: "Combination",
                different_build: "",
            },
        };
        let directory = format!("nami-cast-{}-{precision}", process::id());
        let scratch = Scratch(env::temp_dir().join(directory));
        let keys = [BlockKey::new(0, [0; 3])];
        let mut writer = FieldWriter::new(&scratch.0, contents, &keys, &config.to_toml());
        let moment = Moment { time: 0.5, steps: 3 };
        alloc_guard::assert_no_allocations(|| {
            let gather = |_: BlockNumber, variable: VariableNumber, cells: &mut [f64]| {
                cells.fill(f64::from(variable.value()) + 0.1);
            };
            writer.write(0, moment, gather).expect("the temporary directory is writable");
        });
        let read = Opened::open(&scratch.0.join("000000.ndf")).expect("the cast reads back");
        let names: Vec<_> =
            read.index.description.variables.iter().map(|variable| &*variable.name).collect();
        assert_eq!(names, ["energy", "density"], "the order of the list");
        (scratch, read)
    }

    // Goal: the refusal of a value offers to leave its variable out of the list only when the cast
    // has another one, since a cast of no variable is refused.
    #[test]
    fn a_refusal_offers_to_leave_a_variable_out_only_beside_another() {
        for (list, offered) in [("energy", false), ("energy, density", true)] {
            let sources = sources_read("small", list, &state()).expect("the variables exist");
            let cells = vec![0.0; 24].into_boxed_slice();
            let mut cast = Cast { output: "small".into(), sources, block_cells: [4, 3, 2], cells };
            let mut singles = [0.0_f32; 24];
            let values = ValuesMut::F32(&mut singles);
            let (block, variable) = (BlockNumber::new(0), VariableNumber::new(0));
            let gather = |_: BlockNumber, _: VariableNumber, state: &mut [f64]| state.fill(1.0e39);
            let filled = cast.fill(Slot { block, variable, values }, &gather);
            let refusal = filled.expect_err("the value is beyond the range");
            assert!(refusal.contains("set output.small.precision = \"f64\""), "{refusal}");
            let offer = ", or leave `energy` out of output.small.variables, in the configuration";
            assert_eq!(refusal.contains(offer), offered, "{list}: {refusal}");
        }
        assert!(sources_read("small", "", &state()).is_err(), "an empty list is refused");
    }

    // Goal: a cell's position follows from its number, with x fastest, then y, then z.
    #[test]
    fn a_cell_is_placed_with_x_fastest() {
        let cells = [4, 3, 2];
        assert_eq!(cell_position(0, cells), [0, 0, 0], "the first");
        assert_eq!(cell_position(3, cells), [3, 0, 0], "the end of the first row");
        assert_eq!(cell_position(4, cells), [0, 1, 0], "the second row");
        assert_eq!(cell_position(12, cells), [0, 0, 1], "the second layer");
        assert_eq!(cell_position(23, cells), [3, 2, 1], "the last");
    }

    // Goal: a cast to `f32` holds a buffer for the interior cells of one variable, and a cast to
    // `f64` none, since it gathers in the caller's; a precision of no type is refused with the
    // error that names the types, not a panic.
    #[test]
    fn a_cast_gathers_in_a_buffer_of_its_own_only_for_f32() {
        const SCHEMA: &[Key] = &[KEY_OUTPUTS];
        let buffered = |precision: &str| {
            let text = format!(
                "[output.small]\nkind = \"cast\"\ntime_interval = 0.5\n\
                 variables = \"energy\"\nprecision = \"{precision}\"\n"
            );
            let input = Input { file: "cast.toml", text: &text, overrides: &[] };
            let config = Config::parse(input, SCHEMA).expect("the output parses");
            let [OutputTable { name, kind }] = config.outputs() else { panic!("one output") };
            let request = Request { output: name, kind, config: &config, state: &state() };
            Cast::init(request).map(|(cast, _)| cast.cells.len())
        };
        assert_eq!(buffered("f32"), Ok(24), "a value per interior cell");
        assert_eq!(buffered("f64"), Ok(0), "no buffer");
        let refused = precision_read("small", "f16").expect_err("not a type of a cast");
        assert_eq!(buffered("f16"), Err(refused), "the refusal is passed on");
    }
}
