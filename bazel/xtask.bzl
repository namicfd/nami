"""xtask tests: one compiled test binary, run by xtask_test.sh in a copy of its declared data."""

load("@crates//:crates.bzl", "all_crate_deps", "crate_edition")
load("@rules_rust//rust:defs.bzl", "rust_test")
load("@rules_shell//shell:sh_test.bzl", "sh_test")
load(":cargo_package.bzl", "LINTS")

# Every xtask test finds the root by these two manifests.
ROOT_MARKERS = ["//:Cargo.toml", "//xtask:Cargo.toml"]

# The tag of a test binary that runs only through xtask_test (.bazelrc filters it).
XTASK_TEST_BINARY = "xtask_test_binary"

# The environment a test needs to run rustup's cargo, clippy, rustfmt or nextest.
RUSTUP_ENV = ["PATH", "HOME", "RUSTUP_HOME", "CARGO_HOME", "RUSTUP_TOOLCHAIN"]

def xtask_test_binary(name, srcs = None, crate = None):
    """Compiles an xtask test binary: an integration test (`srcs`) or unit tests (`crate`).

    Args:
        name: the binary's name.
        srcs: an integration test's source files; or
        crate: the library or binary whose unit tests it holds.
    """
    dev_deps = all_crate_deps(normal_dev = True)
    rust_test(
        name = name,
        srcs = srcs,
        crate = crate,
        edition = crate_edition(),
        # Integration tests see the package's library and dependencies, as under cargo.
        deps = dev_deps if crate else (
            ["//xtask:xtask_lib"] + all_crate_deps(normal = True) + dev_deps
        ),
        lint_config = LINTS,
        # Run only through an xtask_test: .bazelrc's `--test_tag_filters` keeps `bazel test`
        # from running it on its own. Not `manual`: `//...` still builds it, so the clippy and
        # dylint aspects check the test code as `just clippy` and `just dylint` do.
        tags = [XTASK_TEST_BINARY],
    )

def xtask_test(name, binary, data = [], args = [], rustup = False, cached = True, size = "medium"):
    """Runs `binary` in a copied tree that holds only `data` and the root markers.

    Args:
        name: the test's name.
        binary: the test binary, from xtask_test_binary.
        data: the files of the checkout the test reads.
        args: arguments of the test binary, such as filters or `--skip`.
        rustup: whether the test runs rustup's tools from PATH: not hermetic.
        cached: whether Bazel may cache the result (False for undeclared tool versions).
        size: Bazel's test size.
    """
    # xtask_test.sh runs four test processes at a time.
    tags = ["cpu:4"]
    if rustup:
        tags += ["rustup", "no-remote"]
    if not cached:
        tags.append("external")
    sh_test(
        name = name,
        size = size,
        srcs = ["//bazel:xtask_test.sh"],
        args = ["$(rootpath :{})".format(binary), "$(rootpath //xtask:xtask)"] + args,
        data = [":" + binary, "//xtask:xtask"] + ROOT_MARKERS + data,
        env_inherit = RUSTUP_ENV if rustup else [],
        tags = tags,
    )

def skip(names):
    """libtest arguments that skip each of the names.

    Args:
        names: exact test names.

    Returns:
        a --skip argument for each name.
    """
    return [arg for name in names for arg in ["--skip", name]]
