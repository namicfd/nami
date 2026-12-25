//! The example problem `shallow`, `solver::shallow`, driven in process through
//! `solver::cli::execute_compiled`, as the example's `main` runs it.
//!
//! [`DAM_BREAK`], [`LAKE`] and [`STEADY`] are copies of the configurations of the three canonical
//! problems of the determinism hash that run this example, `shallow-hydrostatic-hlle-dam-break-x`,
//! `shallow-hydrostatic-llf-lake-x` and `shallow-steady-flow-x` (`xtask/src/determinism.rs`,
//! `PROBLEMS`): a change of one there belongs here too. The hash pins the bits of their outputs.
//! These tests check what the bits mean. The dam break is the sheared one of
//! `reference::shallow_water`, whose public check judges its last output. The lake is held to
//! `reference`'s bound on the rounding of a lake at rest. The steady flow starts from `reference`'s
//! averages; donor cell has no public ceiling on it, so the ceiling is applied to the same
//! configuration with a scheme of order 2, as it is to the shear wave, which no canonical problem
//! runs.

use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use kernels::math;
use reference::combinations::{Combination, lookup};
use reference::contract::{Properties, ShallowWaterInitial, ShallowWaterVariable};
use reference::shallow_water::smooth::{SmoothRun, SmoothWave, error_ceiling_on_averages};
use reference::shallow_water::{RiemannProblem, RiemannSolver, Run, moved_correctly_on_averages};
use reference::thresholds::{COURANT_NUMBER, SHALLOW_WATER_LAKE_ROUNDING};
use solver::cli::{
    CLI_KEYS, Compiled as _, FileSystem, KEY_INTEGRATOR, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER,
    Outlets, Status, execute_compiled,
};
use solver::config::{Config, Input, Key};
use solver::output::{self, Output};
use solver::shallow::{Combinations, KEY_GRAVITY};
use solver::time_loop::{KEY_COURANT, KEY_END, SOLVER_KEYS};

/// The canonical problem `shallow-hydrostatic-hlle-dam-break-x`: the sheared dam break with PLM,
/// the MC limiter, hydrostatic HLLE and SSP-RK2.
const DAM_BREAK: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                         boundary = \"outflow\"\n\
                         [time]\ncourant = 0.45\nend = 0.1\n\
                         [memory]\nbudget_bytes = 1048576\n\
                         [output.restart]\nkind = \"checkpoint\"\n\
                         time_interval = 0.05\n\
                         [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                         [scheme]\nreconstruction = \"PLM MC\"\n\
                         riemann_solver = \"hydrostatic HLLE\"\n\
                         integrator = \"SSP-RK2\"\n\
                         [shallow]\ngravity = 9.8\nprofile = \"dam break\"\njump = 0.5\n\
                         left_depth = 1.0\nleft_u = 0.0\nleft_v = 0.5\n\
                         right_depth = 0.7\nright_u = 0.0\nright_v = -0.25\n";

/// The canonical problem `shallow-hydrostatic-llf-lake-x`: the lake at rest over a bump with PLM,
/// van Leer's limiter, hydrostatic LLF and SSP-RK3.
const LAKE: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                    boundary = \"periodic\"\n\
                    [time]\ncourant = 0.45\nend = 0.25\n\
                    [memory]\nbudget_bytes = 1048576\n\
                    [output.restart]\nkind = \"checkpoint\"\n\
                    time_interval = 0.125\n\
                    [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                    [scheme]\nreconstruction = \"PLM van Leer\"\n\
                    riemann_solver = \"hydrostatic LLF\"\n\
                    integrator = \"SSP-RK3\"\n\
                    [shallow]\ngravity = 9.8\nprofile = \"lake over a bump\"\njump = 0.5\n\
                    left_depth = 1.0\nleft_u = 0.0\nleft_v = 0.5\n\
                    right_depth = 0.7\nright_u = 0.0\nright_v = -0.25\n";

/// The canonical problem `shallow-steady-flow-x`: the steady flow over a bump with donor cell,
/// hydrostatic HLLE and forward Euler.
const STEADY: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                      boundary = \"periodic\"\n\
                      [time]\ncourant = 0.45\nend = 0.25\n\
                      [memory]\nbudget_bytes = 1048576\n\
                      [output.restart]\nkind = \"checkpoint\"\n\
                      time_interval = 0.125\n\
                      [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                      [scheme]\nreconstruction = \"donor cell\"\n\
                      riemann_solver = \"hydrostatic HLLE\"\n\
                      integrator = \"forward Euler\"\n\
                      [shallow]\ngravity = 9.8\nprofile = \"steady flow\"\njump = 0.5\n\
                      left_depth = 1.0\nleft_u = 0.0\nleft_v = 0.5\n\
                      right_depth = 0.7\nright_u = 0.0\nright_v = -0.25\n";

/// What turns [`STEADY`] into the shear wave.
const SHEAR: &str = "shallow.profile=\"shear wave\"";

/// What gives [`STEADY`] a scheme of order 2.
const SECOND_ORDER: [&str; 2] =
    ["scheme.reconstruction=\"PLM MC\"", "scheme.integrator=\"SSP-RK2\""];

/// What turns [`DAM_BREAK`] into the dam break without a transverse velocity.
const UNSHEARED: [&str; 2] = ["shallow.left_v=0.0", "shallow.right_v=0.0"];

/// The number of the last checkpoint of each problem, whose outputs 0, 1 and 2 lie at time 0,
/// halfway and at the end time.
const LAST: u32 = 2;

/// The level η₀ of the surface of both lakes (`solver::shallow`, module doc).
const LAKE_LEVEL: f64 = 1.0;

/// How far an initial average may lie from `reference`'s, which computes it by another formula: a
/// few roundings of values of order 1.
const ROUNDING: f64 = 64.0 * f64::EPSILON;

/// A fresh, empty directory for one test, named after it and the process. Dropping it removes
/// the directory and all it holds.
struct Scratch(PathBuf);

impl Scratch {
    /// The scratch directory of the test `test`.
    fn new(test: &str) -> Self {
        assert!(!test.contains('/'), "a test's name is one path component: {test}");
        let name = format!("nami-shallow-example-{}-{test}", process::id());
        let directory = env::temp_dir().join(name);
        if directory.exists() {
            fs::remove_dir_all(&directory).expect("an old scratch directory can be removed");
        }
        fs::create_dir_all(&directory).expect("the scratch directory can be created");
        assert!(directory.is_dir(), "the directory exists: {}", directory.display());
        Self(directory)
    }

    /// The directory of the run `name`, which the run creates.
    fn run_directory(&self, name: &str) -> PathBuf {
        assert!(!name.is_empty(), "a run has a name");
        assert!(!name.contains('/'), "a run's name is one path component: {name}");
        self.0.join(name)
    }
}

impl Drop for Scratch {
    /// Removes the directory. A drop while a failing test unwinds cannot panic, so a removal
    /// that fails is reported on stderr.
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("cannot remove the scratch directory {}: {error}", self.0.display());
        }
    }
}

/// Runs `configuration` with the overrides `sets`, its outputs in `directory`, and returns the
/// status and stderr.
fn run(configuration: &str, directory: &Path, sets: &[&str]) -> (Status, String) {
    assert!(directory.is_absolute(), "the outputs go to a scratch directory");
    let file = directory.with_extension("toml");
    fs::write(&file, configuration).expect("the configuration is written");
    let path = file.to_str().expect("the path is UTF-8");
    let place = format!("run.directory={:?}", directory.to_str().expect("the path is UTF-8"));
    let mut arguments = vec!["run", path, "--set", &place];
    arguments.extend(sets.iter().flat_map(|set| ["--set", set]));
    let (mut report, mut errors) = (Vec::new(), Vec::new());
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
    let status = execute_compiled(Combinations, &arguments, outlets);
    let shown = String::from_utf8(errors).expect("stderr is UTF-8");
    assert_eq!(status == Status::Failure, !shown.is_empty(), "a failure, and only one: {shown}");
    (status, shown)
}

/// Runs `configuration` with `sets` to its end, which it must reach.
fn completed(configuration: &str, directory: &Path, sets: &[&str]) {
    let outcome = run(configuration, directory, sets);
    assert_eq!(outcome, (Status::Success, String::new()), "{}: the run ends", directory.display());
    assert!(directory.is_dir(), "the run wrote its outputs");
}

/// The checkpoint numbered `number` of the run in `directory`.
fn checkpoint(directory: &Path, number: u32) -> Output {
    let path = directory.join("restart").join(format!("{number:06}.ndf"));
    let read = output::read(&path);
    let held = read.unwrap_or_else(|error| panic!("{} reads back: {error}", path.display()));
    assert_eq!(held.blocks.len(), 1, "a run is one block");
    held
}

/// The averages of `held`, one row per variable in order along the active axis: the depth, the
/// momentum along that axis, that along the other horizontal axis, and the bed.
///
/// Those are the averages of the same problem along x, in the order of
/// [`ShallowWaterVariable::ALL`].
fn averages(held: &Output) -> [&[f64]; 4] {
    let block = held.blocks.first().expect("a run is one block");
    let cells = held.index.description.mesh.cells;
    let length = cells.iter().copied().max().expect("a mesh has three axes");
    assert_eq!(cells.iter().filter(|&&count| count > 1).count(), 1, "one axis is active");
    let rows: Vec<&[f64]> =
        block.chunks_exact(usize::try_from(length).expect("a u32 fits in usize")).collect();
    let [depth, along_x, along_y, bed] = rows[..] else {
        panic!("a state has four variables, not {}", rows.len());
    };
    match cells {
        [_, 1, 1] => [depth, along_x, along_y, bed],
        [1, _, 1] => [depth, along_y, along_x, bed],
        _ => panic!("shallow water runs along x or y, not on {cells:?} cells"),
    }
}

/// The bits of `rows`.
fn bits_of(rows: [&[f64]; 4]) -> [Vec<u64>; 4] {
    let bits = rows.map(|row| row.iter().map(|average| average.to_bits()).collect::<Vec<u64>>());
    assert!(bits.iter().all(|row| !row.is_empty()), "a run has cells");
    bits
}

/// `configuration` with `sets`, as the run parses it.
fn parsed(configuration: &str, sets: &[&str]) -> Config {
    let overrides = [&["run.directory=\"unused\""][..], sets].concat();
    let input = Input { file: "shallow.toml", text: configuration, overrides: &overrides };
    let config = Config::parse(input, Combinations::SCHEMA).expect("the configuration parses");
    assert_eq!(config.outputs().len(), 2, "the canonical problems have a checkpoint and a scalars");
    config
}

/// Fails unless `config` has the end time `end` and the Courant number of `reference`'s runs, and
/// `start`, its output at time 0, holds the averages that the run starts from, `initial`, up to
/// rounding, under the same gravity.
fn assert_starts_as(config: &Config, end: f64, start: &Output, initial: &ShallowWaterInitial) {
    for (key, expected) in
        [(KEY_COURANT, COURANT_NUMBER), (KEY_END, end), (KEY_GRAVITY, initial.gravity())]
    {
        let found = config.float(key.name);
        assert_eq!(found.to_bits(), expected.to_bits(), "{} = {found}, not {expected}", key.name);
    }
    assert_eq!(start.index.moment.time.to_bits(), 0.0_f64.to_bits(), "the output is the first");
    for (row, variable) in averages(start).into_iter().zip(ShallowWaterVariable::ALL) {
        let expected = initial.averages(variable);
        assert_eq!(row.len(), expected.len(), "the {variable} has the run's cells");
        for (cell, (found, exact)) in row.iter().zip(expected).enumerate() {
            let distance = (found - exact).abs();
            assert!(distance <= ROUNDING, "the {variable} of cell {cell}: {found}, not {exact}");
        }
    }
}

/// The row's properties and the Riemann solver of the combination that the `scheme` keys of
/// `config` choose.
fn row_of(config: &Config) -> (Properties, RiemannSolver) {
    let name = config.text(KEY_RIEMANN_SOLVER.name);
    let solver = match name {
        "hydrostatic LLF" => RiemannSolver::Llf,
        "hydrostatic HLLE" => RiemannSolver::Hlle,
        other => panic!("{other} is not a Riemann solver of a shallow water row"),
    };
    let combination = Combination {
        system: "Shallow",
        reconstruction: config.text(KEY_RECONSTRUCTION.name),
        riemann_solver: name,
        integrator: config.text(KEY_INTEGRATOR.name),
        coordinates: "Cartesian",
        boundaries: "periodic and outflow",
    };
    assert!(!combination.reconstruction.is_empty(), "the configuration names a reconstruction");
    assert!(!combination.integrator.is_empty(), "the configuration names an integrator");
    let properties = lookup(&combination).unwrap_or_else(|missing| panic!("{missing}"));
    (properties, solver)
}

/// The keys of the example's configuration that are not the solver's or the command line's: the
/// `scheme` keys and the problem's own.
fn own_keys() -> Vec<Key> {
    let others = [&SOLVER_KEYS[..], &CLI_KEYS[..]].concat();
    let own: Vec<Key> = Combinations::SCHEMA
        .iter()
        .filter(|key| !others.iter().any(|other| other.name == key.name))
        .copied()
        .collect();
    assert_eq!(own.len(), 3 + 9, "the three `scheme` keys and the problem's nine");
    own
}

// Goal: no key of the example has a default, and none is ignored. A configuration that lacks one
// of its `scheme` keys or of the problem's keys, each in turn, or that adds an unknown key to
// either table, is refused with one `ERROR` line that names the key, and writes nothing.
#[test]
fn a_missing_or_unknown_key_is_refused_with_its_name() {
    let scratch = Scratch::new("keys");
    let mut cases: Vec<(String, String)> = Vec::new();
    for key in own_keys() {
        let (_, entry) = key.name.rsplit_once('.').expect("a key lies in a table");
        let start = format!("{entry} = ");
        let is_kept = |line: &&str| !line.starts_with(&start);
        let kept: Vec<&str> = DAM_BREAK.lines().filter(is_kept).collect();
        assert_eq!(kept.len() + 1, DAM_BREAK.lines().count(), "{}: one line removed", key.name);
        cases.push((key.name.to_owned(), kept.join("\n") + "\n"));
    }
    for (table, name) in [("[scheme]\n", "scheme.limiter"), ("[shallow]\n", "shallow.friction")] {
        let (_, entry) = name.split_once('.').expect("a key lies in a table");
        let added = DAM_BREAK.replacen(table, &format!("{table}{entry} = 1.0\n"), 1);
        assert_ne!(added, DAM_BREAK, "{name} is added");
        cases.push((name.to_owned(), added));
    }
    let directory = scratch.run_directory("refused");
    for (name, configuration) in &cases {
        let (status, errors) = run(configuration, &directory, &[]);
        assert_eq!(status, Status::Failure, "{name}: the run is refused");
        assert!(errors.starts_with("ERROR "), "{name}: {errors}");
        assert!(errors.contains(&format!("`{name}`")), "the error names {name}: {errors}");
        assert_eq!(errors.lines().count(), 1, "{name}: one line: {errors}");
        assert!(!directory.exists(), "{name}: nothing is written");
    }
}

/// Fails unless [`DAM_BREAK`] with `sets` is refused with one `ERROR` line that holds `expected`,
/// and writes nothing to `directory`.
fn assert_refused(directory: &Path, sets: &[&str], expected: &str) {
    assert!(!expected.is_empty(), "the error says something");
    let (status, errors) = run(DAM_BREAK, directory, sets);
    assert_eq!(status, Status::Failure, "{sets:?}: the run is refused");
    assert!(errors.starts_with("ERROR "), "{sets:?}: {errors}");
    assert!(errors.contains(expected), "{sets:?}: the error has {expected:?}: {errors}");
    assert_eq!(errors.lines().count(), 1, "{sets:?}: one line: {errors}");
    assert!(!directory.exists(), "{sets:?}: nothing is written");
}

// Goal: a gravity that is not positive is a configuration error, one `ERROR` line that names the
// key and its value, and nothing is written.
#[test]
fn a_gravity_that_is_not_positive_is_refused_with_its_key() {
    let scratch = Scratch::new("gravity");
    let directory = scratch.run_directory("refused");
    for (gravity, shown) in [("0.0", "0e0"), ("-0.0", "-0e0"), ("-9.8", "-9.8e0")] {
        let set = format!("shallow.gravity={gravity}");
        let expected = format!("shallow.gravity = {shown} is not a positive value");
        assert_refused(&directory, &[&set], &expected);
    }
}

// Goal: z is the vertical, so a run along it is refused with the key that makes it active, and not
// with a panic.
#[test]
fn an_active_z_axis_is_refused_with_its_key() {
    let scratch = Scratch::new("vertical");
    let directory = scratch.run_directory("refused");
    let expected = "mesh.cells_z = 64 makes an axis active that ShallowWater does not run along";
    assert_refused(&directory, &["mesh.cells_x=1", "mesh.cells_z=64"], expected);
}

// Goal: the `scheme` keys choose the combination that runs. Two configurations of the dam break
// that differ only in those keys run the two combinations that they name, as every output's index
// records them with the names of the variables, from the same initial averages to different ones.
#[test]
fn run_selects_the_combination_from_the_scheme_keys() {
    let scratch = Scratch::new("selection");
    let donor_cell = [
        "scheme.reconstruction=\"donor cell\"",
        "scheme.riemann_solver=\"hydrostatic LLF\"",
        "scheme.integrator=\"forward Euler\"",
    ];
    let cases: [(&str, &[&str], &str); 2] = [
        ("plm", &[], "ShallowWaterPlmMcHlleSspRk2"),
        ("donor-cell", &donor_cell, "ShallowWaterDonorCellLlf"),
    ];
    let mut ends = Vec::new();
    for (name, sets, combination) in cases {
        let directory = scratch.run_directory(name);
        completed(DAM_BREAK, &directory, sets);
        for number in 0..=LAST {
            let description = &checkpoint(&directory, number).index.description;
            let recorded = &description.build.combination;
            assert!(recorded.contains(combination), "{name}, output {number}: {recorded}");
            let problem = &description.problem;
            assert_eq!((&*problem.name, &*problem.system), ("shallow", "shallow"), "{name}");
            let names: Vec<&str> = description.variables.iter().map(|one| &*one.name).collect();
            assert_eq!(names, ["h", "hu", "hv", "b"], "{name}: the variables");
        }
        ends.push([0, LAST].map(|number| bits_of(averages(&checkpoint(&directory, number)))));
    }
    let [[start_first, end_first], [start_second, end_second]] = &ends[..] else {
        panic!("two configurations ran, not {}", ends.len());
    };
    assert_eq!(start_first, start_second, "both start from the same averages");
    assert_ne!(end_first, end_second, "the two combinations give other averages");
}

// Goal: the canonical dam break reaches the exact solution, with its transverse velocities and
// without. Its configuration is one of `reference`'s runs, and its last output passes the
// moved-correctly check. The check can fail: the initial averages do, as an output that a run never
// advanced would.
#[test]
fn the_dam_break_moves_correctly() {
    let scratch = Scratch::new("dam-break");
    let sheared: (RiemannProblem, &[&str]) = (RiemannProblem::ShearedDamBreak, &[]);
    for (problem, sets) in [sheared, (RiemannProblem::DamBreak, &UNSHEARED)] {
        let label = problem.label();
        let reference_run = Run::new(problem, 64);
        let directory = scratch.run_directory(&label.replace(' ', "-"));
        completed(DAM_BREAK, &directory, sets);

        let (start, end) = (checkpoint(&directory, 0), checkpoint(&directory, LAST));
        let (config, end_time) = (parsed(DAM_BREAK, sets), reference_run.end_time());
        assert_starts_as(&config, end_time, &start, &reference_run.initial());
        let time = end.index.moment.time;
        assert_eq!(time.to_bits(), end_time.to_bits(), "{label}: the last output");
        if let Err(failure) = moved_correctly_on_averages(reference_run, averages(&end)) {
            panic!("{failure}");
        }
        let unmoved = moved_correctly_on_averages(reference_run, averages(&start));
        assert!(unmoved.is_err(), "{label}: the initial averages fail the check");
    }
}

/// How far `held`, an output of a lake under the gravity `gravity`, is from rest: the largest
/// |h + b − η₀|/η₀ and |hu|/(η₀ √(gη₀)), over both momenta, as `reference`'s check measures it.
fn unrest(held: &Output, gravity: f64) -> f64 {
    assert!(gravity > 0.0, "the gravity is positive: {gravity}");
    let [depth, along, across, bed] = averages(held);
    let surface = depth.iter().zip(bed).map(|(height, floor)| height + floor - LAKE_LEVEL);
    let speed = math::sqrt(gravity * LAKE_LEVEL);
    let motion = along.iter().chain(across).map(|momentum| momentum / speed);
    let distances = surface.chain(motion).map(|value| value.abs() / LAKE_LEVEL);
    distances.fold(0.0, |largest, distance| {
        assert!(distance.is_finite(), "every average is finite");
        math::max(largest, distance)
    })
}

// Goal: the lake stays at rest over the bump and over the step. Each output of the canonical run,
// and of the same run over the step, lies within `reference`'s bound on the rounding of a lake, a
// number of units per stage taken. The bed is not flat, so the bed's source is what holds the
// water: the bump rises to 3/8 and the block to 3/10. The bound can fail: with the dam break, whose
// level is not uniform, it does.
#[test]
fn the_lake_stays_at_rest_over_both_beds() {
    let scratch = Scratch::new("lake");
    let over_step = ["shallow.profile=\"lake over a step\""];
    let cases: [(&str, &[&str], f64); 2] = [("bump", &[], 0.37), ("step", &over_step, 0.299)];
    for (name, sets, least_height) in cases {
        let config = parsed(LAKE, sets);
        let gravity = config.float(KEY_GRAVITY.name);
        let (properties, _) = row_of(&config);
        assert!(properties.well_balanced, "{name}: the row claims a lake at rest");
        let stages = f64::from(properties.method.stages());
        let directory = scratch.run_directory(name);
        completed(LAKE, &directory, sets);
        for number in 0..=LAST {
            let held = checkpoint(&directory, number);
            let [_, _, _, bed] = averages(&held);
            let highest = bed.iter().copied().fold(0.0, math::max);
            assert!(highest > least_height, "{name}: the bed rises to {highest}");
            let steps = u32::try_from(held.index.moment.steps).expect("the run is short");
            assert_eq!(steps == 0, number == 0, "{name}: the run steps");
            // The first output has the rounding of the averages alone, one unit of a sum of 1.
            let allowed = SHALLOW_WATER_LAKE_ROUNDING * stages * f64::from(steps.max(1));
            let largest = unrest(&held, gravity);
            assert!(largest <= allowed, "{name}, output {number}: {largest:e} above {allowed:e}");
        }
        let end = checkpoint(&directory, LAST).index.moment.time;
        assert_eq!(end.to_bits(), 0.25_f64.to_bits(), "{name}: the last output's time");
    }
    let moving = scratch.run_directory("moving");
    completed(LAKE, &moving, &["shallow.profile=\"dam break\""]);
    assert!(unrest(&checkpoint(&moving, LAST), 9.8) > 0.01, "a dam break is not at rest");
}

/// Fails unless [`STEADY`] with a scheme of order 2 and `sets` is `reference`'s run of `wave` on 64
/// cells and its last output is under the error ceiling of the row that its `scheme` keys choose.
/// Returns whether its initial averages are above that ceiling, and whether the last output of the
/// same run under the gravity 9.7 is.
fn meets_its_ceiling(wave: SmoothWave, sets: &[&str]) -> [bool; 2] {
    let label = wave.label();
    let reference_run = SmoothRun::new(wave, 64);
    let chosen = [&SECOND_ORDER[..], sets].concat();
    let config = parsed(STEADY, &chosen);
    let (properties, solver) = row_of(&config);
    let verdict = |held: &Output| {
        error_ceiling_on_averages(&properties, solver, reference_run, averages(held))
    };
    let scratch = Scratch::new(&label.replace(' ', "-"));
    let directory = scratch.run_directory("run");
    completed(STEADY, &directory, &chosen);

    let (start, end) = (checkpoint(&directory, 0), checkpoint(&directory, LAST));
    assert_starts_as(&config, wave.end_time(), &start, &reference_run.initial());
    let time = end.index.moment.time;
    assert_eq!(time.to_bits(), wave.end_time().to_bits(), "{label}: the last output's time");
    if let Err(failure) = verdict(&end) {
        panic!("{failure}");
    }
    let other = scratch.run_directory("wrong");
    completed(STEADY, &other, &[&chosen[..], &["shallow.gravity=9.7"]].concat());
    [&start, &checkpoint(&other, LAST)].map(|held| verdict(held).is_err())
}

// Goal: the shear wave reaches the exact solution. Its configuration is one of `reference`'s smooth
// runs, and its last output passes the error ceiling of the row of the combination that its
// `scheme` keys choose. The ceiling can fail: the initial averages are above it, and so is the end
// of a run under another gravity, whose depth 1/g differs.
#[test]
fn the_shear_wave_meets_its_rows_error_ceiling() {
    let fails = meets_its_ceiling(SmoothWave::Shear, &[SHEAR]);
    assert_eq!(fails, [true, true], "the start and another gravity are above the ceiling");
}

// Goal: the steady flow keeps the exact solution, as the shear wave reaches it. It is steady, so
// its initial averages are the exact ones, and pass; the run under another gravity does not.
#[test]
fn the_steady_flow_meets_its_rows_error_ceiling() {
    let fails = meets_its_ceiling(SmoothWave::Steady, &[]);
    assert_eq!(fails, [false, true], "another gravity is above the ceiling, and the start is not");
}

// Goal: the canonical steady flow starts from `reference`'s averages too, and its water moves:
// donor cell changes the depth by more than rounding. No accuracy is checked (module doc).
#[test]
fn the_canonical_steady_flow_starts_from_the_exact_averages() {
    let scratch = Scratch::new("canonical-steady-flow");
    let directory = scratch.run_directory("run");
    completed(STEADY, &directory, &[]);
    let (start, end) = (checkpoint(&directory, 0), checkpoint(&directory, LAST));
    let reference_run = SmoothRun::new(SmoothWave::Steady, 64);
    let (config, end_time) = (parsed(STEADY, &[]), SmoothWave::Steady.end_time());
    assert_starts_as(&config, end_time, &start, &reference_run.initial());
    assert_eq!(end.index.moment.time.to_bits(), end_time.to_bits(), "the last output's time");
    assert!(moves_beyond_rounding(&[start, end]), "the run advances");
}

/// Whether some average of the second output lies further from the first's than [`ROUNDING`].
fn moves_beyond_rounding([start, end]: &[Output; 2]) -> bool {
    let (before, after) = (averages(start), averages(end));
    let pairs = before.into_iter().flatten().zip(after.into_iter().flatten());
    assert!(before.iter().all(|row| !row.is_empty()), "a run has cells");
    pairs.into_iter().any(|(first, last)| (last - first).abs() > ROUNDING)
}

// Goal: the problem is the same along x and y, with the velocity turned with it. The canonical
// problems and the shear wave, along each axis, start from the same bits and end in the same bits,
// once the momenta are read in the frame of the axis. Method: compare the first and the last
// checkpoint. All but the lake end further than rounding from the start, so the runs advance.
#[test]
fn the_problem_is_the_same_along_x_and_y() {
    let scratch = Scratch::new("axes");
    let cases: [(&str, &str, &[&str], bool); 4] = [
        ("dam-break", DAM_BREAK, &[], true),
        ("lake", LAKE, &[], false),
        ("steady", STEADY, &[], true),
        ("shear", STEADY, &[SHEAR], true),
    ];
    for (problem, configuration, sets, moves) in cases {
        let along_y = [sets, &["mesh.cells_x=1", "mesh.cells_y=64"]].concat();
        let ends = [("x", sets), ("y", &along_y)].map(|(axis, chosen)| {
            let directory = scratch.run_directory(&format!("{problem}-{axis}"));
            completed(configuration, &directory, chosen);
            let outputs = [0, LAST].map(|number| checkpoint(&directory, number));
            assert_eq!(moves_beyond_rounding(&outputs), moves, "{problem} along {axis}");
            outputs.each_ref().map(|held| bits_of(averages(held)))
        });
        let [found_x, found_y] = &ends;
        assert_eq!(found_y, found_x, "{problem}: along y as along x");
    }
}
