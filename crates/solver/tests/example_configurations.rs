//! The configurations beside the examples, `crates/solver/examples/*.toml`, which the README and
//! the examples' documentation tell a reader to run: each runs to its end as its example's `main`
//! runs it, and writes below `runs/`, which git and tidy leave out.

use std::path::{Path, PathBuf};
use std::{env, fs, io, process};

use solver::cli::{Compiled, FileSystem, Outlets, Status, execute_compiled};
use solver::{advection, burgers, euler, output, shallow};

/// The configurations' directory, as cargo runs the test: in the package's directory.
const EXAMPLES_CARGO: &str = "examples";

/// The configurations' directory, as Bazel runs the test: in the root of its runfiles, where the
/// package's `data` lies at its path in the tree.
const EXAMPLES_BAZEL: &str = "crates/solver/examples";

/// The number of the last checkpoint of every configuration: twenty intervals reach the end time.
const LAST: u32 = 20;

/// A fresh, empty directory for one test, named after it and the process. Dropping it removes
/// the directory and all it holds.
struct Scratch(PathBuf);

impl Scratch {
    /// The scratch directory of the test `test`.
    fn new(test: &str) -> Self {
        assert!(!test.contains('/'), "a test's name is one path component: {test}");
        let name = format!("nami-example-configurations-{}-{test}", process::id());
        let directory = env::temp_dir().join(name);
        fs::create_dir_all(&directory).expect("the scratch directory can be created");
        assert!(directory.is_dir(), "the directory exists: {}", directory.display());
        Self(directory)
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

/// The path of the configuration `<name>.toml`, under cargo or Bazel.
fn configuration(name: &str) -> PathBuf {
    assert!(!name.contains('/'), "a configuration's name is one path component: {name}");
    let file = format!("{name}.toml");
    let places = [EXAMPLES_CARGO, EXAMPLES_BAZEL].map(|directory| Path::new(directory).join(&file));
    let found = places.into_iter().find(|place| place.is_file());
    found.unwrap_or_else(|| panic!("{file} is beside the examples, and in the package's `data`"))
}

/// Runs the configuration `<name>.toml` with `compiled` and the overrides `sets`, its outputs in
/// `directory`, and returns the averages of its first and its last checkpoint.
fn ends<C: Compiled>(compiled: C, name: &str, directory: &Path, sets: &[&str]) -> [Vec<f64>; 2] {
    assert!(directory.is_absolute(), "the outputs go to a scratch directory");
    let file = configuration(name);
    let place = format!("run.directory={:?}", directory.to_str().expect("the path is UTF-8"));
    let mut arguments = vec!["run", file.to_str().expect("the path is UTF-8"), "--set", &place];
    arguments.extend(sets.iter().flat_map(|set| ["--set", set]));
    let (mut report, mut errors) = (Vec::new(), Vec::new());
    let outlets = Outlets { report: &mut report, errors: &mut errors, disk: FileSystem };
    let status = execute_compiled(compiled, &arguments, outlets);
    let shown = String::from_utf8(errors).expect("stderr is UTF-8");
    assert_eq!((status, shown), (Status::Success, String::new()), "{name}: the run ends");
    assert!(directory.join("log.jsonl").is_file(), "{name}: it writes the totals");
    let beyond = directory.join("restart").join(format!("{:06}.ndf", LAST + 1));
    assert!(!beyond.exists(), "{name}: checkpoint {LAST} is the last");
    [0, LAST].map(|number| {
        let path = directory.join("restart").join(format!("{number:06}.ndf"));
        let held = output::read(&path).expect("the checkpoint reads back");
        held.blocks.first().expect("a run is one block").to_vec()
    })
}

/// Checks that `<name>.toml` writes to `runs/<name>` and that its run with `compiled` ends, and
/// that `scheme`, the override of the comparison in the example's documentation, runs too and
/// gives another end from the same start.
fn assert_runs<C: Compiled>([compiled, other]: [C; 2], name: &str, scheme: &str) {
    let text = fs::read_to_string(configuration(name)).expect("the configuration is read");
    let directory = format!("\n[run]\ndirectory = \"runs/{name}\"\n");
    assert!(text.contains(&directory), "{name} writes to runs/{name}, which is ignored");
    let scratch = Scratch::new(name);
    let [start, end] = ends(compiled, name, &scratch.0.join("one"), &[]);
    assert_ne!(start, end, "{name}: the run changes the state");
    let [other_start, other_end] = ends(other, name, &scratch.0.join("two"), &[scheme]);
    assert_eq!(start, other_start, "{name}: both schemes start from the same state");
    assert_ne!(end, other_end, "{name}: the schemes compared differ");
}

// Goal: the advection example's configuration, and the comparison that its documentation gives,
// run as written but for the directory. Method: `assert_runs`, as for the three below.
#[test]
fn the_pulse_runs() {
    let compiled = [advection::Combinations, advection::Combinations];
    assert_runs(compiled, "pulse", "scheme.reconstruction=\"PLM minmod\"");
}

// Goal: the same for the Burgers example.
#[test]
fn the_rarefaction_runs() {
    let compiled = [burgers::Combinations, burgers::Combinations];
    assert_runs(compiled, "rarefaction", "scheme.riemann_solver=\"LLF\"");
}

// Goal: the same for the Euler example, whose comparison the README gives too.
#[test]
fn the_shock_tube_runs() {
    let compiled = [euler::Combinations, euler::Combinations];
    assert_runs(compiled, "sod", "scheme.riemann_solver=\"LLF\"");
}

// Goal: the same for the shallow water example.
#[test]
fn the_dam_break_runs() {
    let compiled = [shallow::Combinations, shallow::Combinations];
    assert_runs(compiled, "dam_break", "scheme.riemann_solver=\"hydrostatic LLF\"");
}
