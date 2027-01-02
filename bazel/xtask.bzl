"""xtask tests: one compiled test binary, run by xtask_test.sh in a copy of its declared data, in
the hermetic environment of bazel/hermetic.sh."""

load("@crates//:crates.bzl", "all_crate_deps", "crate_edition")
load("@rules_rust//rust:defs.bzl", "rust_test")
load("@rules_shell//shell:sh_test.bzl", "sh_test")
load(":cargo_package.bzl", "HERMETIC", "RUN_BY_WRAPPER", "on_linux")

# Every xtask test finds the root by these two manifests.
ROOT_MARKERS = ["//:Cargo.toml", "//xtask:Cargo.toml"]

# The pinned tools of bazel/hermetic.sh, which every xtask test and checkout test gets: rustup over
# the toolchains that rules_rust pins, and git from Ubuntu's packages. The markers' runfiles paths
# name the trees.
PINNED_TOOLS = on_linux([
    "@rustup//file",
    "@rustup_toolchains//:ROOT",
    "@rustup_toolchains//:toolchains",
    "@test_tools//:MARKER",
    "@test_tools//:tree",
])

def hermetic_options():
    """The options of bazel/hermetic.sh that give a test the pinned tools.

    Returns:
        the options, ending with `--`.
    """
    # The scratch directory, with the copy of the checkout and cargo's and rustup's homes: below
    # /tmp, never below the output base, which may lie below a home or a checkout whose cargo
    # configuration cargo would read.
    return [
        "--scratch-parent",
        "/tmp",
        "--toolchains",
        "$(rootpath @rustup_toolchains//:ROOT)",
        "--rustup",
        "$(rootpath @rustup//file)",
        "--tools",
        "$(rootpath @test_tools//:MARKER)",
        "--",
    ]

def xtask_test_binary(name, srcs = None, crate = None, deps = []):
    """Compiles an xtask test binary: an integration test (`srcs`) or unit tests (`crate`).

    Args:
        name: the binary's name.
        srcs: an integration test's source files; or
        crate: the library or binary whose unit tests it holds.
        deps: the workspace packages among xtask's dev-dependencies that the binary uses, as
            Bazel labels; crate_universe's dev-dependencies hold only crates.io and git crates.
    """
    dev_deps = all_crate_deps(normal_dev = True) + deps
    rust_test(
        name = name,
        srcs = srcs,
        crate = crate,
        edition = crate_edition(),
        # Integration tests see the package's library and dependencies, as under cargo.
        deps = dev_deps if crate else (
            ["//xtask:xtask_lib"] + all_crate_deps(normal = True) + dev_deps
        ),
        lint_config = "//xtask:cargo_lints",
        # Run only through an xtask_test: .bazelrc's `--test_tag_filters` keeps `bazel test`
        # from running it on its own. Not `manual`: `//...` still builds it, so the clippy
        # aspect checks the test code.
        tags = [RUN_BY_WRAPPER],
    )

def xtask_test(name, binary, data = [], args = [], size = "medium"):
    """Runs `binary` in a copied tree that holds only `data` and the root markers.

    Args:
        name: the test's name.
        binary: the test binary, from xtask_test_binary.
        data: the files of the checkout the test reads.
        args: arguments of the test binary, such as filters or `--skip`.
        size: Bazel's test size.
    """
    sh_test(
        name = name,
        size = size,
        srcs = ["//bazel:xtask_test.sh"],
        args = hermetic_options() + [
            "$(rootpath :{})".format(binary),
            "$(rootpath //xtask:xtask)",
        ] + args,
        data = [":" + binary, "//xtask:xtask", HERMETIC] + PINNED_TOOLS + ROOT_MARKERS + data,
        # xtask_test.sh runs four test processes at a time.
        tags = ["cpu:4"],
    )

def skip(names):
    """libtest arguments that skip each of the names.

    Args:
        names: exact test names.

    Returns:
        a --skip argument for each name.
    """
    return [arg for name in names for arg in ["--skip", name]]
