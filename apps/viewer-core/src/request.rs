//! Requests and their answers, the core's API in plain values (ADR-20261217-0004, points 2 and
//! 7).
//!
//! A request names a run, an output, a time, a variable and a view with the samples it needs;
//! the answer is a typed array with its coordinates, the precision it came from, and a JSON form
//! with a hash of its data.
//!
//! The one view so far is the profile along the run's active axis, the one with more than one
//! cell. [`profile`] maps over the blocks: each gives, for each sample it touches, the partial
//! sum of its cells there. The combine then sums each sample's partials in the tree's order and
//! divides by the sample's cells. So the grouping follows the mesh's blocks, never who read them.
//! A sample of one cell is that cell's value, bit for bit.

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use base::index::{CellCount, CellIndex};
use kernels::reduce::sum_compensated;
use ndf::blocks::BlockNumber;
use ndf::index::{Axis, Centring, Moment, ValueType};
use ndf::names::{DirectoryName, NUMBER_MAX, output_name_holds};
use ndf::read::{Output, Stored};
use task_model::json;

use crate::field;

/// The axes, in the order of the mesh's arrays.
const AXES: [Axis; 3] = [Axis::AlongX, Axis::AlongY, Axis::AlongZ];

/// The FNV-1a 64 offset basis.
const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;

/// The FNV-1a 64 prime.
const FNV_PRIME: u64 = 0x0100_0000_01B3;

/// A request for a profile: one variable at one time along the run's active axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRequest {
    /// The run's directory.
    pub run: PathBuf,
    /// The output's name.
    pub output: Box<str>,
    /// The output time's number.
    pub number: u32,
    /// The variable's name.
    pub variable: Box<str>,
    /// The samples the view needs, at least 1. A run with fewer cells answers with its cells.
    pub samples: u32,
}

/// The answer to a [`ProfileRequest`].
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// The request it answers.
    pub request: ProfileRequest,
    /// The simulation's time and steps.
    pub moment: Moment,
    /// The run's active axis.
    pub axis: Axis,
    /// The type the values were stored in.
    pub precision: ValueType,
    /// The samples' bounds along the axis, one more than the samples: sample `s` reaches from
    /// edge `s` to edge `s + 1`. Samples may differ by one cell in width.
    pub edges: Box<[f64]>,
    /// Each sample's average over its cells.
    pub values: Box<[f64]>,
}

/// The run's active axis and what the mesh says along it.
#[derive(Clone, Copy, Debug)]
struct Line {
    /// The axis.
    axis: Axis,
    /// The mesh's cells along it.
    cells: CellCount,
    /// A block's cells along it.
    block_cells: CellCount,
    /// The domain's lower bound along it.
    lower: f64,
    /// The domain's upper bound along it.
    upper: f64,
}

/// How the cells of a line are dealt to samples: whole cells, as evenly as they can be.
#[derive(Clone, Copy, Debug)]
struct Sampling {
    /// The cells.
    cells: CellCount,
    /// The samples, from 1 to the count of cells.
    samples: u32,
}

/// One block's part of one sample.
#[derive(Clone, Copy, Debug)]
struct Partial {
    /// The sample.
    sample: u32,
    /// The sum of the block's cells in it.
    sum: f64,
}

/// Answers `request`.
///
/// # Errors
///
/// When the request names no output time, variable or sample; when the output cannot be read;
/// when the run has not exactly one active axis, or is refined; when the domain is empty along
/// that axis, or its width overflows, or the blocks do not fill it; when the variable lies on
/// faces; or when a value is so large that a sample's sum might overflow.
pub fn profile(request: &ProfileRequest) -> anyhow::Result<Profile> {
    let ProfileRequest { run, output: name, number, variable: _, samples } = request;
    if *samples == 0 {
        bail!("a profile of 0 samples is empty: ask for at least 1");
    }
    if !output_name_holds(name) {
        bail!("{name:?} is not an output's name: use the name that the run lists");
    }
    if *number > NUMBER_MAX {
        bail!("{number} is not an output time's number: the largest is {NUMBER_MAX}");
    }
    let time = DirectoryName { number: *number, suffix: "" }.to_string();
    let directory = run.join(&**name).join(time);
    let output = Output::open(&directory)?;
    let answer = answer(request, &output)
        .with_context(|| format!("no profile of {}", directory.display()))?;
    assert_eq!(answer.edges.len(), answer.values.len() + 1, "each sample has two edges");
    Ok(answer)
}

/// Answers `request` from its output time, `output`.
fn answer(request: &ProfileRequest, output: &Output) -> anyhow::Result<Profile> {
    let description = &output.index.description;
    let number = field::find(description, &request.variable)?;
    let position = usize::try_from(number.value()).expect("a u32 fits in usize");
    let variable = description.variables.get(position).expect("the variable is the output's");
    if variable.centring != Centring::Centre {
        bail!(
            "`{}` lies on faces (`{}`), and a profile averages cells: ask for a variable at the \
             cells' centres",
            variable.name,
            variable.centring.name()
        );
    }
    let line = active_line(output)?;
    let sampling = Sampling::new(line.cells, request.samples);
    // The map: each block's partials, in the tree's order, which along one axis is the cells'.
    let mut partials: Vec<Partial> = Vec::new();
    let blocks = u32::try_from(output.records.len()).expect("the table counts blocks in u32");
    for block in 0..blocks {
        let values = widened(output.values(BlockNumber::new(block), number)?);
        assert_eq!(values.len(), line.block_cells.to_usize(), "a value per cell of the block");
        if !sampling.sums_stay_finite(&values) {
            bail!("`{}` holds values too large to average: ask for every cell", variable.name);
        }
        let first = CellIndex::new(block * line.block_cells.value());
        partials.extend(block_partials(&values, first, sampling));
    }
    Ok(Profile {
        request: request.clone(),
        moment: output.index.moment,
        axis: line.axis,
        precision: variable.value_type,
        edges: edges(line, sampling),
        values: combine(&partials, sampling),
    })
}

/// The run's active axis, after checking that the blocks of `output` fill it in their order.
fn active_line(output: &Output) -> anyhow::Result<Line> {
    let mesh = &output.index.description.mesh;
    let active: Vec<Axis> = AXES
        .into_iter()
        .zip(mesh.cells)
        .filter(|(_, cells)| *cells > 1)
        .map(|(axis, _)| axis)
        .collect();
    let &[axis] = active.as_slice() else {
        let names: Vec<&str> = active.iter().map(|axis| axis.name()).collect();
        bail!(
            "a profile needs a run with one active axis, and this one has {}: [{}] ({:?} cells)",
            active.len(),
            names.join(", "),
            mesh.cells
        );
    };
    if mesh.levels != 1 {
        bail!("a profile needs a run with one level, and this one has {}", mesh.levels);
    }
    let line = Line {
        axis,
        cells: CellCount::new(along(mesh.cells, axis)),
        block_cells: CellCount::new(along(mesh.block_cells, axis)),
        lower: along(mesh.lower, axis),
        upper: along(mesh.upper, axis),
    };
    if line.lower >= line.upper {
        let Line { lower, upper, .. } = line;
        bail!("the domain along {} is empty: {lower:e} to {upper:e}", axis.name());
    }
    if !(line.upper - line.lower).is_finite() {
        let Line { lower, upper, .. } = line;
        bail!("the domain along {} is too wide for an f64: {lower:e} to {upper:e}", axis.name());
    }
    let block_values = mesh.values(Centring::Centre);
    let ordered = (0_u32..).zip(&output.records).all(|(block, record)| {
        let corner = record.key.corner();
        let moved = corner.iter().filter(|&&coordinate| coordinate != 0).count();
        let straight = moved == usize::from(block > 0);
        record.key.level() == 0 && along(corner, axis) == block && straight
    });
    let held = u64::from(output.index.table.count) * u64::from(line.block_cells.value());
    let flat = block_values == u64::from(line.block_cells.value());
    if !ordered || !flat || held != u64::from(line.cells.value()) {
        bail!("the blocks do not fill the mesh along {}: write the output again", axis.name());
    }
    assert!(line.cells.value() > 1, "an active axis has more than one cell");
    Ok(line)
}

/// The value of `values`, one per axis, along `axis`.
fn along<Value: Copy>(values: [Value; 3], axis: Axis) -> Value {
    let [along_x, along_y, along_z] = values;
    match axis {
        Axis::AlongX => along_x,
        Axis::AlongY => along_y,
        Axis::AlongZ => along_z,
    }
}

/// The values of `stored` in `f64`, which holds every `f32` exactly.
fn widened(stored: Stored) -> Box<[f64]> {
    let count = stored.count();
    let values: Box<[f64]> = match stored {
        Stored::F64(values) => values,
        Stored::F32(values) => values.iter().copied().map(f64::from).collect(),
    };
    assert_eq!(u64::try_from(values.len()).ok(), Some(count), "every value is kept");
    values
}

impl Sampling {
    /// The sampling of `cells` that gives `samples` samples, or one per cell if there are fewer
    /// cells.
    fn new(cells: CellCount, samples: u32) -> Self {
        assert!(cells.value() > 0, "a line has cells");
        assert!(samples > 0, "a profile has samples");
        let sampling = Self { cells, samples: samples.min(cells.value()) };
        assert!(sampling.samples <= cells.value(), "each sample holds a cell");
        sampling
    }

    /// The first cell of `sample`, or the count of cells for the sample past the last.
    fn start(self, sample: u32) -> u32 {
        assert!(sample <= self.samples, "sample {sample} is at most one past the last");
        let scaled = u64::from(sample) * u64::from(self.cells.value());
        let start = u32::try_from(scaled.div_euclid(u64::from(self.samples)));
        let first = start.expect("a sample starts inside the cells");
        assert!(first <= self.cells.value(), "a sample starts inside the cells");
        first
    }

    /// The sample that holds `cell`: the last that starts at or before it.
    fn sample_of(self, cell: CellIndex) -> u32 {
        assert!(self.cells.contains(cell), "{cell:?} is one of the line's cells");
        let scaled = (u64::from(cell.value()) + 1) * u64::from(self.samples);
        let next = scaled.div_ceil(u64::from(self.cells.value()));
        let sample = u32::try_from(next - 1).expect("a sample's number fits in u32");
        assert!(self.start(sample) <= cell.value(), "the sample starts at or before the cell");
        assert!(cell.value() < self.start(sample + 1), "the next sample starts after the cell");
        sample
    }

    /// Whether `values` are small enough that no sum over a sample's cells can overflow: each is
    /// at most half the largest finite value over the cells of the largest sample. A sample of
    /// one cell is not summed.
    fn sums_stay_finite(self, values: &[f64]) -> bool {
        assert!(!values.is_empty(), "a block holds values");
        // Half of the largest finite value leaves room for the sum's rounding.
        let limit = f64::MAX / 2.0 / f64::from(self.cells.div_ceil(self.samples).value());
        assert!(limit > 0.0, "a u32 count leaves a positive limit");
        self.samples == self.cells.value() || values.iter().all(|value| value.abs() <= limit)
    }
}

/// The partials of a block whose first cell is `first` and whose cells hold `values`: one per
/// sample it touches, in order.
fn block_partials(values: &[f64], first: CellIndex, sampling: Sampling) -> Vec<Partial> {
    assert!(!values.is_empty(), "a block holds values");
    let begin = first.value();
    let end = begin + CellCount::from_usize(values.len()).value();
    let touched = sampling.sample_of(first)..=sampling.sample_of(CellIndex::new(end - 1));
    let mut rest = values;
    let mut partials = Vec::new();
    for sample in touched {
        let from = sampling.start(sample).max(begin);
        let held = CellCount::new(sampling.start(sample + 1).min(end) - from);
        let (inside, after) = rest.split_at(held.to_usize());
        partials.push(Partial { sample, sum: sum(inside) });
        rest = after;
    }
    assert!(rest.is_empty(), "each value is in one sample");
    partials
}

/// Each sample's average: its partials, which are in the tree's order, summed and divided by its
/// cells.
fn combine(partials: &[Partial], sampling: Sampling) -> Box<[f64]> {
    let ordered = partials.is_sorted_by_key(|partial| partial.sample);
    assert!(ordered, "along one axis the tree's order is the samples'");
    let samples = partials.chunk_by(|before, after| before.sample == after.sample);
    // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "zip ends first")]
    let numbers = 0..sampling.samples;
    let averages: Box<[f64]> = samples
        .zip(numbers)
        .map(|(parts, sample)| {
            assert!(parts.iter().all(|part| part.sample == sample), "every sample has a partial");
            let sums: Vec<f64> = parts.iter().map(|part| part.sum).collect();
            let cells = sampling.start(sample + 1) - sampling.start(sample);
            assert!(cells > 0, "a sample holds a cell");
            sum(&sums) / f64::from(cells)
        })
        .collect();
    assert_eq!(CellCount::from_usize(averages.len()).value(), sampling.samples, "every sample");
    averages
}

/// The compensated sum of `values`; of one value, the value itself, which keeps the sign of a
/// zero.
fn sum(values: &[f64]) -> f64 {
    assert!(!values.is_empty(), "a sum is of at least one value");
    let total = if let &[only] = values { only } else { sum_compensated(values) };
    assert!(total.is_finite(), "a sum is finite");
    total
}

/// The bounds of each sample along the axis, from the domain's lower bound to its upper one.
fn edges(line: Line, sampling: Sampling) -> Box<[f64]> {
    let Line { axis: _, cells, block_cells: _, lower, upper } = line;
    assert!(lower < upper, "the domain has a width");
    let edges: Box<[f64]> = (0..=sampling.samples)
        .map(|sample| {
            let cell = sampling.start(sample);
            if cell == cells.value() {
                upper
            } else {
                lower + (upper - lower) * (f64::from(cell) / f64::from(cells.value()))
            }
        })
        .collect();
    assert_eq!(edges.last().map(|edge| edge.to_bits()), Some(upper.to_bits()), "the upper bound");
    assert!(edges.iter().all(|edge| edge.is_finite()), "a finite width gives finite edges");
    edges
}

impl Profile {
    /// The answer as one JSON object, its floats in the shortest form that reads back to the
    /// same bits, with [`Profile::hash`].
    #[must_use]
    pub fn json(&self) -> String {
        let ProfileRequest { run, output, number, variable, samples } = &self.request;
        assert_eq!(self.edges.len(), self.values.len() + 1, "each sample has two edges");
        let text = format!(
            "{{\"run\": {}, \"output\": {}, \"number\": {number}, \"variable\": {}, \
             \"samples\": {samples}, \"time\": {:e}, \"steps\": {}, \"axis\": {}, \
             \"precision\": {}, \"edges\": {}, \"values\": {}, \"hash\": {}}}",
            json::quote(&run.to_string_lossy()),
            json::quote(output),
            json::quote(variable),
            self.moment.time,
            self.moment.steps,
            json::quote(self.axis.name()),
            json::quote(self.precision.name()),
            json_array(&self.edges),
            json_array(&self.values),
            json::quote(&self.hash()),
        );
        assert!(!text.contains('\n'), "an answer is one line");
        text
    }

    /// `fnv1a64:` and the FNV-1a 64 hash, in hexadecimal, of the edges and then the values, each
    /// as the eight little-endian bytes of its `f64`.
    #[must_use]
    pub fn hash(&self) -> String {
        assert!(!self.values.is_empty(), "an answer holds values");
        let mut hash = FNV_OFFSET;
        for value in self.edges.iter().chain(&self.values) {
            for byte in value.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
            }
        }
        let text = format!("fnv1a64:{hash:016x}");
        assert_eq!(text.len(), 24, "the name, a colon and 16 digits");
        text
    }
}

/// `values` as a JSON array.
fn json_array(values: &[f64]) -> String {
    assert!(values.iter().all(|value| value.is_finite()), "JSON holds finite numbers");
    let mut text = String::from("[");
    for (position, value) in values.iter().enumerate() {
        let separator = if position == 0 { "" } else { ", " };
        write!(text, "{separator}{value:e}").expect("a String takes any text");
    }
    text.push(']');
    assert!(text.len() > values.len(), "each value takes text");
    text
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use ndf::blocks::Key;
    use ndf::index::{Description, VariableNumber};
    use ndf::names::{INDEX_FILE, RecordFileName};
    use ndf::write::{Layout, Values, Writer};

    use super::*;
    use crate::run::Run;
    use crate::run::support::{Written, description, scratch, write};

    /// The request for `samples` samples of `density` in the first time of the output `field`.
    fn request(run: &Path, samples: u32) -> ProfileRequest {
        ProfileRequest {
            run: run.to_path_buf(),
            output: "field".into(),
            number: 0,
            variable: "density".into(),
            samples,
        }
    }

    /// The profile at `samples` samples of `values`, written along x in blocks of `block_cells`
    /// cells.
    fn profile_of(run: &Path, values: &[f64], block_cells: CellCount, samples: u32) -> Profile {
        let whole = Written::new(Values::F64(values));
        write(run, &Written { block_cells: [block_cells.value(), 1, 1], ..whole });
        profile(&request(run, samples)).expect("the profile can be answered")
    }

    /// The bits of `values`.
    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    /// The whole chain of the error that refuses `asked`.
    fn refusal(asked: &ProfileRequest) -> String {
        format!("{:#}", profile(asked).expect_err("the request is refused"))
    }

    // Goal: samples that each lie inside one block are bitwise the same whether the run has one
    // block, two or four; and a profile of every cell is the stored values, bit for bit, a
    // negative zero and the extremes included.
    #[test]
    fn a_profile_inside_blocks_is_the_same_with_one_block_or_several() {
        let run = scratch("a_profile_inside_blocks");
        let mut values: Vec<f64> = (1_u32..=16).map(|cell| 1.0 / f64::from(cell)).collect();
        let averaged =
            [16, 8, 4].map(|cells| profile_of(&run.0, &values, CellCount::new(cells), 4));
        for several in &averaged[1..] {
            assert_eq!(bits(&several.values), bits(&averaged[0].values), "four cells a sample");
            assert_eq!(several.hash(), averaged[0].hash(), "the same answer");
        }
        values[..3].copy_from_slice(&[-0.0, f64::MAX, f64::from_bits(1)]);
        for cells in [16, 8, 4, 1] {
            let every = profile_of(&run.0, &values, CellCount::new(cells), 16);
            assert_eq!(bits(&every.values), bits(&values), "every cell, blocks of {cells}");
        }
    }

    // Goal: a sample across blocks is the tree-order sum of the blocks' partials, not one flat
    // sum. In one block the compensated sum of these values is 2. In blocks of two cells each
    // partial loses its 1 to rounding, and the partials 1e16 and -1e16 sum to 0. In blocks of
    // one cell the partials are the values, whose sum is 2 again. The order counts too: the
    // partials -1, 1e16, 1, -1e16 and 0.1 sum to 0.1 in the tree's order, and to
    // 0.10000000000000009 in reverse.
    #[test]
    fn a_sample_across_blocks_sums_the_partials_in_tree_order() {
        let run = scratch("a_sample_across_blocks");
        let values = [1.0e16, 1.0, -1.0e16, 1.0];
        for (block_cells, total) in [(4, 2.0_f64), (2, 0.0), (1, 2.0)] {
            let answer = profile_of(&run.0, &values, CellCount::new(block_cells), 1);
            assert_eq!(bits(&answer.values), bits(&[total / 4.0]), "blocks of {block_cells}");
        }
        let ordered = [-1.0, 1.0e16, 1.0, -1.0e16, 0.1];
        let answer = profile_of(&run.0, &ordered, CellCount::new(1), 1);
        assert_eq!(bits(&answer.values), bits(&[0.1 / 5.0]), "the tree's order");
        // Blocks of three cells and samples of two: the middle sample has a cell of each block.
        let ramp = [1.0, 2.0, 3.0, 5.0, 8.0, 13.0];
        let across = profile_of(&run.0, &ramp, CellCount::new(3), 3);
        assert_eq!(bits(&across.values), bits(&[1.5, 4.0, 10.5]));
    }

    // Goal: with fewer samples than cells the answer has the samples asked for, each the
    // average of whole cells, also when the samples do not divide the cells; with more it has
    // one per cell; and the edges bound each sample's cells.
    #[test]
    fn a_profile_at_fewer_samples_than_cells_returns_the_samples_asked_for() {
        let run = scratch("a_profile_at_fewer_samples");
        let values = [1.0, 2.0, 6.0, 4.0, 5.0, 9.0, 1.0, 3.0];
        let uneven = profile_of(&run.0, &values, CellCount::new(4), 3);
        // The samples start at cells 0, 2 and 5: 8/3 and 16/3 rounded down.
        assert_eq!(bits(&uneven.values), bits(&[1.5, 5.0, 13.0 / 3.0]));
        assert_eq!(bits(&uneven.edges), bits(&[0.0, 0.25, 0.625, 1.0]));
        for samples in 1..=8 {
            let answer = profile(&request(&run.0, samples)).expect("the profile can be answered");
            assert_eq!(CellCount::from_usize(answer.values.len()).value(), samples);
        }
        let more = profile(&request(&run.0, 800)).expect("the profile can be answered");
        assert_eq!(bits(&more.values), bits(&values), "one sample per cell");
        assert!(refusal(&request(&run.0, 0)).contains("0 samples"), "no sample is refused");
    }

    // Goal: the profile runs along the one axis with more than one cell, whichever it is, with
    // several blocks along it, and keeps the precision the values were stored in.
    #[test]
    fn a_profile_follows_the_runs_active_axis() {
        let run = scratch("a_profile_follows");
        let values = [0.1_f32, 0.2, 0.3, 0.4];
        let whole = Written::new(Values::F32(&values));
        let cases = [
            (Axis::AlongX, [4, 1, 1], [2, 1, 1]),
            (Axis::AlongY, [1, 4, 1], [1, 2, 1]),
            (Axis::AlongZ, [1, 1, 4], [1, 1, 2]),
        ];
        for (axis, cells, block_cells) in cases {
            write(&run.0, &Written { cells, block_cells, ..whole });
            let answer = profile(&request(&run.0, 4)).expect("the profile can be answered");
            assert_eq!(answer.axis, axis);
            assert_eq!(answer.precision, ValueType::F32);
            assert_eq!(bits(&answer.values), bits(&values.map(f64::from)), "along {axis:?}");
        }
    }

    // Goal: a run with two or three active axes is refused, and the message names them; so is a
    // run with none.
    #[test]
    fn a_run_with_more_than_one_active_axis_is_refused() {
        let run = scratch("a_run_with_more");
        let values = [1.0; 8];
        let cases = [([4, 2, 1], "2: [x, y]"), ([4, 1, 2], "2: [x, z]"), ([2, 2, 2], "[x, y, z]")];
        for (cells, named) in cases {
            let whole = Written::new(Values::F64(&values));
            write(&run.0, &Written { cells, block_cells: cells, ..whole });
            let message = refusal(&request(&run.0, 4));
            assert!(message.contains(named), "{named} are named: {message}");
        }
        write(&run.0, &Written::new(Values::F64(&[1.0])));
        assert!(refusal(&request(&run.0, 4)).contains("this one has 0"), "one cell is no line");
    }

    // Goal: an answer's JSON parses, holds the request, the coordinates and the values in full
    // precision, and ends in the FNV-1a 64 hash of its data, whose expected value was computed
    // independently (Python, over the little-endian bytes of the edges and the values). Other
    // data has another hash.
    #[test]
    fn an_answer_writes_json_with_a_hash_of_its_values() {
        let run = scratch("an_answer_writes_json");
        let answer = profile_of(&run.0, &[0.1, -2.5], CellCount::new(1), 2);
        let written = json::parse(&answer.json()).expect("the answer is JSON");
        let number = |text: &str| json::Value::Number(text.to_owned());
        let array = |texts: [&str; 2]| json::Value::Array(texts.map(number).to_vec());
        assert_eq!(written.get("values"), Some(&array(["1e-1", "-2.5e0"])));
        let edges = json::Value::Array(["0e0", "5e-1", "1e0"].map(number).to_vec());
        assert_eq!(written.get("edges"), Some(&edges));
        for (key, value) in [("number", "0"), ("samples", "2"), ("time", "0e0"), ("steps", "0")] {
            assert_eq!(written.get(key), Some(&number(value)), "{key}");
        }
        let text = |key: &str| written.get(key).and_then(json::Value::as_str);
        assert_eq!(text("run"), run.0.to_str());
        assert_eq!(text("output"), Some("field"));
        assert_eq!(text("variable"), Some("density"));
        assert_eq!(text("axis"), Some("x"));
        assert_eq!(text("precision"), Some("f64"));
        assert_eq!(text("hash"), Some("fnv1a64:ac7d5acd2e441510"));
        assert!(answer.json().ends_with(", \"hash\": \"fnv1a64:ac7d5acd2e441510\"}"), "it is last");
        let other = profile_of(&run.0, &[0.1, 2.5], CellCount::new(1), 2);
        assert_ne!(other.hash(), answer.hash(), "the sign of a value changes the hash");
    }

    // Goal: what a request may get wrong is an error, not a panic: an output's name that is a
    // path, a number past six digits, an output time that is not there, a missing variable, a
    // variable on faces, and values whose sum would overflow.
    #[test]
    fn a_request_that_cannot_be_answered_is_an_error() {
        let run = scratch("a_request_that_cannot");
        let whole = Written::new(Values::F64(&[f64::MAX, f64::MAX]));
        write(&run.0, &whole);
        let asked = request(&run.0, 1);
        assert!(refusal(&asked).contains("too large to average"), "the sum would overflow");
        let path = ProfileRequest { output: "../field".into(), ..asked.clone() };
        assert!(refusal(&path).contains("not an output's name"), "a path is no name");
        let late = ProfileRequest { number: 1_000_000, ..asked.clone() };
        assert!(refusal(&late).contains("the largest is 999999"), "seven digits");
        let absent = ProfileRequest { number: 7, ..asked.clone() };
        assert!(refusal(&absent).contains("000007.ndf"), "the path is named");
        let missing = ProfileRequest { variable: "pressure".into(), ..asked.clone() };
        assert!(refusal(&missing).contains("`pressure` is unavailable"), "the field is named");
        let centring = Centring::Face(Axis::AlongX);
        let cells = [1, 1, 1];
        write(&run.0, &Written { centring, cells, block_cells: cells, ..whole });
        assert!(refusal(&asked).contains("lies on faces (`face_x`)"), "the centring is named");
    }

    // Goal: a damaged `[mesh]` is an error that says what is wrong, not a panic: blocks of more
    // cells than a 64-bit count holds, which `ndf` refuses, for the run's listing too; and a
    // mesh that its blocks do not fill, an empty domain and one whose width overflows, though
    // its bounds are finite, which only a profile minds.
    #[test]
    fn a_damaged_mesh_is_an_error() {
        let run = scratch("a_damaged_mesh");
        write(&run.0, &Written::new(Values::F64(&[1.0, 2.0])));
        let index = run.0.join("field").join("000000.ndf").join(INDEX_FILE);
        let sound = fs::read_to_string(&index).expect("the index can be read");
        let damage = |changes: &[(&str, &str)]| {
            let mut text = sound.clone();
            for (line, damaged) in changes {
                assert_eq!(text.matches(line).count(), 1, "the index holds {line:?} once");
                text = text.replace(line, damaged);
            }
            fs::write(&index, text).expect("the index can be written");
            refusal(&request(&run.0, 2))
        };
        let unfilled = damage(&[("\ncells.x = 2\n", "\ncells.x = 3\n")]);
        assert!(unfilled.contains("do not fill the mesh along x"), "{unfilled}");
        assert!(Run::open(&run.0).is_ok(), "the listing does not place blocks");
        let empty = damage(&[("\nupper.x = 1e0\n", "\nupper.x = 0e0\n")]);
        assert!(empty.contains("the domain along x is empty"), "{empty}");
        assert!(Run::open(&run.0).is_ok(), "the listing does not read the bounds");
        let wide = damage(&[
            ("\nlower.x = 0e0\n", "\nlower.x = -1e308\n"),
            ("\nupper.x = 1e0\n", "\nupper.x = 1e308\n"),
        ]);
        assert!(wide.contains("along x is too wide for an f64: -1e308 to 1e308"), "{wide}");
        assert!(Run::open(&run.0).is_ok(), "the listing does not take the domain's width");
        let vast = damage(&[
            ("\nblock_cells.x = 2\n", "\nblock_cells.x = 4294967295\n"),
            ("\nblock_cells.y = 1\n", "\nblock_cells.y = 4294967295\n"),
            ("\nblock_cells.z = 1\n", "\nblock_cells.z = 4294967295\n"),
        ]);
        assert!(vast.contains("more than a 64-bit count holds"), "{vast}");
        let listed = Run::open(&run.0).expect_err("the output time is damaged");
        assert!(listed.message.contains("more than a 64-bit count holds"), "{listed}");
    }

    /// Writes the first time of the output `field` into the run's directory `run`: one block for
    /// each of `keys`, each cell holding 1, of what `described` says.
    fn write_blocks(run: &Path, described: &Description, keys: &[Key]) {
        assert!(!keys.is_empty(), "an output holds a block");
        let layout = Layout { keys, file_count: 1 };
        let mut writer = Writer::new(&run.join("field"), described, layout, "[advection]\n");
        let output = writer.begin(0, Moment { time: 0.0, steps: 0 }).expect("it can be begun");
        let held = usize::try_from(described.mesh.values(Centring::Centre)).expect("few values");
        let ones = vec![1.0; held];
        for (block, _key) in (0..).zip(keys) {
            let number = BlockNumber::new(block);
            let written = output.write(number, VariableNumber::new(0), Values::F64(&ones));
            written.expect("a block can be written");
        }
        output.finish().expect("the output can be finished");
    }

    /// The description of an output of `cells` cells in blocks of `block_cells`.
    fn described(cells: [u32; 3], block_cells: [u32; 3]) -> Description {
        assert!(block_cells.iter().all(|&along| along > 0), "blocks have cells");
        let whole = Written::new(Values::F64(&[1.0]));
        description(&Written { cells, block_cells, ..whole })
    }

    // Goal: the largest output time's number is a number like any other.
    #[test]
    fn the_largest_output_time_can_be_asked_for() {
        let run = scratch("the_largest_output_time");
        write(&run.0, &Written { number: NUMBER_MAX, ..Written::new(Values::F64(&[1.0, 2.0])) });
        let asked = ProfileRequest { number: NUMBER_MAX, ..request(&run.0, 2) };
        let answer = profile(&asked).expect("the profile can be answered");
        assert_eq!(bits(&answer.values), bits(&[1.0, 2.0]), "its values");
    }

    // Goal: a stored value that is not finite is an error that says so, not a panic. Method:
    // write over the record file of an output time of two values with two NaNs.
    #[test]
    fn a_stored_nan_is_an_error() {
        let run = scratch("a_stored_nan");
        write(&run.0, &Written::new(Values::F64(&[1.0, 2.0])));
        let file = RecordFileName { file: 0, count: 1 }.to_string();
        let path = run.0.join("field").join("000000.ndf").join(file);
        fs::write(&path, [f64::NAN.to_le_bytes(); 2].concat()).expect("it can be written over");
        let message = refusal(&request(&run.0, 2));
        assert!(message.contains("not finite"), "the refusal says why: {message}");
    }

    // Goal: a run with more than one level is refused, and the message says how many it has.
    #[test]
    fn a_refined_run_is_refused() {
        let run = scratch("a_refined_run");
        let mut refined = described([2, 1, 1], [2, 1, 1]);
        refined.mesh.levels = 2;
        write_blocks(&run.0, &refined, &[Key::new(0, [0; 3])]);
        let message = refusal(&request(&run.0, 2));
        assert!(message.contains("one level, and this one has 2"), "{message}");
    }

    // Goal: blocks that do not lie one after the other along the active axis are refused, each
    // for one fault alone, though they hold as many cells as the mesh: a second block at another
    // level, one block too far, or beside the axis; and a single block that is two cells wide
    // across it. Method: write such blocks, and first two that do fill the mesh.
    #[test]
    fn blocks_that_do_not_fill_the_mesh_are_refused() {
        let run = scratch("blocks_that_do_not_fill");
        let halves = described([4, 1, 1], [2, 1, 1]);
        let first = Key::new(0, [0; 3]);
        write_blocks(&run.0, &halves, &[first, Key::new(0, [1, 0, 0])]);
        let answer = profile(&request(&run.0, 4)).expect("these blocks fill the mesh");
        assert_eq!(bits(&answer.values), bits(&[1.0; 4]), "the values written");
        for (fault, second) in [
            ("another level", Key::new(1, [1, 0, 0])),
            ("too far", Key::new(0, [2, 0, 0])),
            ("beside the axis", Key::new(0, [1, 1, 0])),
        ] {
            write_blocks(&run.0, &halves, &[first, second]);
            let message = refusal(&request(&run.0, 4));
            assert!(message.contains("do not fill the mesh along x"), "{fault}: {message}");
        }
        write_blocks(&run.0, &described([4, 1, 1], [2, 2, 1]), &[first, Key::new(0, [1, 0, 0])]);
        let wide = refusal(&request(&run.0, 4));
        assert!(wide.contains("do not fill the mesh along x"), "two cells wide: {wide}");
    }

    // Goal: values are averaged up to the limit that keeps a sample's sum finite, half the
    // largest finite value over the sample's cells, and refused beyond it, also when only one of
    // them is. Method: samples of two cells, whose limit is a quarter of the largest value.
    #[test]
    fn values_are_averaged_up_to_their_limit() {
        let run = scratch("values_are_averaged");
        let limit = f64::MAX / 4.0;
        let answer = profile_of(&run.0, &[limit; 2], CellCount::new(2), 1);
        assert_eq!(bits(&answer.values), bits(&[limit]), "at the limit");
        write(&run.0, &Written::new(Values::F64(&[1.0, limit.next_up()])));
        let message = refusal(&request(&run.0, 1));
        assert!(message.contains("too large to average"), "past the limit: {message}");
    }

    // Goal: the samples' edges are measured from the domain's lower bound, and the last is the
    // upper bound itself. Method: a domain from -1 to 3, and one from -0.3 to 0.1, whose width
    // added to its lower bound rounds to 0.10000000000000003.
    #[test]
    fn edges_reach_from_the_lower_bound_to_the_upper_one() {
        let cells = CellCount::new(4);
        let line = Line { axis: Axis::AlongX, cells, block_cells: cells, lower: -1.0, upper: 3.0 };
        let whole = edges(line, Sampling::new(cells, 4));
        assert_eq!(bits(&whole), bits(&[-1.0, 0.0, 1.0, 2.0, 3.0]), "a cell a sample");
        let rounded = edges(Line { lower: -0.3, upper: 0.1, ..line }, Sampling::new(cells, 1));
        assert_eq!(bits(&rounded), bits(&[-0.3, 0.1]), "the bounds themselves");
    }
}
