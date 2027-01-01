//! Convergence: the error against the cell count N, with the fitted order (ADR-20261217-0004, point
//! 10).
//!
//! [`convergence`] takes runs of one problem at several resolutions, and the error of each against
//! its producer ([`crate::compare`]) at one time that all of them have, bit for bit. The order is
//! the p of the power law C · N⁻ᵖ that fits the errors best: minus the slope of the least-squares
//! line through log error against log N. So the runs are of a problem that has a producer: of
//! advection, or an Euler shock tube until its first wave reaches a boundary
//! ([`crate::producer`]).
//!
//! An order is that of one scheme. The runs' schemes are not compared, so runs of one problem with
//! different schemes are not refused, and the order fitted to them is that of neither: name runs of
//! one scheme.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail, ensure};
use base::index::CellCount;
use kernels::math;
use kernels::reduce::sum_compensated;
use ndf::index::{Coordinates, Description, Mesh};
use ndf::names::DirectoryName;
use ndf::read::Output;
use ndf::toml::echo;
use task_model::json;

use crate::compare::{self, Against, Difference, DifferenceRequest, Norms};
use crate::request::ProfileRequest;
use crate::run::Run;

/// The fewest resolutions that have an order.
const RESOLUTIONS_FEWEST: usize = 2;

// [`convergence`] merges equal neighbours only, which tells one resolution from more, but not two
// from three: 8, 16 and 8 cells stay three counts.
const _: () = assert!(RESOLUTIONS_FEWEST == 2, "merging neighbours only tells one from more");

/// A norm that an error is measured in, as [`Norms`] defines it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Norm {
    /// L1.
    Mean,
    /// L2.
    RootMeanSquare,
    /// L∞.
    Largest,
}

impl Norm {
    /// Every norm, in the order of [`Convergence::orders`].
    pub const ALL: [Self; 3] = [Self::Mean, Self::RootMeanSquare, Self::Largest];

    /// The norm's name, as a plot shows it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mean => "L1",
            Self::RootMeanSquare => "L2",
            Self::Largest => "L∞",
        }
    }

    /// The error in this norm.
    #[must_use]
    pub const fn error(self, norms: Norms) -> f64 {
        match self {
            Self::Mean => norms.mean,
            Self::RootMeanSquare => norms.root_mean_square,
            Self::Largest => norms.largest,
        }
    }
}

/// A request for the convergence of one variable at one time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvergenceRequest {
    /// The runs' directories.
    pub runs: Box<[PathBuf]>,
    /// The output's name, the same in every run.
    pub output: Box<str>,
    /// The number of the first run's output time. The others are taken at the same time, whatever
    /// its number there.
    pub number: u32,
    /// The variable's name.
    pub variable: Box<str>,
}

/// One run's error.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    /// The run's cells along its active axis, N.
    pub cells: CellCount,
    /// The run less its producer in every cell, with the norms.
    pub difference: Difference,
}

/// An error at a resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// The cells, N.
    pub cells: CellCount,
    /// The error, above zero.
    pub error: f64,
}

/// The answer to a [`ConvergenceRequest`].
#[derive(Clone, Debug, PartialEq)]
pub struct Convergence {
    /// The request it answers.
    pub request: ConvergenceRequest,
    /// The time of the errors.
    pub time: f64,
    /// Each run's error, from the fewest cells to the most; runs of equal cells are in the
    /// request's order.
    pub resolutions: Box<[Resolution]>,
    /// The fitted order in each norm, in the order of [`Norm::ALL`].
    pub orders: [f64; 3],
}

/// A run's output time and what its index says.
#[derive(Clone, Debug)]
struct Found<'request> {
    /// The run's directory.
    run: &'request Path,
    /// The number of the output time.
    number: u32,
    /// The index's description.
    description: Description,
}

/// Answers `request`.
///
/// # Errors
///
/// When the request names no run; when a run cannot be read, or does not have the output or the
/// time; when the runs are of different problems, or of fewer than two resolutions; when
/// [`compare::difference`] refuses a run, such as one that no producer accepts; or when a run's
/// error is 0 in a norm.
pub fn convergence(request: &ConvergenceRequest) -> anyhow::Result<Convergence> {
    let first = request.runs.first().context("a convergence needs runs: name at least two")?;
    let time = time_of(request, first)?;
    let found = request
        .runs
        .iter()
        .map(|run| find(request, run, time))
        .collect::<anyhow::Result<Box<[Found<'_>]>>>()?;
    for pair in found.windows(2) {
        let [one, other] = pair else { unreachable!("a window of two holds two") };
        refuse_other_problem(one, other)?;
    }
    let mut counts: Vec<u32> =
        found.iter().map(|run| cells_of(&run.description.mesh).value()).collect();
    // Only neighbours are merged, so one count is left exactly when all runs have the same.
    counts.dedup();
    ensure!(
        counts.len() >= RESOLUTIONS_FEWEST,
        "an order needs runs of at least {RESOLUTIONS_FEWEST} resolutions, and these have {}: \
         {counts:?} cells",
        counts.len()
    );
    let mut resolutions = found
        .iter()
        .map(|run| resolution(request, run))
        .collect::<anyhow::Result<Vec<Resolution>>>()?;
    resolutions.sort_by_key(|resolution| resolution.cells.value());
    let orders = Norm::ALL.map(|norm| fitted_order(&points(&resolutions, norm)));
    Ok(Convergence { request: request.clone(), time, resolutions: resolutions.into(), orders })
}

/// The time of the output time that `request` numbers in its first run, `first`.
fn time_of(request: &ConvergenceRequest, first: &Path) -> anyhow::Result<f64> {
    let run = Run::open(first)?;
    let listed = run
        .output(&request.output)
        .and_then(|output| output.times.iter().find(|held| held.number == request.number));
    let held = listed.with_context(|| {
        format!(
            "{} has no finished output time {} of {:?}",
            first.display(),
            request.number,
            request.output
        )
    })?;
    assert!(held.moment.time.is_finite(), "an output time is finite");
    Ok(held.moment.time)
}

/// The output time of `run` at `time`, bit for bit, in the output that `request` names.
fn find<'request>(
    request: &ConvergenceRequest,
    run: &'request Path,
    time: f64,
) -> anyhow::Result<Found<'request>> {
    let opened = Run::open(run)?;
    let same = opened.output(&request.output).and_then(|output| {
        output.times.iter().find(|held| held.moment.time.total_cmp(&time).is_eq())
    });
    let number = same
        .with_context(|| {
            format!(
                "{} has no finished output {:?} at t = {time:?}, and the viewer never interpolates \
                 in time: ask for a time that every run has",
                run.display(),
                request.output
            )
        })?
        .number;
    let directory = DirectoryName { number, suffix: "" }.to_string();
    let path = run.join(&*request.output).join(directory);
    // #[gamma::skip(try.propagate_to_unwrap, reason = "`Run::open` has just opened it")]
    let description = Output::open(&path)?.index.description;
    assert!(description.mesh.cells.iter().all(|&cells| cells > 0), "a mesh has cells");
    Ok(Found { run, number, description })
}

/// The cells of `mesh` along its active axis, the only one with more than one cell in a run that
/// [`compare::difference`] takes.
fn cells_of(mesh: &Mesh) -> CellCount {
    let [along_x, along_y, along_z] = mesh.cells;
    let cells = along_x.max(along_y).max(along_z);
    assert!(cells > 0, "a mesh has cells, got {:?}", mesh.cells);
    CellCount::new(cells)
}

/// Checks that `one` and `other` are runs of one problem: the same name, equation system,
/// parameters, domain and active axes. Their cells and blocks may differ. Their schemes are not
/// compared.
fn refuse_other_problem(one: &Found<'_>, other: &Found<'_>) -> anyhow::Result<()> {
    let (problem, second) = (&one.description.problem, &other.description.problem);
    let (mesh, second_mesh) = (&one.description.mesh, &other.description.mesh);
    // The only coordinate system, so the meshes have the same. With a second one these patterns
    // no longer compile, and runs that differ in it must be refused here.
    let Coordinates::Cartesian = mesh.coordinates;
    let Coordinates::Cartesian = second_mesh.coordinates;
    let parameter = problem
        .parameters
        .iter()
        .find(|held| !second.parameters.contains(held))
        .or_else(|| second.parameters.iter().find(|held| !problem.parameters.contains(held)));
    let active = |cells: [u32; 3]| cells.map(|along| along > 1);
    let differs = if problem.name != second.name {
        "`problem.name`".to_owned()
    } else if problem.system != second.system {
        "`problem.system`".to_owned()
    } else if let Some(held) = parameter {
        format!("`{}`", echo(&held.name))
    } else if (mesh.lower, mesh.upper) != (second_mesh.lower, second_mesh.upper) {
        "the domain".to_owned()
    } else if active(mesh.cells) != active(second_mesh.cells) {
        "the axis that the cells lie along".to_owned()
    } else {
        return Ok(());
    };
    bail!(
        "an order needs runs of one problem, and {} and {} differ in {differs}",
        one.run.display(),
        other.run.display()
    )
}

/// The error of `found` against its producer.
///
/// # Errors
///
/// [`compare::difference`] refuses the run, or its error is 0 in a norm.
fn resolution(request: &ConvergenceRequest, found: &Found<'_>) -> anyhow::Result<Resolution> {
    let difference = compare::difference(&DifferenceRequest {
        profile: ProfileRequest {
            run: found.run.to_path_buf(),
            output: request.output.clone(),
            number: found.number,
            variable: request.variable.clone(),
            samples: u32::MAX,
        },
        against: Against::Producer,
    })?;
    let cells = CellCount::from_usize(difference.profile.values.len());
    assert_eq!(cells, cells_of(&found.description.mesh), "a value in every cell");
    for norm in Norm::ALL {
        ensure!(
            norm.error(difference.norms) > 0.0,
            "the {} error of {} is 0, which has no logarithm: leave the run out",
            norm.name(),
            found.run.display()
        );
    }
    Ok(Resolution { cells, difference })
}

/// The errors of `resolutions` in `norm`, in their order.
fn points(resolutions: &[Resolution], norm: Norm) -> Box<[Point]> {
    assert!(!resolutions.is_empty(), "a convergence has resolutions");
    resolutions
        .iter()
        .map(|each| Point { cells: each.cells, error: norm.error(each.difference.norms) })
        .collect()
}

/// The order p of the least-squares line through log error against log N: minus its slope,
/// Σ(x − x̄)(y − ȳ) / Σ(x − x̄)². `points` hold at least two different N.
fn fitted_order(points: &[Point]) -> f64 {
    assert!(points.len() >= RESOLUTIONS_FEWEST, "an order needs two points, got {points:?}");
    let count = f64::from(CellCount::from_usize(points.len()).value());
    let centred = |logarithms: Box<[f64]>| -> Box<[f64]> {
        let mean = sum_compensated(&logarithms) / count;
        logarithms.iter().map(|logarithm| logarithm - mean).collect()
    };
    let across =
        centred(points.iter().map(|point| math::log(f64::from(point.cells.value()))).collect());
    let upward = centred(points.iter().map(|point| math::log(point.error)).collect());
    let products: Box<[f64]> =
        across.iter().zip(&upward).map(|(along, rise)| along * rise).collect();
    let squares: Box<[f64]> = across.iter().map(|along| along * along).collect();
    let spread = sum_compensated(&squares);
    assert!(spread > 0.0, "an order needs two different resolutions, got {points:?}");
    let order = -(sum_compensated(&products) / spread);
    assert!(order.is_finite(), "an order is finite, got {order}");
    order
}

impl Convergence {
    /// The errors in `norm`, from the fewest cells to the most.
    #[must_use]
    pub fn points(&self, norm: Norm) -> Box<[Point]> {
        points(&self.resolutions, norm)
    }

    /// The answer as one JSON object: the time, the fitted orders, and each run's cells and norms
    /// with the hash of its difference in every cell ([`crate::request::Profile::hash`]).
    #[must_use]
    pub fn json(&self) -> String {
        let runs: Vec<String> = self
            .resolutions
            .iter()
            .map(|Resolution { cells, difference }| {
                let Norms { mean, root_mean_square, largest } = difference.norms;
                let ProfileRequest { run, number, .. } = &difference.profile.request;
                format!(
                    "{{\"run\": {}, \"number\": {number}, \"cells\": {}, \"norms\": \
                     {{\"l1\": {mean:e}, \"l2\": {root_mean_square:e}, \"linf\": {largest:e}}}, \
                     \"hash\": {}}}",
                    json::quote(&run.to_string_lossy()),
                    cells.value(),
                    json::quote(&difference.profile.hash())
                )
            })
            .collect();
        assert!(runs.len() >= RESOLUTIONS_FEWEST, "an answer holds the runs");
        let [mean, root_mean_square, largest] = self.orders;
        let text = format!(
            "{{\"output\": {}, \"variable\": {}, \"time\": {:e}, \"orders\": {{\"l1\": {mean:e}, \
             \"l2\": {root_mean_square:e}, \"linf\": {largest:e}}}, \"runs\": [{}]}}",
            json::quote(&self.request.output),
            json::quote(&self.request.variable),
            self.time,
            runs.join(", ")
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
    use crate::run::support::{Scratch, SodRun, Written, description, scratch, write, write_sod};

    /// The pulse [0.25, 0.5) of speed 1, as the solver's advection example defines a problem.
    const PARAMETERS: &str = "\n[problem.parameters]\nmesh.boundary = \"periodic\"\n\
                              advection.speed = 1e0\nadvection.profile = \"pulse\"\n\
                              advection.pulse_start = 2.5e-1\nadvection.pulse_end = 5e-1\n\n\
                              [mesh]\n";

    /// Replaces the one `old` in the index of the output time `number` of `run` by `new`.
    fn reindex(scratch: &Scratch, (run, number): (&str, u32), (old, new): (&str, &str)) {
        let directory = scratch.0.join(run).join("field").join(format!("{number:06}.ndf"));
        let index = directory.join(INDEX_FILE);
        let text = fs::read_to_string(&index).expect("the index can be read");
        assert_eq!(text.matches(old).count(), 1, "the index holds {old:?} once");
        fs::write(&index, text.replace(old, new)).expect("the index can be written");
    }

    /// Writes the output time `number` of the run named by its count of `cells`, at t = 0.25: the
    /// pulse's exact averages, 1 on [0.5, 0.75), with the first cell too high by `error`.
    fn write_run(scratch: &Scratch, (cells, number): (u32, u32), error: f64) {
        assert!(cells.is_multiple_of(4), "the pulse's ends are edges of cells");
        let quarter = cells.div_euclid(4);
        let mut values: Vec<f64> = (0..cells)
            .map(|cell| if (2 * quarter..3 * quarter).contains(&cell) { 1.0 } else { 0.0 })
            .collect();
        values[0] = error;
        let run = cells.to_string();
        let directory = scratch.0.join(&run);
        fs::create_dir_all(&directory).expect("the run's directory can be created");
        let written = Written::new(Values::F64(&values));
        write(&directory, &Written { number, time: 0.25, ..written });
        reindex(scratch, (&run, number), ("\n[mesh]\n", PARAMETERS));
        reindex(scratch, (&run, number), ("[variable.density]", "[variable.u]"));
    }

    /// The request for the output time 0 of the first of `runs`, named by their counts of cells.
    fn asked(scratch: &Scratch, runs: &[u32]) -> ConvergenceRequest {
        ConvergenceRequest {
            runs: runs.iter().map(|cells| scratch.0.join(cells.to_string())).collect(),
            output: "field".into(),
            number: 0,
            variable: "u".into(),
        }
    }

    /// The whole chain of the error that refuses `request`.
    fn refusal(request: &ConvergenceRequest) -> String {
        format!("{:#}", convergence(request).expect_err("the request is refused"))
    }

    /// Whether two orders are equal but for the rounding of a few logarithms.
    ///
    /// # Symmetric
    ///
    /// The distance between two values is the same whichever comes first.
    fn is_near(one: f64, other: f64) -> bool {
        assert!(one.is_finite(), "an order is finite, got {one}");
        assert!(other.is_finite(), "an order is finite, got {other}");
        (one - other).abs() <= 1.0e-13
    }

    // Goal: the order fitted to errors C · N⁻ᵖ is p, and of errors that follow no power law it is
    // the least-squares line's, not that through the two ends. Method: the fit alone on powers of
    // two; then log₂ N = 0, 1, 2, 3 with log₂ error = 0, 0, 0, -1, whose slope by hand is
    // -1.5 / 5, where the ends alone give -1/3; then runs whose one wrong cell is off by 1/N, whose
    // norms are N⁻², N^-1.5 and N⁻¹, named out of order.
    #[test]
    fn the_fitted_order_of_exact_power_laws_is_their_exponent() {
        let fit = |errors: &[(u32, f64)]| {
            let points: Vec<Point> = errors
                .iter()
                .map(|&(cells, error)| Point { cells: CellCount::new(cells), error })
                .collect();
            fitted_order(&points)
        };
        let law = |cells: u32| 1.0 / f64::from(cells);
        let first = fit(&[8, 16, 32, 64].map(|cells| (cells, 3.0 * law(cells))));
        assert!(is_near(first, 1.0), "3 / N has the order 1, got {first}");
        let second = fit(&[8, 32].map(|cells| (cells, law(cells) * law(cells))));
        assert!(is_near(second, 2.0), "N^-2 has the order 2, got {second}");
        let none = fit(&[(8, 0.5), (16, 0.5)]);
        assert!(is_near(none, 0.0), "a constant error has the order 0, got {none}");
        let bent = fit(&[(1, 1.0), (2, 1.0), (4, 1.0), (8, 0.5)]);
        assert!(is_near(bent, 0.3), "the least-squares line has the order 0.3, got {bent}");

        let scratch = scratch("the_fitted_order");
        for cells in [8, 16, 32] {
            write_run(&scratch, (cells, 0), law(cells));
        }
        let answer = convergence(&asked(&scratch, &[32, 8, 16])).expect("three resolutions");
        for (order, expected) in answer.orders.into_iter().zip([2.0, 1.5, 1.0]) {
            assert!(is_near(order, expected), "the runs have the order {expected}, got {order}");
        }
        let expected =
            [8, 16, 32].map(|cells| Point { cells: CellCount::new(cells), error: law(cells) });
        assert_eq!(*answer.points(Norm::Largest), expected, "by their cells");
        assert_eq!(answer.time.to_bits(), 0.25_f64.to_bits(), "the runs' time");
    }

    // Goal: an order needs two resolutions, however many runs there are, and the refusal gives the
    // count. Method: no run, one run, and one run named twice, which is one resolution.
    #[test]
    fn fewer_than_two_resolutions_are_refused() {
        let scratch = scratch("fewer_than_two");
        write_run(&scratch, (8, 0), 0.5);
        assert!(refusal(&asked(&scratch, &[])).contains("name at least two"), "no run");
        for runs in [&[8][..], &[8, 8]] {
            let message = refusal(&asked(&scratch, runs));
            assert!(message.contains("at least 2 resolutions, and these have 1"), "{message}");
        }
    }

    // Goal: runs of different problems have no order, and the refusal names the two runs and what
    // differs: a parameter's value, a parameter that one lacks, the name, the equation system, the
    // domain, or the axis.
    #[test]
    fn runs_of_different_problems_are_refused() {
        let scratch = scratch("runs_of_different");
        for (old, new, named) in [
            ("advection.speed = 1e0", "advection.speed = 2e0", "`advection.speed`"),
            ("advection.speed = 1e0\n", "", "`advection.speed`"),
            ("[problem]\nname = \"advection\"", "[problem]\nname = \"other\"", "`problem.name`"),
            ("\nsystem = \"advection\"\n", "\nsystem = \"other\"\n", "`problem.system`"),
            ("\nupper.x = 1e0\n", "\nupper.x = 2e0\n", "the domain"),
            (
                "\ncells.x = 16\ncells.y = 1\ncells.z = 1\nblock_cells.x = 16\nblock_cells.y = 1\n",
                "\ncells.x = 1\ncells.y = 16\ncells.z = 1\nblock_cells.x = 1\nblock_cells.y = 16\n",
                "the axis that the cells lie along",
            ),
        ] {
            write_run(&scratch, (8, 0), 0.5);
            write_run(&scratch, (16, 0), 0.25);
            assert!(convergence(&asked(&scratch, &[8, 16])).is_ok(), "one problem");
            reindex(&scratch, ("16", 0), (old, new));
            for runs in [[8, 16], [16, 8]] {
                let message = refusal(&asked(&scratch, &runs));
                assert!(message.contains(&format!("differ in {named}")), "{message}");
                let [one, other] = runs.map(|cells| scratch.0.join(cells.to_string()));
                let named_runs = format!("{} and {} differ", one.display(), other.display());
                assert!(message.contains(&named_runs), "{message}");
            }
        }
    }

    // Goal: an axis of two cells, the fewest that a run can lie along, is active. Method: two
    // cells along x are of one problem with eight along x, and not with two along y.
    #[test]
    fn two_cells_make_an_axis_active() {
        let found = |run: &'static str, cells: [u32; 3]| {
            let values = Values::F64(&[0.0; 2]);
            let written = Written { cells, block_cells: cells, ..Written::new(values) };
            Found { run: Path::new(run), number: 0, description: description(&written) }
        };
        let coarse = found("coarse", [2, 1, 1]);
        let compared = refuse_other_problem(&coarse, &found("fine", [8, 1, 1]));
        assert!(compared.is_ok(), "both lie along x: {compared:?}");
        let refused = refuse_other_problem(&coarse, &found("turned", [1, 2, 1]));
        let message = refused.expect_err("one lies along y").to_string();
        assert!(message.ends_with("differ in the axis that the cells lie along"), "{message}");
    }

    // Goal: a run that cannot be read is an error that names it, not a panic. Method: a run that
    // is not there, as the first and as the second.
    #[test]
    fn a_run_that_cannot_be_read_is_an_error() {
        let scratch = scratch("a_run_that_cannot");
        write_run(&scratch, (8, 0), 0.5);
        let name = |cells: &str| scratch.0.join(cells).display().to_string();
        for runs in [[16, 8], [8, 16]] {
            let message = refusal(&asked(&scratch, &runs));
            assert!(message.contains(&name("16")), "{runs:?}: {message}");
        }
    }

    // Goal: a run whose error is exactly 0 is refused by its name, before its logarithm is taken.
    #[test]
    fn a_run_whose_error_is_zero_is_refused_by_name() {
        let scratch = scratch("a_run_whose_error");
        write_run(&scratch, (8, 0), 0.5);
        write_run(&scratch, (16, 0), 0.0);
        let message = refusal(&asked(&scratch, &[8, 16]));
        let run = scratch.0.join("16");
        let expected = format!("the L1 error of {} is 0", run.display());
        assert!(message.contains(&expected), "{message}");
    }

    // Goal: the errors are at one time that every run has, found by its value and not its number;
    // a run without it is refused by name, and so is a number that the first run lacks.
    #[test]
    fn a_time_that_a_run_lacks_is_refused() {
        let scratch = scratch("a_time_that");
        write_run(&scratch, (8, 0), 0.5);
        write_run(&scratch, (16, 3), 0.25);
        let answer = convergence(&asked(&scratch, &[8, 16])).expect("both have t = 0.25");
        assert_eq!(answer.resolutions[1].difference.profile.request.number, 3, "its own number");
        let missing = refusal(&asked(&scratch, &[16, 8]));
        assert!(missing.contains("no finished output time 0"), "{missing}");
        reindex(&scratch, ("16", 3), ("\ntime = 2.5e-1\n", "\ntime = 5e-1\n"));
        let message = refusal(&asked(&scratch, &[8, 16]));
        assert!(message.contains("16 has no finished output \"field\" at t = 0.25"), "{message}");
    }

    // Goal: the JSON holds the orders, and each run's cells, norms and the hash of its difference.
    #[test]
    fn the_json_holds_the_orders_and_the_errors() {
        let scratch = scratch("the_json_holds");
        write_run(&scratch, (8, 0), 0.5);
        write_run(&scratch, (16, 0), 0.25);
        let answer = convergence(&asked(&scratch, &[8, 16])).expect("two resolutions");
        let written = json::parse(&answer.json()).expect("the answer is JSON");
        let number = |value: f64| Some(json::Value::Number(format!("{value:e}")));
        let order = written.get("orders").and_then(|orders| orders.get("linf"));
        assert_eq!(order.cloned(), number(answer.orders[2]), "the order in L∞");
        let runs = written.get("runs").and_then(json::Value::as_array).expect("the runs");
        assert_eq!(runs.len(), 2, "each run");
        let fine = answer.resolutions[1].difference.profile.hash();
        assert_eq!(runs[1].get("hash").and_then(json::Value::as_str), Some(&*fine), "its hash");
        assert_eq!(runs[1].get("cells"), Some(&json::Value::Number("16".to_owned())), "its cells");
        let error = runs[1].get("norms").and_then(|norms| norms.get("linf"));
        assert_eq!(error.cloned(), number(0.25), "its error");
    }

    // Goal: runs of an Euler shock tube have an order, each error against the exact solution at the
    // runs' time; and once a wave has reached a boundary they have none, with the reason. Method:
    // Sod's density at t = 1/4, exact but in cell 0, where the left state's 1 is too high by 1/N,
    // so that the norms are N⁻², N^-1.5 and N⁻¹; then the same runs at t = 1/2.
    #[test]
    fn runs_of_a_shock_tube_have_an_order_until_a_wave_arrives() {
        let scratch = scratch("runs_of_a_shock_tube");
        let write_all = |time: f64| {
            for cells in [16, 32, 64] {
                let error = 1.0 / f64::from(cells);
                write_sod(&scratch, &cells.to_string(), SodRun { cells, time, error });
            }
        };
        write_all(0.25);
        let request =
            ConvergenceRequest { variable: "density".into(), ..asked(&scratch, &[64, 16, 32]) };
        let answer = convergence(&request).expect("three resolutions");
        for (order, expected) in answer.orders.into_iter().zip([2.0, 1.5, 1.0]) {
            assert!(is_near(order, expected), "the runs have the order {expected}, got {order}");
        }
        write_all(0.5);
        let message = refusal(&request);
        assert!(message.contains("a wave reaches a boundary at t = 0.285"), "{message}");
    }
}
