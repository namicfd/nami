"""xtask tests: one compiled test binary, run by xtask_test.sh in a copy of its declared data."""

load("@rules_rust//rust:defs.bzl", "rust_test")
load("@rules_shell//shell:sh_test.bzl", "sh_test")
load(":crate.bzl", "LINTS")

# Every xtask test finds the root by these two manifests.
ROOT_MARKERS = ["//:Cargo.toml", "//xtask:Cargo.toml"]

# The environment a test needs to run rustup's cargo, clippy, rustfmt or nextest.
RUSTUP_ENV = ["PATH", "HOME", "RUSTUP_HOME", "CARGO_HOME", "RUSTUP_TOOLCHAIN"]

def xtask_test_binary(name, srcs = None, crate = None):
    """Compiles an xtask test binary: an integration test (`srcs`) or the unit tests (`crate`).

    Args:
        name: the binary's name.
        srcs: an integration test's source files; or
        crate: the library whose unit tests it holds.
    """
    rust_test(
        name = name,
        srcs = srcs,
        crate = crate,
        edition = "2024",
        # Integration tests see the package's dependencies, as under cargo.
        deps = [] if crate else ["//xtask:xtask_lib", "@crates//:proc-macro2", "@crates//:syn"],
        lint_config = LINTS,
        # Run only through the sh_test; .bazelrc filters the tag out of `bazel test`.
        tags = ["xtask_bin"],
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
