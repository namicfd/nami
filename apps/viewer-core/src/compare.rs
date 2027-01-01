//! The difference of a run against an exact solution or another run, with its L1, L2 and L∞ norms,
//! summed through `kernels::reduce` (ADR-20261217-0004, points 2 and 10).
//!
//! [`difference`] subtracts cell averages from cell averages on the run's own cells, at one output
//! time of the run: the run's minus those of the other side, which is the run's producer or an
//! output of another run on the same cells. The run's equation system chooses the producer:
//! advection and the Euler equations have one ([`crate::producer`]). Nothing is interpolated in
//! time, so a time that the other side does not have, bit for bit, is refused.
//!
//! The norms are over every cell, however few samples the view asks for. Each sum in them and in
//! a sample is taken block by block, and then over the blocks' partials in the tree's order, so
//! that its grouping follows the blocks of the run, never who read them. The other run may have
//! other blocks, which play no part.

use core::cmp::Ordering;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail, ensure};
use base::index::{CellCount, CellIndex};
use kernels::math;
use kernels::reduce::sum_compensated;
use ndf::index::{Axis, Description, Mesh, ValueType};
use ndf::names::DirectoryName;
use ndf::read::Output;
use ndf::toml::echo;
use task_model::json;

use crate::producer::{ADVECTION, Accuracy, Advection, EULER, Producer, ShockTube, Times};
use crate::request::{self, Profile, ProfileRequest};
use crate::run::Run;

/// What a run is compared against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Against {
    /// The producer that accepts the run's definition.
    Producer,
    /// The run in this directory: its output of the same name, at the same time.
    Run(PathBuf),
}

/// A request for the difference of one variable at one time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DifferenceRequest {
    /// The run, its output time, the variable and the samples.
    pub profile: ProfileRequest,
    /// What it is compared against.
    pub against: Against,
}

/// Where the subtracted averages came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// The producer, whose averages are this near to the solution's own.
    Producer(Accuracy),
    /// Another run.
    Run {
        /// Its directory.
        run: PathBuf,
        /// The number of its output time.
        number: u32,
        /// The type its values were stored in.
        precision: ValueType,
    },
}

/// The norms of a difference d over the N cells. L1 and L2 are means over the domain, so they do
/// not grow with its width; on a domain of width 1 they are the integral norms.
///
/// A nonzero difference below about 1.5e-154 has a square that is subnormal or zero, so if no cell
/// has a larger one, the L2 norm can be inaccurate, even 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Norms {
    /// L1: Σ|d| / N.
    pub mean: f64,
    /// L2: √(Σd² / N).
    pub root_mean_square: f64,
    /// L∞: the largest |d|.
    pub largest: f64,
}

/// The answer to a [`DifferenceRequest`].
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    /// Where the subtracted averages came from.
    pub origin: Origin,
    /// The run's profile with the differences in the place of its values: each sample holds the
    /// average of its cells' differences. Its precision is that of the run's own values.
    pub profile: Profile,
    /// The norms over every cell.
    pub norms: Norms,
}

/// The other side's averages on the run's cells.
#[derive(Clone, Debug)]
struct Subtrahend {
    /// The averages, one per cell.
    values: Box<[f64]>,
    /// Where they came from.
    origin: Origin,
}

/// Answers `request`.
///
/// # Errors
///
/// When the request has no samples; when [`request::profile`] cannot answer for either run; when
/// no producer accepts the run, or it lacks the variable; when the other side does not have the
/// run's time; when the other run lies on other cells; or when a difference is so large that its
/// square might overflow.
pub fn difference(request: &DifferenceRequest) -> anyhow::Result<Difference> {
    let DifferenceRequest { profile: asked, against } = request;
    ensure!(asked.samples > 0, "a difference of 0 samples is empty: ask for at least 1");
    let every_cell = ProfileRequest { samples: u32::MAX, ..asked.clone() };
    let cells = request::profile(&every_cell)?;
    let time = DirectoryName { number: asked.number, suffix: "" }.to_string();
    let directory = asked.run.join(&*asked.output).join(time);
    // #[gamma::skip(try.propagate_to_unwrap, reason = "the profile has just opened it")]
    let description = Output::open(&directory)?.index.description;
    let run = asked.run.display();
    let subtrahend = match against {
        Against::Producer => exact(&description, &cells)
            .with_context(|| format!("no exact solution to compare {run} with"))?,
        Against::Run(other) => stored(other, &cells)
            .with_context(|| format!("cannot compare {run} with {}", other.display()))?,
    };
    let differences = subtract(&cells.values, &subtrahend.values)?;
    let block_cells = cells_along(&description.mesh, cells.axis);
    let norms = norms(&differences, block_cells);
    let sampled = Profile { values: differences, ..cells };
    let profile = sample(&sampled, asked, block_cells);
    Ok(Difference { origin: subtrahend.origin, profile, norms })
}

/// A block's cells along `axis`.
fn cells_along(mesh: &Mesh, axis: Axis) -> CellCount {
    let [along_x, along_y, along_z] = mesh.block_cells;
    let along = match axis {
        Axis::AlongX => along_x,
        Axis::AlongY => along_y,
        Axis::AlongZ => along_z,
    };
    assert!(along > 0, "a block has cells along {}", axis.name());
    CellCount::new(along)
}

/// The averages of the exact solution of the run that `description` describes, on the cells and at
/// the time of `cells`, its profile of every cell. The run's equation system chooses the producer,
/// which then checks the whole definition.
///
/// # Errors
///
/// No producer is of the system, the one that is refuses the definition, or [`produced`] fails.
fn exact(description: &Description, cells: &Profile) -> anyhow::Result<Subtrahend> {
    match &*description.problem.system {
        ADVECTION => produced(&Advection::accepts(description)?, cells),
        EULER => produced(&ShockTube::accepts(description)?, cells),
        other => bail!(
            "`problem.system` is \"{}\", and only \"{ADVECTION}\" and \"{EULER}\" have a \
             producer of exact solutions",
            echo(other)
        ),
    }
}

/// The averages of `producer` on the cells and at the time of `cells`, a run's profile of every
/// cell.
///
/// # Errors
///
/// The producer does not have that time, or refuses the variable, the cells or the time.
fn produced<P: Producer>(producer: &P, cells: &Profile) -> anyhow::Result<Subtrahend> {
    let time = cells.moment.time;
    if let Times::Listed(times) = producer.times() {
        ensure!(
            times.iter().any(|listed| listed.total_cmp(&time).is_eq()),
            "the producer has no solution at t = {time:?}, and the viewer never interpolates in \
             time: ask for a time that both sides have"
        );
    }
    let count = CellCount::from_usize(cells.values.len());
    let averages = producer.averages(&cells.request.variable, count, time)?;
    assert_eq!(averages.values.len(), count.to_usize(), "the producer gives one average per cell");
    Ok(Subtrahend { values: averages.values, origin: Origin::Producer(averages.accuracy) })
}

/// The values of the run in `other`, in the output and at the time of `cells`, a run's profile of
/// every cell.
///
/// # Errors
///
/// The other run cannot be read, does not have the output, the time or the variable, or lies on
/// other cells.
fn stored(other: &Path, cells: &Profile) -> anyhow::Result<Subtrahend> {
    let output = &cells.request.output;
    let time = cells.moment.time;
    let run = Run::open(other)?;
    let listed = run
        .output(output)
        .with_context(|| format!("{} has no finished output {output:?}", other.display()))?;
    let same = listed.times.iter().find(|held| held.moment.time.total_cmp(&time).is_eq());
    let held = same.with_context(|| {
        format!(
            "{} has no output {output:?} at t = {time:?}, and the viewer never interpolates in \
             time: ask for a time that both sides have",
            other.display()
        )
    })?;
    let request =
        ProfileRequest { run: other.to_path_buf(), number: held.number, ..cells.request.clone() };
    let answer = request::profile(&request)?;
    refuse_other_cells(cells, &answer)?;
    let origin =
        Origin::Run { run: other.to_path_buf(), number: held.number, precision: answer.precision };
    Ok(Subtrahend { values: answer.values, origin })
}

/// Checks that `cells` and `other`, two runs' profiles of every cell, lie on the same cells: along
/// the same axis, as many, between the same edges.
fn refuse_other_cells(cells: &Profile, other: &Profile) -> anyhow::Result<()> {
    let (axis, other_axis) = (cells.axis.name(), other.axis.name());
    if axis != other_axis {
        bail!("the runs lie on different cells: one along {axis}, the other along {other_axis}");
    }
    let (count, other_count) = (cells.values.len(), other.values.len());
    if count != other_count {
        bail!(
            "the runs lie on different cells: one has {count} along {axis}, the other {other_count}"
        );
    }
    assert_eq!(cells.edges.len(), other.edges.len(), "as many cells have as many edges");
    let mut edges = cells.edges.iter().zip(&other.edges);
    // By value, so that the bounds 0 and -0 are the same.
    if let Some((edge, other_edge)) =
        edges.find(|(edge, other_edge)| edge.partial_cmp(other_edge) != Some(Ordering::Equal))
    {
        bail!(
            "the runs lie on different cells: one has an edge at {axis} = {edge:?}, where the \
             other's is at {other_edge:?}"
        );
    }
    Ok(())
}

/// Each of `values` minus that of `subtrahend` in the same cell.
///
/// # Errors
///
/// A difference whose square, summed over the cells, might overflow.
fn subtract(values: &[f64], subtrahend: &[f64]) -> anyhow::Result<Box<[f64]>> {
    assert!(!values.is_empty(), "a run has cells");
    assert_eq!(values.len(), subtrahend.len(), "both sides have a value per cell");
    let count = CellCount::from_usize(values.len());
    // Half of the largest finite value leaves room for the sums' rounding.
    // #[gamma::skip(expr.increment, expr.decrement, reason = "1 is lost in rounding above 1e298")]
    let limit = math::sqrt(f64::MAX / 2.0 / f64::from(count.value()));
    let differences: Box<[f64]> =
        values.iter().zip(subtrahend).map(|(value, other)| value - other).collect();
    for (cell, difference) in count.indices().zip(&differences) {
        ensure!(
            difference.abs() <= limit,
            "the difference in cell {} is {difference:e}, too large to square and sum",
            cell.value()
        );
    }
    Ok(differences)
}

/// The norms of `differences`, one per cell, in blocks of `block_cells`.
fn norms(differences: &[f64], block_cells: CellCount) -> Norms {
    assert!(!differences.is_empty(), "a norm is over at least one cell");
    let count = f64::from(CellCount::from_usize(differences.len()).value());
    let magnitudes: Box<[f64]> = differences.iter().map(|difference| difference.abs()).collect();
    let squares: Box<[f64]> = differences.iter().map(|each| each * each).collect();
    let first = CellIndex::new(0);
    let mean = tree_sum(&magnitudes, first, block_cells) / count;
    let root_mean_square = math::sqrt(tree_sum(&squares, first, block_cells) / count);
    // The largest is the same in any grouping.
    let largest = magnitudes.iter().fold(0.0, |so_far, &magnitude| math::max(so_far, magnitude));
    assert!(mean >= 0.0, "a norm is not negative, got {mean}");
    assert!(root_mean_square.is_finite(), "a norm is finite, got {root_mean_square}");
    Norms { mean, root_mean_square, largest }
}

/// The sum of `values`, those of the line's cells from `first` on, in blocks of `block_cells`:
/// the compensated sum of each block's part, and then that of these partials in the tree's order,
/// which along one axis is the cells'.
fn tree_sum(values: &[f64], first: CellIndex, block_cells: CellCount) -> f64 {
    assert!(!values.is_empty(), "a sum is of at least one value");
    assert!(block_cells.value() > 0, "a block has cells");
    // The first cell may lie inside its block, whose part is then shorter.
    let before = first.value().rem_euclid(block_cells.value());
    let opening = CellCount::new(block_cells.value() - before).to_usize();
    let (part, rest) = values.split_at(opening.min(values.len()));
    let mut partials = vec![sum_compensated(part)];
    partials.extend(rest.chunks(block_cells.to_usize()).map(sum_compensated));
    sum_compensated(&partials)
}

/// The answer to `asked` from `cells`, a profile of every cell: each sample is the average of
/// whole cells, dealt out as evenly as they can be, as [`request::profile`] deals them.
fn sample(cells: &Profile, asked: &ProfileRequest, block_cells: CellCount) -> Profile {
    let count = CellCount::from_usize(cells.values.len());
    let samples = asked.samples.min(count.value());
    assert!(samples > 0, "a profile has samples");
    assert!(samples <= count.value(), "each sample holds a cell");
    let start = |sample: u32| {
        let scaled = u64::from(sample) * u64::from(count.value());
        let cell = u32::try_from(scaled.div_euclid(u64::from(samples)));
        CellCount::new(cell.expect("a sample starts inside the cells"))
    };
    let edges: Box<[f64]> = (0..=samples)
        .map(|each| *cells.edges.get(start(each).to_usize()).expect("a cell has an edge"))
        .collect();
    let values: Box<[f64]> = (0..samples)
        .map(|each| {
            let (begin, end) = (start(each), start(each + 1));
            let held = cells.values.get(begin.to_usize()..end.to_usize());
            let inside = held.expect("a sample's cells are the line's");
            let sum = tree_sum(inside, CellIndex::new(begin.value()), block_cells);
            sum / f64::from(end.value() - begin.value())
        })
        .collect();
    assert_eq!(edges.len(), values.len() + 1, "each sample has two edges");
    Profile { request: asked.clone(), edges, values, ..cells.clone() }
}

impl Difference {
    /// The answer as one JSON object: what the run was compared against, the norms, and under
    /// `difference` the sampled differences as [`Profile::json`] writes them. The hash there is of
    /// the samples and their edges; the norms stand beside it in full precision.
    #[must_use]
    pub fn json(&self) -> String {
        let against = match &self.origin {
            Origin::Producer(Accuracy::Exact) => {
                "\"kind\": \"producer\", \"accuracy\": \"exact\"".to_owned()
            }
            Origin::Producer(Accuracy::Quadrature { bound }) => {
                format!(
                    "\"kind\": \"producer\", \"accuracy\": \"quadrature\", \"bound\": {bound:e}"
                )
            }
            Origin::Run { run, number, precision } => format!(
                "\"kind\": \"run\", \"run\": {}, \"number\": {number}, \"precision\": {}",
                json::quote(&run.to_string_lossy()),
                json::quote(precision.name())
            ),
        };
        let Norms { mean, root_mean_square, largest } = self.norms;
        let text = format!(
            "{{\"against\": {{{against}}}, \"norms\": {{\"l1\": {mean:e}, \
             \"l2\": {root_mean_square:e}, \"linf\": {largest:e}}}, \"difference\": {}}}",
            self.profile.json()
        );
        assert!(!text.contains('\n'), "an answer is one line");
        text
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ndf::names::INDEX_FILE;
    use ndf::write::Values;

    use super::*;
    use crate::producer::Averages;
    use crate::run::support::{Scratch, SodRun, Written, scratch, write, write_sod};

    /// A producer that has the average 1 in every cell, at the time 0.5 only.
    #[derive(Debug)]
    struct AtOneTime;

    impl Producer for AtOneTime {
        fn accepts(_: &Description) -> anyhow::Result<Self> {
            Ok(Self)
        }

        fn times(&self) -> Times {
            Times::Listed(Box::new([0.5]))
        }

        fn averages(&self, _: &str, cells: CellCount, _: f64) -> anyhow::Result<Averages> {
            let values = vec![1.0; cells.to_usize()].into_boxed_slice();
            Ok(Averages { values, accuracy: Accuracy::Quadrature { bound: 0.25 } })
        }
    }

    /// Writes `written` into the run `run` below `scratch`, whose directory it makes.
    fn write_run(scratch: &Scratch, run: &str, written: &Written<'_>) {
        let directory = scratch.0.join(run);
        fs::create_dir_all(&directory).expect("the run's directory can be created");
        write(&directory, written);
    }

    /// The request for `density` in the first time of the output `field` of the run `one` against
    /// the run `two`, both below `scratch`, at every cell.
    fn asked(scratch: &Scratch) -> DifferenceRequest {
        let profile = ProfileRequest {
            run: scratch.0.join("one"),
            output: "field".into(),
            number: 0,
            variable: "density".into(),
            samples: u32::MAX,
        };
        DifferenceRequest { profile, against: Against::Run(scratch.0.join("two")) }
    }

    /// The answer to [`asked`] when the run `one` holds `values` in blocks of `block_cells` cells,
    /// and the run `two` holds zeros in one block.
    fn against_zeros(scratch: &Scratch, values: &[f64], block_cells: u32) -> Difference {
        let whole = Written::new(Values::F64(values));
        write_run(scratch, "one", &Written { block_cells: [block_cells, 1, 1], ..whole });
        let zeros = vec![0.0; values.len()];
        write_run(scratch, "two", &Written::new(Values::F64(&zeros)));
        difference(&asked(scratch)).expect("the runs can be compared")
    }

    /// The whole chain of the error that refuses `request`.
    fn refusal(request: &DifferenceRequest) -> String {
        format!("{:#}", difference(request).expect_err("the request is refused"))
    }

    /// The bits of `values`.
    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    // Goal: the difference is the run's value minus the other's in each cell, and its norms are
    // the means that their docs define. Method: the differences 3, -4, 0 and 0, all exact, so that
    // by hand L1 = 7/4, L2 = √(25/4) = 5/2 and L∞ = 4, whose cell is negative.
    #[test]
    fn norms_match_hand_computed_values() {
        let scratch = scratch("norms_match");
        write_run(&scratch, "one", &Written::new(Values::F64(&[4.0, 1.0, 2.0, -3.0])));
        write_run(&scratch, "two", &Written::new(Values::F32(&[1.0, 5.0, 2.0, -3.0])));
        let answer = difference(&asked(&scratch)).expect("the runs can be compared");
        assert_eq!(bits(&answer.profile.values), bits(&[3.0, -4.0, 0.0, 0.0]), "run minus other");
        assert_eq!(bits(&answer.profile.edges), bits(&[0.0, 0.25, 0.5, 0.75, 1.0]), "the cells");
        let Norms { mean, root_mean_square, largest } = answer.norms;
        assert_eq!(bits(&[mean, root_mean_square, largest]), bits(&[1.75, 2.5, 4.0]), "by hand");
        assert_eq!(answer.profile.precision, ValueType::F64, "the run's");
        let run = scratch.0.join("two");
        let origin = Origin::Run { run, number: 0, precision: ValueType::F32 };
        assert_eq!(answer.origin, origin, "the other run's precision is labelled");
    }

    // Goal: nothing is interpolated in time: a time that only one side has is refused, against a
    // run and against a producer with a list of times, and one that both have is found by its
    // value, whatever its number. Method: a run at t = 0.25 and 0.5 against one at 0, 0.5 and 1,
    // where 0.25 lies between two outputs; then the same run against a producer at 0.5 only.
    #[test]
    fn a_time_only_one_side_has_is_refused() {
        let scratch = scratch("a_time_only");
        let whole = Written::new(Values::F64(&[1.0, 2.0]));
        for (run, number, time) in
            [("one", 0, 0.25), ("one", 1, 0.5), ("two", 0, 0.0), ("two", 7, 0.5), ("two", 8, 1.0)]
        {
            write_run(&scratch, run, &Written { number, time, ..whole });
        }
        let early = asked(&scratch);
        let message = refusal(&early);
        assert!(message.contains("at t = 0.25"), "the time is named: {message}");
        assert!(message.contains("never interpolates in time"), "the reason: {message}");
        let mut shared = early.clone();
        shared.profile.number = 1;
        let answer = difference(&shared).expect("both have t = 0.5");
        let run = scratch.0.join("two");
        let origin = Origin::Run { run, number: 7, precision: ValueType::F64 };
        assert_eq!(answer.origin, origin, "the other run's output at that time");

        let profile =
            |one: &DifferenceRequest| request::profile(&one.profile).expect("it is there");
        let refused = produced(&AtOneTime, &profile(&early)).expect_err("0.25 is not listed");
        assert!(refused.to_string().contains("no solution at t = 0.25"), "{refused}");
        let found = produced(&AtOneTime, &profile(&shared)).expect("0.5 is listed");
        assert_eq!(bits(&found.values), bits(&[1.0, 1.0]), "the producer's averages");
        let accuracy = Accuracy::Quadrature { bound: 0.25 };
        assert_eq!(found.origin, Origin::Producer(accuracy), "how near they are");
    }

    // Goal: runs whose cells differ in their count, their axis or their edges are refused, and the
    // message says in which; runs whose blocks alone differ are compared.
    #[test]
    fn runs_on_different_cells_are_refused() {
        let scratch = scratch("runs_on_different");
        let whole = Written::new(Values::F64(&[1.0, 2.0, 3.0, 4.0]));
        write_run(&scratch, "one", &whole);
        write_run(&scratch, "two", &Written::new(Values::F64(&[1.0, 2.0])));
        let fewer = refusal(&asked(&scratch));
        assert!(fewer.contains("one has 4 along x, the other 2"), "the counts: {fewer}");
        let along_y = [1, 4, 1];
        write_run(&scratch, "two", &Written { cells: along_y, block_cells: along_y, ..whole });
        let turned = refusal(&asked(&scratch));
        assert!(turned.contains("one along x, the other along y"), "the axes: {turned}");
        write_run(&scratch, "two", &Written { block_cells: [2, 1, 1], ..whole });
        let same = difference(&asked(&scratch)).expect("the cells are the same");
        assert_eq!(bits(&same.profile.values), bits(&[0.0; 4]), "other blocks");
        let index = scratch.0.join("two").join("field").join("000000.ndf").join(INDEX_FILE);
        let sound = fs::read_to_string(&index).expect("the index can be read");
        let wider = sound.replace("\nupper.x = 1e0\n", "\nupper.x = 2e0\n");
        assert_ne!(wider, sound, "the domain is wider");
        fs::write(&index, wider).expect("the index can be written");
        let moved = refusal(&asked(&scratch));
        assert!(moved.contains("an edge at x = 0.25, where the other's is at 0.5"), "{moved}");
    }

    // Goal: each norm's sum is that of the blocks' partials in the tree's order, not one flat sum.
    // Method, for the grouping: with a = 2⁻⁵³, half of 1's unit in the last place, the sum of
    // 1, a, a and 0 is 1 + 2⁻⁵² in one block; in blocks of two cells the first partial, 1 + a,
    // rounds to 1, and so does 1 plus the second, a. For L2, with b = 5 · 2⁻²⁷, the squares are 36
    // and three of 25 · 2⁻⁵⁴, where half of 36's unit is 64 · 2⁻⁵⁴: in one block the sum rounds up
    // to 36 + 2⁻⁴⁷ and the norm to 3 + 2⁻⁵¹; in blocks of two, both sums round to 36, and the norm
    // is 3. For the order, in blocks of one cell: with s = 2⁻¹⁰⁷, a quarter of a's unit, 1, a, s,
    // s, s sums to 1, as a loses each s in turn; in reverse the three s add up first, and lift the
    // sum over a's tie to 1 + 2⁻⁵².
    #[test]
    fn the_norms_sum_the_block_partials_in_tree_order() {
        let scratch = scratch("the_norms_sum");
        let half = f64::EPSILON / 2.0;
        let magnitudes = [1.0, half, half, 0.0];
        for (block_cells, total) in [(4, 1.0 + f64::EPSILON), (2, 1.0)] {
            let norms = against_zeros(&scratch, &magnitudes, block_cells).norms;
            assert_eq!(norms.mean.to_bits(), (total / 4.0).to_bits(), "blocks of {block_cells}");
        }
        let small = 5.0 / f64::from(1_u32 << 27);
        for (block_cells, norm) in [(4, 3.0 + 2.0 * f64::EPSILON), (2, 3.0)] {
            let norms = against_zeros(&scratch, &[6.0, small, small, small], block_cells).norms;
            assert_eq!(
                norms.root_mean_square.to_bits(),
                f64::to_bits(norm),
                "blocks of {block_cells}"
            );
        }
        let tiny = half * half / 2.0;
        let mut ordered = [1.0, half, tiny, tiny, tiny];
        let forward = against_zeros(&scratch, &ordered, 1).norms.mean;
        assert_eq!(forward.to_bits(), f64::to_bits(1.0 / 5.0), "the tree's order");
        ordered.reverse();
        let backward = against_zeros(&scratch, &ordered, 1).norms.mean;
        assert_eq!(backward.to_bits(), f64::to_bits((1.0 + f64::EPSILON) / 5.0), "the reverse");
    }

    // Goal: with fewer samples than cells the answer has the samples asked for, each the average
    // of its cells' differences on the edges that a profile of as many samples has, summed block
    // by block; the norms stay those of every cell. Method: 8 cells at 3 samples, which start at
    // cells 0, 2 and 5, in blocks of 4; every count from 1 to 8 against the run's own profile; then
    // the grouping data of the norms' test in one sample, and as the sum of a sample that
    // starts inside a block.
    #[test]
    fn samples_average_the_differences_and_leave_the_norms() {
        let scratch = scratch("samples_average");
        let values = [1.0, 2.0, 6.0, 4.0, 5.0, 9.0, 1.0, 3.0];
        let every = against_zeros(&scratch, &values, 4);
        let sampled = |samples: u32| {
            let mut request = asked(&scratch);
            request.profile.samples = samples;
            difference(&request).expect("the runs can be compared")
        };
        let uneven = sampled(3);
        assert_eq!(bits(&uneven.profile.values), bits(&[1.5, 5.0, 13.0 / 3.0]), "the averages");
        assert_eq!(uneven.norms, every.norms, "over every cell");
        let request = ProfileRequest { samples: 3, ..asked(&scratch).profile };
        let run_profile = request::profile(&request).expect("the run answers");
        assert_eq!(bits(&uneven.profile.edges), bits(&run_profile.edges), "a profile's edges");
        assert_eq!(uneven.profile.request, request, "the request it answers");
        // The other run is 0, so the samples are those of the run's own profile at every count.
        for samples in 1..=8 {
            let own = request::profile(&ProfileRequest { samples, ..request.clone() });
            let dealt = own.expect("the run answers");
            let answer = sampled(samples).profile;
            assert_eq!(bits(&answer.edges), bits(&dealt.edges), "{samples} samples: the edges");
            assert_eq!(bits(&answer.values), bits(&dealt.values), "{samples} samples: the values");
        }

        let half = f64::EPSILON / 2.0;
        let _: Difference = against_zeros(&scratch, &[1.0, half, half, 0.0], 2);
        assert_eq!(bits(&sampled(1).profile.values), bits(&[0.25]), "block by block");
        // Three cells from cell 3 on: blocks of 4 hold 1 of them and then 2, whose partials are 1
        // and 2a, and blocks of 5 hold 2 and then 1, whose partials are 1 + a, rounded to 1, and a.
        for (block_cells, total) in [(4, 1.0 + f64::EPSILON), (5, 1.0)] {
            let blocks = CellCount::new(block_cells);
            let sum = tree_sum(&[1.0, half, half], CellIndex::new(3), blocks);
            assert_eq!(sum.to_bits(), f64::to_bits(total), "blocks of {block_cells}");
        }
        let mut none = asked(&scratch);
        none.profile.samples = 0;
        assert!(refusal(&none).contains("0 samples"), "no sample is refused");
    }

    // Goal: what a request may get wrong is an error, not a panic, and names what is missing: the
    // other run, its output, or a producer for the run; and so is a difference that overflows, or
    // whose square would.
    #[test]
    fn what_cannot_be_compared_is_an_error() {
        let scratch = scratch("what_cannot");
        let sound = Written::new(Values::F64(&[1.0, 2.0]));
        write_run(&scratch, "one", &sound);
        assert!(refusal(&asked(&scratch)).contains("two"), "no such run");
        write_run(&scratch, "two", &Written { name: "cast", ..sound });
        assert!(refusal(&asked(&scratch)).contains("no finished output \"field\""), "no output");
        let exact = DifferenceRequest { against: Against::Producer, ..asked(&scratch) };
        let message = refusal(&exact);
        assert!(message.contains("no exact solution to compare"), "{message}");
        assert!(message.contains("`mesh.boundary`"), "the producer's own reason: {message}");
        for large in [f64::MAX, 1.0e160] {
            write_run(&scratch, "one", &Written::new(Values::F64(&[0.0, large])));
            write_run(&scratch, "two", &Written::new(Values::F64(&[0.0, -large])));
            let overflow = refusal(&asked(&scratch));
            assert!(overflow.contains("in cell 1 is "), "{large:e}: {overflow}");
            assert!(overflow.contains("too large to square"), "{large:e}: {overflow}");
        }
    }

    // Goal: an error in reading either run, or in choosing the producer, is an error of the
    // comparison, not a panic. Method: an output time that the run lacks, a variable that only the
    // other run lacks, and a shock tube of another gas than the exact solution's.
    #[test]
    fn what_cannot_be_read_or_produced_is_an_error() {
        let scratch = scratch("what_cannot_be_read");
        let edit = |run: &str, old: &str, new: &str| {
            let index = scratch.0.join(run).join("field").join("000000.ndf").join(INDEX_FILE);
            let text = fs::read_to_string(&index).expect("the index can be read");
            assert_eq!(text.matches(old).count(), 1, "the index holds {old:?} once");
            fs::write(&index, text.replace(old, new)).expect("the index can be written");
        };
        let sound = Written::new(Values::F64(&[1.0, 2.0]));
        write_run(&scratch, "one", &sound);
        write_run(&scratch, "two", &sound);
        let mut absent = asked(&scratch);
        absent.profile.number = 3;
        let lacking = refusal(&absent);
        assert!(lacking.contains("000003.ndf"), "the output time is named: {lacking}");
        edit("two", "[variable.density]", "[variable.u]");
        let message = refusal(&asked(&scratch));
        assert!(message.contains("cannot compare"), "the other run: {message}");
        assert!(message.contains("density"), "the variable is named: {message}");
        write_sod(&scratch, "one", SodRun { cells: 16, time: 0.25, error: 0.0 });
        edit("one", "\neuler.gamma = 1.4e0\n", "\neuler.gamma = 1.5e0\n");
        let other_gas =
            refusal(&DifferenceRequest { against: Against::Producer, ..asked(&scratch) });
        assert!(other_gas.contains("`euler.gamma` is 1.5"), "the producer's reason: {other_gas}");
    }

    // Goal: the largest difference that is squared is the one whose square, summed over the cells,
    // is half of the largest finite value. Method: on two cells that is M = √(f64::MAX / 4), where
    // f64::MAX / 4 = 2¹⁰²²(1 − 2⁻⁵³), so M is just below 2⁵¹¹(1 − 2⁻⁵⁴) and rounds to the last
    // double before 2⁵¹¹. That one is compared, and 2⁵¹¹ is refused.
    #[test]
    fn the_largest_difference_leaves_room_for_the_sum_of_squares() {
        let scratch = scratch("the_largest_difference");
        // An exponent is stored with 1023 added to it, above the 52 bits of the fraction.
        let beyond = f64::from_bits((1023 + 511) << 52);
        let largest = against_zeros(&scratch, &[0.0, beyond.next_down()], 2).norms.largest;
        assert_eq!(largest.to_bits(), beyond.next_down().to_bits(), "it is compared");
        write_run(&scratch, "one", &Written::new(Values::F64(&[0.0, beyond])));
        let message = refusal(&asked(&scratch));
        assert!(message.contains("the difference in cell 1 is "), "{message}");
    }

    // Goal: against its producer, a run is compared with the exact averages at the run's own time,
    // which the answer says are exact, and the JSON holds the norms and the differences. Method:
    // the pulse [0.25, 0.5) moved by 0.25 onto cells 4 and 5 of 8, stored with one cell too high
    // by 0.5, whose norms by hand are 1/16, √(1/32) and 1/2.
    #[test]
    fn a_run_is_compared_with_its_exact_solution() {
        let scratch = scratch("a_run_is_compared");
        let mut values = [0.0; 8];
        values[4..6].copy_from_slice(&[1.5, 1.0]);
        write_run(&scratch, "one", &Written { time: 0.25, ..Written::new(Values::F64(&values)) });
        let index = scratch.0.join("one").join("field").join("000000.ndf").join(INDEX_FILE);
        let mut text = fs::read_to_string(&index).expect("the index can be read");
        let parameters = "\n[problem.parameters]\nmesh.boundary = \"periodic\"\n\
                          advection.speed = 1e0\nadvection.profile = \"pulse\"\n\
                          advection.pulse_start = 2.5e-1\nadvection.pulse_end = 5e-1\n\n[mesh]\n";
        for (old, new) in [("\n[mesh]\n", parameters), ("[variable.density]", "[variable.u]")] {
            assert_eq!(text.matches(old).count(), 1, "the index holds {old:?} once");
            text = text.replace(old, new);
        }
        fs::write(&index, text).expect("the index can be written");
        let mut request = asked(&scratch);
        request.against = Against::Producer;
        request.profile.variable = "u".into();
        let answer = difference(&request).expect("the advection producer covers the run");
        assert_eq!(answer.origin, Origin::Producer(Accuracy::Exact), "a closed formula");
        let expected = [0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0];
        assert_eq!(bits(&answer.profile.values), bits(&expected), "run minus exact");
        let Norms { mean, root_mean_square, largest } = answer.norms;
        let by_hand = [0.0625, math::sqrt(0.031_25), 0.5];
        assert_eq!(bits(&[mean, root_mean_square, largest]), bits(&by_hand), "by hand");

        let written = json::parse(&answer.json()).expect("the answer is JSON");
        let against = written.get("against").expect("what it was compared against");
        let accuracy = against.get("accuracy").and_then(json::Value::as_str);
        assert_eq!(accuracy, Some("exact"), "how near the averages are");
        let norm = |key: &str| written.get("norms").and_then(|norms| norms.get(key)).cloned();
        let number = |value: f64| Some(json::Value::Number(format!("{value:e}")));
        for (key, value) in [("l1", mean), ("l2", root_mean_square), ("linf", largest)] {
            assert_eq!(norm(key), number(value), "{key}");
        }
        let hash = written.get("difference").and_then(|held| held.get("hash"));
        let expected_hash = answer.profile.hash();
        assert_eq!(hash.and_then(json::Value::as_str), Some(expected_hash.as_str()), "the hash");
    }

    // Goal: the JSON against another run names it, the number of its output and its precision.
    #[test]
    fn the_json_names_the_other_run() {
        let scratch = scratch("the_json_names");
        let answer = against_zeros(&scratch, &[1.0, 2.0], 1);
        let written = json::parse(&answer.json()).expect("the answer is JSON");
        let against = written.get("against").expect("what it was compared against");
        let text = |key: &str| against.get(key).and_then(json::Value::as_str);
        assert_eq!(text("run"), scratch.0.join("two").to_str(), "its directory");
        assert_eq!(text("precision"), Some("f64"), "its precision");
        assert_eq!(against.get("number"), Some(&json::Value::Number("0".to_owned())), "its output");
    }

    // Goal: a run of an Euler shock tube is compared with its exact averages at the run's own time,
    // in the variable asked for. Method: Sod's problem at t = 1/4 on 16 cells, whose stored density
    // is `reference`'s but in cell 0, where the left state's 1 is too high by 1/2: the norms by
    // hand are 1/32, 1/8 and 1/2. The same run at t = 1/2, after its shock has left, is
    // refused.
    #[test]
    fn a_shock_tube_is_compared_with_its_exact_solution() {
        let scratch = scratch("a_shock_tube_is_compared");
        let error = 0.5;
        write_sod(&scratch, "one", SodRun { cells: 16, time: 0.25, error });
        let request = DifferenceRequest { against: Against::Producer, ..asked(&scratch) };
        let answer = difference(&request).expect("the Euler producer covers the run");
        assert_eq!(answer.origin, Origin::Producer(Accuracy::Exact), "a closed formula");
        let mut expected = [0.0; 16];
        expected[0] = error;
        assert_eq!(bits(&answer.profile.values), bits(&expected), "run minus exact");
        let Norms { mean, root_mean_square, largest } = answer.norms;
        assert_eq!(bits(&[mean, root_mean_square, largest]), bits(&[0.031_25, 0.125, 0.5]));

        write_sod(&scratch, "one", SodRun { cells: 16, time: 0.5, error });
        let message = refusal(&request);
        assert!(message.contains("no exact solution to compare"), "{message}");
        assert!(message.contains("a wave reaches a boundary at t = 0.285"), "{message}");
    }

    // Goal: the run's equation system chooses the producer, and a system without one is refused by
    // its name, with those that have one.
    #[test]
    fn a_system_without_a_producer_is_refused_by_name() {
        let scratch = scratch("a_system_without");
        write_run(&scratch, "one", &Written::new(Values::F64(&[1.0, 2.0])));
        let index = scratch.0.join("one").join("field").join("000000.ndf").join(INDEX_FILE);
        let text = fs::read_to_string(&index).expect("the index can be read");
        let other = text.replace("\nsystem = \"advection\"\n", "\nsystem = \"burgers\"\n");
        assert_ne!(other, text, "the system is another");
        fs::write(&index, other).expect("the index can be written");
        let request = DifferenceRequest { against: Against::Producer, ..asked(&scratch) };
        let message = refusal(&request);
        assert!(message.contains("`problem.system` is \"burgers\""), "{message}");
        assert!(message.contains("only \"advection\" and \"euler\""), "{message}");
    }
}
