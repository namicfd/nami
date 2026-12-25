//! The example problem `euler`, `solver::euler`, driven in process through
//! `solver::cli::execute_compiled`, as the example's `main` runs it.
//!
//! [`SOD`], [`TORO_TWO`], [`SHU_OSHER`] and [`SHEAR`] are copies of the configurations of the four
//! canonical problems of the determinism hash that run this example, `euler-hllc-sod-x`,
//! `euler-hlle-toro-two-x`, `euler-shu-osher-x` and `euler-shear-y` (`xtask/src/determinism.rs`,
//! `PROBLEMS`): a change of one there belongs here too. The hash pins the bits of their outputs.
//! These tests check what the bits mean: all but Shu and Osher's are runs of `reference::euler`,
//! which start from its averages and whose last output passes a check that `reference` makes of
//! that run. Shu and Osher's problem has no exact solution, and no accuracy check (the M2 plan,
//! open question 5): its states are checked to be admissible.

use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use kernels::euler::{Euler, EulerConserved, EulerParameters};
use kernels::system::AdmissibleStates as _;
use reference::combinations::{Combination, lookup};
use reference::contract::{EulerInitial, EulerVariable, Properties};
use reference::euler::smooth::{self, SmoothRun, SmoothWave, error_ceiling_on_averages};
use reference::euler::{RiemannProblem, RiemannSolver, Run, moved_correctly_on_averages};
use reference::thresholds::COURANT_NUMBER;
use solver::cli::{
    CLI_KEYS, Compiled as _, FileSystem, KEY_INTEGRATOR, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER,
    Outlets, Status, execute_compiled,
};
use solver::config::{Config, Input, Key};
use solver::euler::{Combinations, KEY_GAMMA};
use solver::output::{self, Output};
use solver::time_loop::{KEY_COURANT, KEY_END, SOLVER_KEYS};

/// The canonical problem `euler-hllc-sod-x`: Sod's shock tube, Toro's test 1, with PLM, the MC
/// limiter, HLLC and SSP-RK2.
const SOD: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                   boundary = \"outflow\"\n\
                   [time]\ncourant = 0.45\nend = 0.25\n\
                   [memory]\nbudget_bytes = 1048576\n\
                   [output.restart]\nkind = \"checkpoint\"\n\
                   time_interval = 0.125\n\
                   [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                   [scheme]\nreconstruction = \"PLM MC\"\nriemann_solver = \"HLLC\"\n\
                   integrator = \"SSP-RK2\"\n\
                   [euler]\ngamma = 1.4\nprofile = \"shock tube\"\njump = 0.5\n\
                   left_density = 1.0\nleft_u = 0.0\nleft_v = 0.0\nleft_w = 0.0\n\
                   left_pressure = 1.0\n\
                   right_density = 0.125\nright_u = 0.0\nright_v = 0.0\nright_w = 0.0\n\
                   right_pressure = 0.1\n\
                   wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n";

/// The canonical problem `euler-hlle-toro-two-x`: Toro's test 2, two rarefactions that leave a
/// near vacuum, with donor cell, HLLE and forward Euler.
const TORO_TWO: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"outflow\"\n\
                        [time]\ncourant = 0.45\nend = 0.15\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.075\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"forward Euler\"\n\
                        [euler]\ngamma = 1.4\nprofile = \"shock tube\"\njump = 0.5\n\
                        left_density = 1.0\nleft_u = -2.0\nleft_v = 0.0\nleft_w = 0.0\n\
                        left_pressure = 0.4\n\
                        right_density = 1.0\nright_u = 2.0\nright_v = 0.0\nright_w = 0.0\n\
                        right_pressure = 0.4\n\
                        wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n";

/// The canonical problem `euler-shu-osher-x`: Shu and Osher's problem with PLM, the MC limiter,
/// HLLC and SSP-RK3.
const SHU_OSHER: &str = "[mesh]\ncells_x = 200\ncells_y = 1\ncells_z = 1\n\
                         boundary = \"outflow\"\n\
                         [time]\ncourant = 0.45\nend = 0.18\n\
                         [memory]\nbudget_bytes = 1048576\n\
                         [output.restart]\nkind = \"checkpoint\"\n\
                         time_interval = 0.045\n\
                         [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                         [scheme]\nreconstruction = \"PLM MC\"\nriemann_solver = \"HLLC\"\n\
                         integrator = \"SSP-RK3\"\n\
                         [euler]\ngamma = 1.4\nprofile = \"shu-osher\"\njump = 0.5\n\
                         left_density = 1.0\nleft_u = 0.0\nleft_v = 0.0\nleft_w = 0.0\n\
                         left_pressure = 1.0\n\
                         right_density = 0.125\nright_u = 0.0\nright_v = 0.0\nright_w = 0.0\n\
                         right_pressure = 0.1\n\
                         wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n";

/// The canonical problem `euler-shear-y`: the shear wave along y, with PLM, van Leer's limiter,
/// LLF and SSP-RK2.
const SHEAR: &str = "[mesh]\ncells_x = 1\ncells_y = 64\ncells_z = 1\n\
                     boundary = \"periodic\"\n\
                     [time]\ncourant = 0.45\nend = 0.25\n\
                     [memory]\nbudget_bytes = 1048576\n\
                     [output.restart]\nkind = \"checkpoint\"\n\
                     time_interval = 0.125\n\
                     [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                     [scheme]\nreconstruction = \"PLM van Leer\"\nriemann_solver = \"LLF\"\n\
                     integrator = \"SSP-RK2\"\n\
                     [euler]\ngamma = 1.4\nprofile = \"wave\"\njump = 0.5\n\
                     left_density = 1.0\nleft_u = 0.0\nleft_v = 0.0\nleft_w = 0.0\n\
                     left_pressure = 1.0\n\
                     right_density = 0.125\nright_u = 0.0\nright_v = 0.0\nright_w = 0.0\n\
                     right_pressure = 0.1\n\
                     wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n";

/// What turns [`SHEAR`] into the entropy wave: no transverse velocity.
const ENTROPY: [&str; 2] = ["euler.wave_v=0.0", "euler.wave_w=0.0"];

/// The number of the last checkpoint of [`SOD`], [`TORO_TWO`] and [`SHEAR`], whose outputs 0, 1 and
/// 2 lie at time 0, halfway and at the end time.
const LAST: u32 = 2;

/// The number of the last checkpoint of [`SHU_OSHER`], whose five outputs lie 0.045 apart.
const SHU_OSHER_LAST: u32 = 4;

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
        let name = format!("nami-euler-example-{}-{test}", process::id());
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

/// The averages of `held`, one row per variable in order along the active axis: the density, the
/// momentum along that axis, those along the next two in cyclic order, and the energy.
///
/// Those are the averages of the same problem along x, in the order of [`EulerVariable::ALL`].
fn averages(held: &Output) -> [&[f64]; 5] {
    let block = held.blocks.first().expect("a run is one block");
    let cells = held.index.description.mesh.cells;
    let length = cells.iter().copied().max().expect("a mesh has three axes");
    assert_eq!(cells.iter().filter(|&&count| count > 1).count(), 1, "one axis is active");
    let rows: Vec<&[f64]> =
        block.chunks_exact(usize::try_from(length).expect("a u32 fits in usize")).collect();
    let [density, along_x, along_y, along_z, energy] = rows[..] else {
        panic!("a state has five variables, not {}", rows.len());
    };
    match cells {
        [_, 1, 1] => [density, along_x, along_y, along_z, energy],
        [1, _, 1] => [density, along_y, along_z, along_x, energy],
        _ => [density, along_z, along_x, along_y, energy],
    }
}

/// The bits of `rows`.
fn bits_of(rows: [&[f64]; 5]) -> [Vec<u64>; 5] {
    let bits = rows.map(|row| row.iter().map(|average| average.to_bits()).collect::<Vec<u64>>());
    assert!(bits.iter().all(|row| !row.is_empty()), "a run has cells");
    bits
}

/// Whether some average of the second output lies more than 0.1 from the first's. The canonical
/// problems hold values of order 1, so a run that only rounds them does not reach that.
fn has_moved([start, end]: &[Output; 2]) -> bool {
    let (before, after) = (averages(start), averages(end));
    let pairs = before.into_iter().flatten().zip(after.into_iter().flatten());
    assert!(before.iter().all(|row| !row.is_empty()), "a run has cells");
    pairs.into_iter().any(|(first, last)| (last - first).abs() > 0.1)
}

/// `configuration` with `sets`, as the run parses it.
fn parsed(configuration: &str, sets: &[&str]) -> Config {
    let overrides = [&["run.directory=\"unused\""][..], sets].concat();
    let input = Input { file: "euler.toml", text: configuration, overrides: &overrides };
    let config = Config::parse(input, Combinations::SCHEMA).expect("the configuration parses");
    assert_eq!(config.outputs().len(), 2, "the canonical problems have a checkpoint and a scalars");
    config
}

/// Fails unless `config` has the end time `end` and the Courant number of `reference`'s runs, and
/// `start`, its output at time 0, holds the averages that the run starts from, `initial`, up to
/// rounding, of the same gas.
fn assert_starts_as(config: &Config, end: f64, start: &Output, initial: &EulerInitial) {
    for (key, expected) in
        [(KEY_COURANT, COURANT_NUMBER), (KEY_END, end), (KEY_GAMMA, initial.gamma())]
    {
        let found = config.float(key.name);
        assert_eq!(found.to_bits(), expected.to_bits(), "{} = {found}, not {expected}", key.name);
    }
    assert_eq!(start.index.moment.time.to_bits(), 0.0_f64.to_bits(), "the output is the first");
    for (row, variable) in averages(start).into_iter().zip(EulerVariable::ALL) {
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
        "LLF" => RiemannSolver::Llf,
        "HLLE" => RiemannSolver::Hlle,
        "HLLC" => RiemannSolver::Hllc,
        other => panic!("{other} is not a Riemann solver of an Euler row"),
    };
    let combination = Combination {
        system: "Euler",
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
    assert_eq!(own.len(), 3 + 16, "the three `scheme` keys and the problem's sixteen");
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
        let kept: Vec<&str> = SOD.lines().filter(is_kept).collect();
        assert_eq!(kept.len() + 1, SOD.lines().count(), "{}: one line removed", key.name);
        cases.push((key.name.to_owned(), kept.join("\n") + "\n"));
    }
    for (table, name) in [("[scheme]\n", "scheme.limiter"), ("[euler]\n", "euler.viscosity")] {
        let (_, entry) = name.split_once('.').expect("a key lies in a table");
        let added = SOD.replacen(table, &format!("{table}{entry} = 1.0\n"), 1);
        assert_ne!(added, SOD, "{name} is added");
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

// Goal: a γ outside (1, 5/3] is a configuration error, one `ERROR` line that names the key and the
// range, and nothing is written. Method: Sod's problem at γ on and past each end of the range.
#[test]
fn a_gamma_outside_its_range_is_refused_with_the_range() {
    let scratch = Scratch::new("gamma");
    let directory = scratch.run_directory("refused");
    for gamma in ["1.0", "0.5", "-1.4", "1.67", "2.0"] {
        let (status, errors) = run(SOD, &directory, &[&format!("euler.gamma={gamma}")]);
        assert_eq!(status, Status::Failure, "{gamma}: the run is refused");
        assert!(errors.starts_with("ERROR "), "{gamma}: {errors}");
        assert!(errors.contains(&format!("euler.gamma = {gamma}")), "it names the key: {errors}");
        assert!(errors.contains("(1, 5/3]"), "{gamma}: it gives the range: {errors}");
        assert_eq!(errors.lines().count(), 1, "{gamma}: one line: {errors}");
        assert!(!directory.exists(), "{gamma}: nothing is written");
    }
}

// Goal: values that each pass but give a state whose pressure is lost to rounding beside its
// kinetic energy are refused with an error, not a panic. Method: Sod's left state at the speed
// 10²⁰, whose energy ½ρu² + p/(γ − 1) holds nothing of p = 1.
#[test]
fn a_pressure_lost_to_rounding_is_refused() {
    let scratch = Scratch::new("lost-pressure");
    let directory = scratch.run_directory("refused");
    let (status, errors) = run(SOD, &directory, &["euler.left_u=1.0e20"]);
    assert_eq!(status, Status::Failure, "the run is refused");
    assert!(errors.starts_with("ERROR "), "{errors}");
    assert!(errors.contains("pressure"), "the error names the variable: {errors}");
    assert!(errors.contains("cell"), "the error names the cell: {errors}");
    assert_eq!(errors.lines().count(), 1, "one line: {errors}");
}

// Goal: the `scheme` keys choose the combination that runs. Two configurations of Sod's problem
// that differ only in those keys run the two combinations that they name, as every output's index
// records them, from the same initial averages to different ones.
#[test]
fn run_selects_the_combination_from_the_scheme_keys() {
    let scratch = Scratch::new("selection");
    let donor_cell = [
        "scheme.reconstruction=\"donor cell\"",
        "scheme.riemann_solver=\"HLLE\"",
        "scheme.integrator=\"forward Euler\"",
    ];
    let cases: [(&str, &[&str], &str); 2] =
        [("plm", &[], "EulerPlmMcHllcSspRk2"), ("donor-cell", &donor_cell, "EulerDonorCellHlle")];
    let mut ends = Vec::new();
    for (name, sets, combination) in cases {
        let directory = scratch.run_directory(name);
        completed(SOD, &directory, sets);
        for number in 0..=LAST {
            let held = checkpoint(&directory, number);
            let recorded = &held.index.description.build.combination;
            assert!(recorded.contains(combination), "{name}, output {number}: {recorded}");
            let problem = &held.index.description.problem;
            assert_eq!((&*problem.name, &*problem.system), ("euler", "euler"), "{name}");
        }
        ends.push([0, LAST].map(|number| bits_of(averages(&checkpoint(&directory, number)))));
    }
    let [[start_first, end_first], [start_second, end_second]] = &ends[..] else {
        panic!("two configurations ran, not {}", ends.len());
    };
    assert_eq!(start_first, start_second, "both start from the same averages");
    assert_ne!(end_first, end_second, "the two combinations give other averages");
}

/// Fails unless `configuration` is `reference`'s run of `problem` on 64 cells, its last output
/// passes the moved-correctly check of that run, and its initial data fails it.
fn moves_correctly(configuration: &str, problem: RiemannProblem) {
    let label = problem.label();
    let reference_run = Run::new(problem, 64);
    let config = parsed(configuration, &[]);
    let scratch = Scratch::new(&label.replace(' ', "-"));
    let directory = scratch.run_directory("run");
    completed(configuration, &directory, &[]);

    let (start, end) = (checkpoint(&directory, 0), checkpoint(&directory, LAST));
    assert_starts_as(&config, reference_run.end_time(), &start, &reference_run.initial());
    let time = end.index.moment.time;
    assert_eq!(time.to_bits(), reference_run.end_time().to_bits(), "{label}: the last output");
    if let Err(failure) = moved_correctly_on_averages(reference_run, averages(&end)) {
        panic!("{failure}");
    }
    let unmoved = moved_correctly_on_averages(reference_run, averages(&start));
    assert!(unmoved.is_err(), "{label}: the initial averages fail the check");
}

// Goal: Sod's canonical problem reaches the exact solution. Its configuration is one of
// `reference`'s runs, and its last output passes the moved-correctly check. The check can fail: the
// initial averages do, as an output that a run never advanced would.
#[test]
fn the_sod_problem_moves_correctly() {
    moves_correctly(SOD, RiemannProblem::ToroOne);
}

// Goal: the canonical problem that reaches a near vacuum, Toro's test 2, reaches the exact solution
// too, as Sod's does.
#[test]
fn the_near_vacuum_problem_moves_correctly() {
    moves_correctly(TORO_TWO, RiemannProblem::ToroTwo);
}

/// Fails unless [`SHEAR`] with `sets` is `reference`'s run of `wave` on 64 cells, its last output
/// is under the error ceiling of the row that its `scheme` keys choose, and its initial data is
/// above it. Returns whether the last output of the run with `sets` and `wrong` is above it.
fn meets_its_ceiling(wave: SmoothWave, sets: &[&str], wrong: &[&str]) -> bool {
    let label = wave.label();
    let reference_run = SmoothRun::new(wave, 64);
    let config = parsed(SHEAR, sets);
    let (properties, solver) = row_of(&config);
    let verdict = |held: &Output| {
        error_ceiling_on_averages(&properties, solver, reference_run, averages(held))
    };
    let scratch = Scratch::new(&label.replace(' ', "-"));
    let directory = scratch.run_directory("run");
    completed(SHEAR, &directory, sets);

    let (start, end) = (checkpoint(&directory, 0), checkpoint(&directory, LAST));
    assert_starts_as(&config, smooth::END_TIME, &start, &reference_run.initial());
    let time = end.index.moment.time;
    assert_eq!(time.to_bits(), smooth::END_TIME.to_bits(), "{label}: the last output's time");
    if let Err(failure) = verdict(&end) {
        panic!("{failure}");
    }
    assert!(verdict(&start).is_err(), "{label}: the initial averages are above the ceiling");
    let other = scratch.run_directory("wrong");
    completed(SHEAR, &other, &[sets, wrong].concat());
    verdict(&checkpoint(&other, LAST)).is_err()
}

// Goal: the entropy wave reaches the exact solution. Its configuration is one of `reference`'s
// smooth runs, and its last output passes the error ceiling of the row of the combination that its
// `scheme` keys choose. The ceiling can fail: the initial averages are above it, and so is the end
// of a run whose density has another amplitude.
#[test]
fn the_entropy_wave_meets_its_rows_error_ceiling() {
    let fails = meets_its_ceiling(SmoothWave::Entropy, &ENTROPY, &["euler.wave_density=0.4375"]);
    assert!(fails, "a wrong amplitude is above the ceiling");
}

// Goal: the canonical shear wave reaches the exact solution too, as the entropy wave does. The
// ceiling fails a run whose two transverse velocities have each other's amplitude, so v and w do
// not lie in each other's place.
#[test]
fn the_shear_wave_meets_its_rows_error_ceiling() {
    let exchanged = ["euler.wave_v=-0.125", "euler.wave_w=0.25"];
    let fails = meets_its_ceiling(SmoothWave::Shear, &[], &exchanged);
    assert!(fails, "the wave with v and w exchanged is above the ceiling");
}

// Goal: Shu and Osher's canonical problem runs to its end time, and each of its outputs is
// admissible in every cell. Its shock moves into the sine wave. No accuracy is checked (module
// doc).
//
// Method: ask the kernels for the variable that makes each cell's state inadmissible, and look at
// cell 130, at x = 0.65. Into gas of density 1 at rest, the shock moves at 3 √1.4 ≈ 3.55 and ends
// at x = 0.74, while the gas that starts behind it moves at 2.63 and ends at x = 0.57. So the cell
// ends with gas that the shock compressed, and not with gas that was only carried there. Its
// density and momentum must have come more than half of the way to the exact state behind the
// shock, from the densest gas ahead, 1.2, and from rest. The half that is left allows for the sine
// wave, which changes the density ahead by a fifth, and for the scheme's error.
#[test]
fn shu_osher_runs_to_its_end_time_with_admissible_states() {
    let scratch = Scratch::new("shu-osher");
    let directory = scratch.run_directory("run");
    completed(SHU_OSHER, &directory, &[]);
    let parameters = EulerParameters::new(parsed(SHU_OSHER, &[]).float(KEY_GAMMA.name));
    for number in 0..=SHU_OSHER_LAST {
        let held = checkpoint(&directory, number);
        let [density, first, second, third, energy] = averages(&held);
        assert_eq!(density.len(), 200, "output {number} has every cell");
        let momenta = first.iter().zip(second).zip(third);
        for (cell, ((mass, ((along, across), upward)), total)) in
            density.iter().zip(momenta).zip(energy).enumerate()
        {
            let state = EulerConserved {
                density: *mass,
                momentum: [*along, *across, *upward],
                energy: *total,
            };
            let refused = Euler::inadmissible_variable(state, &parameters);
            assert!(refused.is_none(), "output {number}, cell {cell}: {refused:?} in {state:?}");
        }
    }
    let (start, end) = (checkpoint(&directory, 0), checkpoint(&directory, SHU_OSHER_LAST));
    assert_eq!(end.index.moment.time.to_bits(), 0.18_f64.to_bits(), "the last output's time");
    let state =
        |held: &Output| averages(held).map(|row| *row.get(130).expect("the problem has 200 cells"));
    let [density_ahead, momentum_ahead, ..] = state(&start);
    assert!(density_ahead <= 1.2, "the gas ahead of the shock at the start: {density_ahead}");
    assert_eq!(momentum_ahead.to_bits(), 0.0_f64.to_bits(), "it starts at rest: {momentum_ahead}");
    // The state behind the shock, which is the problem's left state (`solver::euler`, module doc).
    let (exact_density, exact_momentum) = (3.857_143, 3.857_143 * 2.629_369);
    let [density_behind, momentum_behind, ..] = state(&end);
    let least_density = f64::midpoint(1.2, exact_density);
    assert!(density_behind > least_density, "the shock compressed the gas: {density_behind}");
    let least_momentum = 0.5 * exact_momentum;
    assert!(momentum_behind > least_momentum, "the shock moved the gas: {momentum_behind}");
}

// Goal: the problem is the same along each axis, with the velocity turned with it. The four
// canonical problems, with their cells moved to each axis, start from the same bits and end in the
// same bits, once the momenta are read in the frame of the axis. Method: compare the first and the
// last checkpoint. The end differs from the start by far more than rounding, so the runs advance.
#[test]
fn the_problem_is_the_same_along_each_axis() {
    let scratch = Scratch::new("axes");
    for (problem, configuration, cells, last) in [
        ("sod", SOD, 64, LAST),
        ("toro-two", TORO_TWO, 64, LAST),
        ("shu-osher", SHU_OSHER, 200, SHU_OSHER_LAST),
        ("shear", SHEAR, 64, LAST),
    ] {
        let axes = [("x", [cells, 1, 1]), ("y", [1, cells, 1]), ("z", [1, 1, cells])];
        let ends = axes.map(|(axis, [cells_x, cells_y, cells_z])| {
            let directory = scratch.run_directory(&format!("{problem}-{axis}"));
            let sets = [
                format!("mesh.cells_x={cells_x}"),
                format!("mesh.cells_y={cells_y}"),
                format!("mesh.cells_z={cells_z}"),
            ];
            completed(configuration, &directory, &sets.each_ref().map(String::as_str));
            let outputs = [0, last].map(|number| checkpoint(&directory, number));
            assert!(has_moved(&outputs), "{problem} along {axis}: the run moves the state");
            outputs.each_ref().map(|held| bits_of(averages(held)))
        });
        let [along_x, along_y, along_z] = &ends;
        assert_eq!(along_y, along_x, "{problem}: along y as along x");
        assert_eq!(along_z, along_x, "{problem}: along z as along x");
    }
}
