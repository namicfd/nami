//! The crate graph keeps the layers apart where the compiler does not (ADR-0038).
//!
//! A `no_std` crate can depend on a `std` crate, so nothing but this test stops `kernels` or its
//! tests from depending on `mesh`, `solver` or any other `std` crate (cargo refuses only a
//! normal or build dependency of `kernels` on `solver`, which depends on it). `reference` checks
//! the solver, so it shares no code with it beyond `base`
//! (`docs/exec-plans/active/m0-advection/plan.md`, "m0-scaffold"). The test reads the graph from
//! `cargo metadata` and follows the dependencies that are built into a crate, normal and build
//! ones, through the workspace's packages; a dev-dependency is built only into the crate's tests,
//! so they are followed only from the checked crate itself. In cargo-gamma's copy of the
//! checkout, every package with mutants depends on gamma's runtime crate, so there the test reads
//! the graph of the checkout that gamma copied ([`xtask::unmutated_root`]). Known limit: a
//! `[patch]` entry, or a path dependency named `base` or `libm` that points outside the
//! workspace, passes by its name, since `--no-deps` lists only the workspace's packages.

use std::collections::{BTreeMap, BTreeSet};
use std::panic;
use std::process::Command;

use xtask::json::{self, Value};

/// Where the rule that `reference` depends on nothing but `base` is recorded.
const M0_SCAFFOLD: &str = "docs/exec-plans/active/m0-advection/plan.md, m0-scaffold";

/// The dependencies of one package of the workspace, by name.
#[derive(Debug, Default)]
struct Dependencies {
    /// Normal and build dependencies: built whenever the package is built, so the walk follows
    /// them.
    built: BTreeSet<String>,
    /// Dev-dependencies: built only into the package's own tests, examples and benchmarks.
    development: BTreeSet<String>,
}

/// Every package of the workspace, with its dependencies.
type Graph = BTreeMap<String, Dependencies>;

/// The graph of the workspace that holds this test, as `cargo metadata` reports it: of the
/// unmutated checkout in a cargo-gamma run.
fn workspace_graph() -> Graph {
    let root = xtask::unmutated_root();
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--locked", "--offline", "--format-version", "1"])
        .current_dir(&root)
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "`cargo metadata` fails in {}: {stderr}", root.display());
    let text = String::from_utf8(output.stdout).expect("cargo writes UTF-8 JSON");
    let graph = graph(&text);
    assert!(graph.contains_key("kernels"), "the workspace has a package `kernels`");
    assert!(graph.contains_key("reference"), "the workspace has a package `reference`");
    graph
}

/// The graph that the `cargo metadata` output `text` describes.
fn graph(text: &str) -> Graph {
    let metadata = json::parse(text).expect("`cargo metadata` writes JSON");
    let packages = metadata.get("packages").and_then(Value::as_array).expect("a package list");
    assert!(!packages.is_empty(), "a workspace has at least one package");
    let mut graph = Graph::new();
    for package in packages {
        let name = package.get("name").and_then(Value::as_str).expect("a package has a name");
        let list = package.get("dependencies").and_then(Value::as_array);
        let mut dependencies = Dependencies::default();
        for dependency in list.expect("a package has a dependency list") {
            let named = dependency.get("name").and_then(Value::as_str);
            let dependency_name = named.expect("a dependency has a name").to_owned();
            let kind = dependency.get("kind").and_then(Value::as_str);
            let _new = if kind == Some("dev") {
                dependencies.development.insert(dependency_name)
            } else {
                dependencies.built.insert(dependency_name)
            };
        }
        let previous = graph.insert(name.to_owned(), dependencies);
        assert!(previous.is_none(), "package `{name}` is listed once");
    }
    graph
}

/// Every crate that `package` or its tests use: its own normal, build and dev-dependencies, and
/// what those built into them, through the other packages of the workspace. Another package's
/// dev-dependencies are not built for `package`, so they are not followed. A crate from outside
/// the workspace is in the set, but its own dependencies are not: `deny.toml` and the lockfile
/// govern those (ADR-0001).
fn reachable(graph: &Graph, package: &str) -> BTreeSet<String> {
    let listed = graph.get(package);
    let root = listed.unwrap_or_else(|| panic!("`{package}` is a package of the workspace"));
    let mut found: BTreeSet<String> = root.development.iter().cloned().collect();
    let mut pending: Vec<String> =
        found.iter().filter(|name| graph.contains_key(name.as_str())).cloned().collect();
    pending.push(package.to_owned());
    // Each workspace package is pushed once when first found, and `package` once more at the
    // start, so the walk pops at most every package plus one.
    for _ in 0..=graph.len() {
        let Some(next) = pending.pop() else { break };
        let built = graph.get(&next).map(|dependencies| &dependencies.built);
        for dependency in built.into_iter().flatten() {
            if found.insert(dependency.clone()) && graph.contains_key(dependency) {
                pending.push(dependency.clone());
            }
        }
    }
    assert!(pending.is_empty(), "the walk from `{package}` expands each package once");
    // A dev-dependency can lead back to `package` itself, which is no dependency of its own.
    let _itself = found.remove(package);
    found
}

/// Fails unless every crate that `package` or its tests use ([`reachable`]) is in `allowed`.
/// `source` names the record of the rule, for the failure message.
fn assert_depends_only_on(graph: &Graph, package: &str, allowed: &[&str], source: &str) {
    assert!(!allowed.contains(&package), "`{package}` is not among its own dependencies");
    assert!(!source.is_empty(), "the rule for `{package}` names its record");
    let extra: Vec<String> = reachable(graph, package)
        .into_iter()
        .filter(|dependency| !allowed.contains(&dependency.as_str()))
        .collect();
    assert!(
        extra.is_empty(),
        "`{package}` depends on {extra:?}, but it may depend on nothing but {allowed:?} \
         ({source}): remove the dependency from its Cargo.toml, or from the package through \
         which it reaches `{package}`",
    );
}

// Goal: `kernels` reaches no crate but `base` and `libm`, so it can stay `no_std` and never
// depends on the mesh or another `std` crate. Method: walk the workspace graph from `kernels`.
#[test]
fn kernels_depends_only_on_base_and_libm() {
    let graph = workspace_graph();
    assert!(graph["kernels"].built.contains("libm"), "`kernels` depends on `libm` directly");
    assert_depends_only_on(&graph, "kernels", &["base", "libm"], "ADR-0038");
}

// Goal: `reference` reaches no crate but `base`, so it shares no code with what it checks.
// Method: walk the workspace graph from `reference`.
#[test]
fn reference_depends_only_on_base() {
    let graph = workspace_graph();
    let depends_on_base = graph["reference"].built.contains("base");
    assert!(depends_on_base, "`reference` depends on `base` directly");
    assert_depends_only_on(&graph, "reference", &["base"], M0_SCAFFOLD);
}

/// Metadata in the shape `cargo metadata` writes: `kernels` depends on `base`, which has picked
/// up `mesh` and a dev-dependency on `alloc-guard`; `kernels` has a dev-dependency on `solver`,
/// which depends on `kernels`, and a build dependency on `libm`.
const PLANTED: &str = r#"{"packages": [
    {"name": "kernels", "dependencies": [
        {"name": "base", "kind": null},
        {"name": "solver", "kind": "dev"},
        {"name": "libm", "kind": "build"}
    ]},
    {"name": "base", "dependencies": [
        {"name": "mesh", "kind": null},
        {"name": "alloc-guard", "kind": "dev"}
    ]},
    {"name": "alloc-guard", "dependencies": []},
    {"name": "mesh", "dependencies": [{"name": "base", "kind": null}]},
    {"name": "solver", "dependencies": [{"name": "kernels", "kind": null}]}
]}"#;

// Goal: the check is not vacuous: it finds a crate reached through another package and a
// dev-dependency of the checked crate, and skips another package's dev-dependencies. Method:
// plant such a graph, run the walk and the check on it, and read the check's failure message.
#[test]
fn a_dependency_through_another_package_is_found() {
    let graph = graph(PLANTED);
    let reached = reachable(&graph, "kernels");
    let expected = BTreeSet::from(["base", "libm", "mesh", "solver"].map(str::to_owned));
    assert_eq!(reached, expected, "the walk follows `base` to `mesh`, and not base's tests");
    let failure = panic::catch_unwind(|| {
        assert_depends_only_on(&graph, "kernels", &["base", "libm"], "ADR-0038");
    });
    let payload = failure.expect_err("`mesh` and `solver` fail the check");
    let message = payload.downcast_ref::<String>().expect("the check panics with a message");
    assert!(message.contains(r#"["mesh", "solver"]"#), "the message names both: {message}");
}
