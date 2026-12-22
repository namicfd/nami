//! The example problem `burgers`, `solver::burgers`, driven in process through
//! `solver::cli::execute_compiled`, as the example's `main` runs it.
//!
//! [`SMOOTH`], [`TRANSONIC_EXACT`] and [`TRANSONIC_HLLE`] are copies of the configurations of the
//! three canonical problems of the determinism hash that run this example, `burgers-smooth-x`,
//! `burgers-exact-transonic-x` and `burgers-hlle-transonic-x` (`xtask/src/determinism.rs`,
//! `PROBLEMS`): a change of one there belongs here too. The hash pins the bits of their outputs.
//! These tests check what the bits mean: each configuration is one of the runs of
//! `reference::burgers`, and its last output passes the check that `reference` makes of that run.

use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use reference::burgers::{
    Profile, RiemannProblem, RiemannSolver, Run, Sign, error_ceiling_on_averages,
    transonic_rarefaction_on_averages,
};
use reference::combinations::{Combination, lookup};
use solver::burgers::{Combinations, KEY_BUMP, KEY_OFFSET, KEY_PROFILE, KEY_STATE_A, KEY_STATE_B};
use solver::cli::{
    CLI_KEYS, Compiled as _, FileSystem, KEY_INTEGRATOR, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER,
    Outlets, Status, execute_compiled,
};
use solver::config::{Config, Input, Key};
use solver::output::{self, Output};
use solver::time_loop::{KEY_CELLS_X, KEY_COURANT, KEY_END, SOLVER_KEYS};

/// The canonical problem `burgers-smooth-x`: the smooth profile with PLM, van Leer's limiter,
/// LLF and SSP-RK2.
const SMOOTH: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                      boundary = \"periodic\"\n\
                      [time]\ncourant = 0.3\nend = 0.25\n\
                      [memory]\nbudget_bytes = 1048576\n\
                      [output.restart]\nkind = \"checkpoint\"\n\
                      time_interval = 0.125\n\
                      [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                      [scheme]\nreconstruction = \"PLM van Leer\"\nriemann_solver = \"LLF\"\n\
                      integrator = \"SSP-RK2\"\n\
                      [burgers]\nprofile = \"smooth\"\noffset = 1.0\nbump = 0.5\n\
                      state_a = -1.0\nstate_b = 1.0\n";

/// The canonical problem `burgers-exact-transonic-x`: Riemann problem 2 with donor cell, the
/// exact Riemann solver and forward Euler.
const TRANSONIC_EXACT: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                               boundary = \"periodic\"\n\
                               [time]\ncourant = 0.3\nend = 0.25\n\
                               [memory]\nbudget_bytes = 1048576\n\
                               [output.restart]\nkind = \"checkpoint\"\n\
                               time_interval = 0.125\n\
                               [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                               [scheme]\nreconstruction = \"donor cell\"\n\
                               riemann_solver = \"exact\"\n\
                               integrator = \"forward Euler\"\n\
                               [burgers]\nprofile = \"riemann\"\noffset = 1.0\nbump = 0.5\n\
                               state_a = -1.0\nstate_b = 1.0\n";

/// The canonical problem `burgers-hlle-transonic-x`: Riemann problem 2 with donor cell, HLLE and
/// forward Euler.
const TRANSONIC_HLLE: &str = "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                              boundary = \"periodic\"\n\
                              [time]\ncourant = 0.3\nend = 0.25\n\
                              [memory]\nbudget_bytes = 1048576\n\
                              [output.restart]\nkind = \"checkpoint\"\n\
                              time_interval = 0.125\n\
                              [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                              [scheme]\nreconstruction = \"donor cell\"\n\
                              riemann_solver = \"HLLE\"\n\
                              integrator = \"forward Euler\"\n\
                              [burgers]\nprofile = \"riemann\"\noffset = 1.0\nbump = 0.5\n\
                              state_a = -1.0\nstate_b = 1.0\n";

/// The number of the last checkpoint of each configuration: outputs 0, 1 and 2 lie at the times
/// 0, 1/8 and 1/4, the end time.
const LAST: u32 = 2;

/// A fresh, empty directory for one test, named after it and the process. Dropping it removes
/// the directory and all it holds.
struct Scratch(PathBuf);

impl Scratch {
    /// The scratch directory of the test `test`.
    fn new(test: &str) -> Self {
        assert!(!test.contains('/'), "a test's name is one path component: {test}");
        let name = format!("nami-burgers-example-{}-{test}", process::id());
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

/// The checkpoint numbered `number` of the run in `directory`.
fn checkpoint(directory: &Path, number: u32) -> Output {
    let path = directory.join("restart").join(format!("{number:06}.ndf"));
    let read = output::read(&path);
    let held = read.unwrap_or_else(|error| panic!("{} reads back: {error}", path.display()));
    assert_eq!(held.blocks.len(), 1, "a run is one block");
    held
}

/// The averages of the one block of `held`, a run along x, in order along x.
fn averages(held: &Output) -> &[f64] {
    let block = held.blocks.first().expect("a run is one block");
    let [cells_x, cells_y, cells_z] = held.index.description.mesh.cells;
    assert_eq!((cells_y, cells_z), (1, 1), "the run is along x");
    assert_eq!(u32::try_from(block.len()).ok(), Some(cells_x), "one average per cell");
    block
}

/// `configuration` as the run parses it.
fn parsed(configuration: &str) -> Config {
    let overrides = ["run.directory=\"unused\""];
    let input = Input { file: "burgers.toml", text: configuration, overrides: &overrides };
    let config = Config::parse(input, Combinations::SCHEMA).expect("the configuration parses");
    assert!(!config.text(KEY_PROFILE.name).is_empty(), "the configuration names a profile");
    assert_eq!(config.outputs().len(), 2, "the canonical problems have a checkpoint and a scalars");
    config
}

/// Fails unless `config` is a configuration of `reference_run`: its profile with its values, its
/// cells along x, its Courant number and its end time.
fn assert_is(config: &Config, reference_run: &Run) {
    let name = config.text(KEY_PROFILE.name);
    let ((key_first, key_second), expected_name, (first, second)) = match reference_run.profile() {
        Profile::Smooth(_) => {
            let values = reference_run.profile().offset_and_bump().expect("a smooth profile");
            ((KEY_OFFSET, KEY_BUMP), "smooth", values)
        }
        Profile::Riemann(problem) => ((KEY_STATE_A, KEY_STATE_B), "riemann", problem.states()),
    };
    assert_eq!(name, expected_name, "the reference run's profile");
    for (key, expected) in [
        (key_first, first),
        (key_second, second),
        (KEY_COURANT, reference_run.courant()),
        (KEY_END, reference_run.end_time()),
    ] {
        let found = config.float(key.name);
        assert_eq!(found.to_bits(), expected.to_bits(), "{} = {found}, not {expected}", key.name);
    }
    assert_eq!(config.cells(KEY_CELLS_X.name), reference_run.cells(), "the cells along x");
}

/// The combination that the `scheme` keys of `config` choose, as the table of combinations names
/// it, with its Riemann solver.
fn combination_of(config: &Config) -> (Combination<'_>, RiemannSolver) {
    let name = config.text(KEY_RIEMANN_SOLVER.name);
    let solver = match name {
        "LLF" => RiemannSolver::Llf,
        "HLLE" => RiemannSolver::Hlle,
        "exact" => RiemannSolver::Exact,
        other => panic!("{other} is not a Riemann solver of a Burgers row"),
    };
    let combination = Combination {
        system: "Burgers",
        reconstruction: config.text(KEY_RECONSTRUCTION.name),
        riemann_solver: name,
        integrator: config.text(KEY_INTEGRATOR.name),
        coordinates: "Cartesian",
        boundaries: "periodic",
    };
    assert!(!combination.reconstruction.is_empty(), "the configuration names a reconstruction");
    assert!(!combination.integrator.is_empty(), "the configuration names an integrator");
    (combination, solver)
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
    assert_eq!(own.len(), 3 + 5, "the three `scheme` keys and the problem's five");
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
        let kept: Vec<&str> = SMOOTH.lines().filter(is_kept).collect();
        assert_eq!(kept.len() + 1, SMOOTH.lines().count(), "{}: one line removed", key.name);
        cases.push((key.name.to_owned(), kept.join("\n") + "\n"));
    }
    for (table, name) in [("[scheme]\n", "scheme.limiter"), ("[burgers]\n", "burgers.viscosity")] {
        let (_, entry) = name.split_once('.').expect("a key lies in a table");
        let added = SMOOTH.replacen(table, &format!("{table}{entry} = 1.0\n"), 1);
        assert_ne!(added, SMOOTH, "{name} is added");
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

// Goal: the `scheme` keys choose the combination that runs. Two configurations of the smooth
// profile that differ only in those keys run the two combinations that they name, as every
// output's index records them, from the same initial averages to different ones.
#[test]
fn run_selects_the_combination_from_the_scheme_keys() {
    let scratch = Scratch::new("selection");
    let donor_cell = [
        "scheme.reconstruction=\"donor cell\"",
        "scheme.riemann_solver=\"exact\"",
        "scheme.integrator=\"forward Euler\"",
    ];
    let cases: [(&str, &[&str], &str); 2] = [
        ("plm", &[], "BurgersPlmVanLeerLlfSspRk2"),
        ("donor-cell", &donor_cell, "BurgersDonorCellExact"),
    ];
    let mut ends = Vec::new();
    for (name, sets, combination) in cases {
        let directory = scratch.run_directory(name);
        assert_eq!(run(SMOOTH, &directory, sets), (Status::Success, String::new()), "{name}");
        for number in 0..=LAST {
            let held = checkpoint(&directory, number);
            let recorded = &held.index.description.build.combination;
            assert!(recorded.contains(combination), "{name}, output {number}: {recorded}");
            let problem = &held.index.description.problem;
            assert_eq!((&*problem.name, &*problem.system), ("burgers", "burgers"), "{name}");
        }
        let bits = |number: u32| -> Vec<u64> {
            averages(&checkpoint(&directory, number)).iter().map(|value| value.to_bits()).collect()
        };
        ends.push((bits(0), bits(LAST)));
    }
    let [(start_first, end_first), (start_second, end_second)] = &ends[..] else {
        panic!("two configurations ran, not {}", ends.len());
    };
    assert_eq!(start_first, start_second, "both start from the same averages");
    assert_ne!(end_first, end_second, "the two combinations give other averages");
}

// Goal: the smooth canonical problem reaches the exact solution. Its configuration is one of
// `reference`'s smooth runs, and its last output passes the error ceiling of the row of the
// combination that its `scheme` keys choose. The ceiling can fail: the initial averages are above
// it, as an output that a run never advanced would be.
#[test]
fn the_smooth_problem_meets_its_rows_error_ceiling() {
    let config = parsed(SMOOTH);
    let reference_run = Run::new(Profile::Smooth(Sign::Positive), 64);
    assert_is(&config, &reference_run);
    let (combination, solver) = combination_of(&config);
    let properties = lookup(&combination).unwrap_or_else(|missing| panic!("{missing}"));

    let scratch = Scratch::new("smooth");
    let directory = scratch.run_directory("smooth");
    assert_eq!(run(SMOOTH, &directory, &[]), (Status::Success, String::new()), "the run ends");
    let verdict = |number: u32| {
        let held = checkpoint(&directory, number);
        error_ceiling_on_averages(&properties, solver, &reference_run, averages(&held))
    };
    let last = checkpoint(&directory, LAST).index.moment.time;
    assert_eq!(last.to_bits(), reference_run.end_time().to_bits(), "the last output's time");
    if let Err(failure) = verdict(LAST) {
        panic!("{failure}");
    }
    assert!(verdict(0).is_err(), "the initial averages are above the ceiling");
}

// Goal: the two transonic canonical problems, with the exact solver and with HLLE, open the
// rarefaction. Each configuration is one of `reference`'s runs of Riemann problem 2, and its last
// output passes the transonic check. The initial averages, the jump left in place, fail it.
#[test]
fn the_transonic_problems_open_the_rarefaction() {
    let scratch = Scratch::new("transonic");
    let reference_run = Run::new(Profile::Riemann(RiemannProblem::Two), 64);
    for (configuration, expected) in
        [(TRANSONIC_EXACT, RiemannSolver::Exact), (TRANSONIC_HLLE, RiemannSolver::Hlle)]
    {
        let config = parsed(configuration);
        assert_is(&config, &reference_run);
        let (combination, solver) = combination_of(&config);
        assert_eq!(solver, expected, "{combination}: the problem's Riemann solver");
        let directory = scratch.run_directory(combination.riemann_solver);
        let outcome = run(configuration, &directory, &[]);
        assert_eq!(outcome, (Status::Success, String::new()), "{combination}: the run ends");
        let held = checkpoint(&directory, LAST);
        let time = held.index.moment.time;
        assert_eq!(time.to_bits(), reference_run.end_time().to_bits(), "{combination}");
        if let Err(failure) = transonic_rarefaction_on_averages(&reference_run, averages(&held)) {
            panic!("{combination}: {failure}");
        }
        let start = checkpoint(&directory, 0);
        let unopened = transonic_rarefaction_on_averages(&reference_run, averages(&start));
        assert!(unopened.is_err(), "{combination}: the jump left in place fails the check");
    }
}

// Goal: the problem is the same along each axis. The three canonical problems, with their cells
// moved to y and to z, start from the bits that they start from along x and end in the same bits,
// so the initial averages follow the active axis, in its order. Method: compare the block of the
// first and of the last checkpoint. The end differs from the start, so the runs advance.
#[test]
fn the_problem_is_the_same_along_each_axis() {
    let scratch = Scratch::new("axes");
    let axes: [(&str, &[&str]); 3] = [
        ("x", &[]),
        ("y", &["mesh.cells_x=1", "mesh.cells_y=64"]),
        ("z", &["mesh.cells_x=1", "mesh.cells_z=64"]),
    ];
    for (problem, configuration) in
        [("smooth", SMOOTH), ("exact", TRANSONIC_EXACT), ("hlle", TRANSONIC_HLLE)]
    {
        let ends = axes.map(|(axis, sets)| {
            let directory = scratch.run_directory(&format!("{problem}-{axis}"));
            let outcome = run(configuration, &directory, sets);
            assert_eq!(outcome, (Status::Success, String::new()), "{problem} along {axis}");
            [0, LAST].map(|number| -> Vec<u64> {
                let held = checkpoint(&directory, number);
                let block = held.blocks.first().expect("a run is one block");
                block.iter().map(|average| average.to_bits()).collect()
            })
        });
        let [along_x, along_y, along_z] = &ends;
        let [start, end] = along_x;
        assert_eq!(start.len(), 64, "{problem}: one average per cell");
        assert_ne!(start, end, "{problem}: the run advances the averages");
        assert_eq!(along_y, along_x, "{problem}: along y as along x");
        assert_eq!(along_z, along_x, "{problem}: along z as along x");
    }
}
