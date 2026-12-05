//! The crate graph keeps the layers apart where the compiler does not (ADR-0038).
//!
//! A `no_std` crate can depend on a `std` crate, so nothing but this test stops `kernels` from
//! depending on `mesh` or any other `std` crate (`solver` already depends on `kernels`, so cargo
//! refuses that cycle itself). `reference` checks the solver, so it shares no code with it beyond
//! `base` (`docs/exec-plans/active/m0-advection/plan.md`, "m0-scaffold"). The test reads the
//! graph from `cargo metadata` and follows the dependencies that are built into a crate, normal
//! and build ones, through the workspace's packages; a dev-dependency is built only into the
//! crate's tests.

use std::collections::{BTreeMap, BTreeSet};
use std::panic;
use std::process::Command;

use xtask::json::{self, Value};

/// Where the rule that `reference` depends on nothing but `base` is recorded.
const M0_SCAFFOLD: &str = "docs/exec-plans/active/m0-advection/plan.md, m0-scaffold";

/// Every package of the workspace, with the names of the dependencies built into it.
type Graph = BTreeMap<String, BTreeSet<String>>;

/// The graph of the workspace that holds this test, as `cargo metadata` reports it.
fn workspace_graph() -> Graph {
    let root = xtask::workspace_root();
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
        let dependencies = package.get("dependencies").and_then(Value::as_array);
        let built: BTreeSet<String> = dependencies
            .expect("a package has a dependency list")
            .iter()
            .filter(|dependency| dependency.get("kind").and_then(Value::as_str) != Some("dev"))
            .map(|dependency| {
                let dependency_name = dependency.get("name").and_then(Value::as_str);
                dependency_name.expect("a dependency has a name").to_owned()
            })
            .collect();
        let previous = graph.insert(name.to_owned(), built);
        assert!(previous.is_none(), "package `{name}` is listed once");
    }
    graph
}

/// Every crate built into `package`, directly or through other packages of the workspace. A
/// crate from outside the workspace is in the set, but its own dependencies are not: `deny.toml`
/// and the lockfile govern those (ADR-0001).
fn reachable(graph: &Graph, package: &str) -> BTreeSet<String> {
    assert!(graph.contains_key(package), "`{package}` is a package of the workspace");
    let mut found = BTreeSet::new();
    let mut pending = vec![package.to_owned()];
    // Only workspace packages are pushed, each once, when first found, so the walk pops at most
    // every package and then once more to find `pending` empty.
    for _ in 0..=graph.len() {
        let Some(next) = pending.pop() else { break };
        for dependency in graph.get(&next).into_iter().flatten() {
            if found.insert(dependency.clone()) && graph.contains_key(dependency) {
                pending.push(dependency.clone());
            }
        }
    }
    assert!(pending.is_empty(), "the walk from `{package}` expands each package once");
    assert!(!found.contains(package), "`{package}` does not depend on itself");
    found
}

/// Fails unless the crates built into `package` are all in `allowed`. `source` names the record
/// of the rule, for the failure message.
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
    assert!(graph["kernels"].contains("libm"), "`kernels` depends on `libm` directly");
    assert_depends_only_on(&graph, "kernels", &["base", "libm"], "ADR-0038");
}

// Goal: `reference` reaches no crate but `base`, so it shares no code with what it checks.
// Method: walk the workspace graph from `reference`.
#[test]
fn reference_depends_only_on_base() {
    let graph = workspace_graph();
    assert!(graph["reference"].contains("base"), "`reference` depends on `base` directly");
    assert_depends_only_on(&graph, "reference", &["base"], M0_SCAFFOLD);
}

/// Metadata in the shape `cargo metadata` writes: `kernels` depends on `base`, which has picked
/// up `mesh`, a dev-dependency on `solver`, and a build dependency on `libm`.
const PLANTED: &str = r#"{"packages": [
    {"name": "kernels", "dependencies": [
        {"name": "base", "kind": null},
        {"name": "solver", "kind": "dev"},
        {"name": "libm", "kind": "build"}
    ]},
    {"name": "base", "dependencies": [{"name": "mesh", "kind": null}]},
    {"name": "mesh", "dependencies": [{"name": "base", "kind": null}]},
    {"name": "solver", "dependencies": [{"name": "kernels", "kind": null}]}
]}"#;

// Goal: the check is not vacuous: it finds a crate reached through another package, and
// skips dev-dependencies. Method: plant such a graph and run the walk and the check on it.
#[test]
fn a_dependency_through_another_package_is_found() {
    let graph = graph(PLANTED);
    let reached = reachable(&graph, "kernels");
    let expected = BTreeSet::from(["base", "libm", "mesh"].map(str::to_owned));
    assert_eq!(reached, expected, "the walk follows `base` to `mesh` and skips the dev-dependency");
    let failure = panic::catch_unwind(|| {
        assert_depends_only_on(&graph, "kernels", &["base", "libm"], "ADR-0038");
    });
    assert!(failure.is_err(), "`mesh`, reached through `base`, fails the check");
}
