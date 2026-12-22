"""xtask tests: one compiled test binary, run by xtask_test.sh in a copy of its declared data, in
the hermetic environment of bazel/hermetic.sh."""

load("@crates//:crates.bzl", "all_crate_deps", "crate_edition")
load("@rules_rust//rust:defs.bzl", "rust_test")
load("@rules_shell//shell:sh_test.bzl", "sh_test")
load(":cargo_package.bzl", "HERMETIC", "LINTS", "RUN_BY_WRAPPER", "by_host")

# Every xtask test finds the root by these two manifests.
ROOT_MARKERS = ["//:Cargo.toml", "//xtask:Cargo.toml"]

# The pinned tools of bazel/hermetic.sh, which every xtask test and checkout test gets, by host:
# rustup over the toolchains that rules_rust pins, cargo-nextest, and on Linux git. On the macOS
# jobs' host, git is the base's: a known gap (ADR-20261206-1406).
_LINUX = struct(
    nextest = "@cargo_nextest//:cargo-nextest",
    rustup = "@rustup//file",
    toolchains = "@rustup_toolchains",
    git = "@test_tools",
)
_MACOS = struct(
    nextest = "@cargo_nextest_macos//:cargo-nextest",
    rustup = "@rustup_macos//file",
    toolchains = "@rustup_toolchains_macos",
    git = None,
)

def _pinned(host):
    """The pinned tools' targets: the markers, whose runfiles paths name the trees, and trees."""
    tools = [host.nextest, host.rustup]
    tools += [host.toolchains + "//:ROOT", host.toolchains + "//:toolchains"]
    if host.git:
        tools += [host.git + "//:ROOT", host.git + "//:tree"]
    return tools

def _options(host):
    """bazel/hermetic.sh's options that name the host's pinned tools."""
    options = [
        "--toolchains",
        "$(rootpath {}//:ROOT)".format(host.toolchains),
        "--rustup",
        "$(rootpath {})".format(host.rustup),
        "--nextest",
        "$(rootpath {})".format(host.nextest),
    ]
    if host.git:
        options += ["--tools", "$(rootpath {}//:ROOT)".format(host.git)]
    return options

PINNED_TOOLS = by_host(_pinned(_LINUX), _pinned(_MACOS))

# For a test whose cargo links a binary, the C compiler that goes on its PATH as `cc`
# (bazel/hermetic.sh). On Linux it is the gcc of the pinned C toolchain that MODULE.bazel
# registers and the build links with, @c_toolchain's bin/gcc, with the files a link reads:
# named by its label, because rules_cc's `$(CC)` is its path in the execution root, which a
# test's runfiles do not hold. On macOS `$(CC)` is a relative path to a wrapper script that the
# test's files do not hold either, so it is the image's clang, a known gap (ADR-20261206-1406,
# point 4).
_LINUX_CC = "@c_toolchain//:bin/gcc"
_LINUX_CC_FILES = "@c_toolchain//:linker_files"
_MACOS_CC = "/usr/bin/clang"

def hermetic_options(cc = False):
    """The options of bazel/hermetic.sh that give a test the pinned tools.

    Args:
        cc: whether the test links a binary, and so needs a C compiler as `cc`: on Linux the
            pinned C toolchain's gcc, on macOS the image's /usr/bin/clang.

    Returns:
        the options, ending with `--`.
    """
    # The scratch directory, with the copy of the checkout and cargo's and rustup's homes: below
    # /tmp, never below the output base, which may lie below a home or a checkout whose cargo
    # configuration cargo would read.
    options = ["--scratch-parent", "/tmp"] + by_host(_options(_LINUX), _options(_MACOS))
    if cc:
        options += by_host(["--cc", "$(rootpath {})".format(_LINUX_CC)], ["--cc", _MACOS_CC])
    return options + ["--"]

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
        lint_config = LINTS,
        # Run only through an xtask_test: .bazelrc's `--test_tag_filters` keeps `bazel test`
        # from running it on its own. Not `manual`: `//...` still builds it, so the clippy and
        # dylint aspects check the test code as `just clippy` and `just dylint` do.
        tags = [RUN_BY_WRAPPER],
    )

def xtask_test(name, binary, data = [], args = [], cc = False, size = "medium"):
    """Runs `binary` in a copied tree that holds only `data` and the root markers.

    Args:
        name: the test's name.
        binary: the test binary, from xtask_test_binary.
        data: the files of the checkout the test reads.
        args: arguments of the test binary, such as filters or `--skip`.
        cc: whether the test links a binary, and so needs a C compiler as `cc`: on Linux the
            pinned C toolchain's gcc, on macOS the image's /usr/bin/clang.
        size: Bazel's test size.
    """
    sh_test(
        name = name,
        size = size,
        srcs = ["//bazel:xtask_test.sh"],
        args = hermetic_options(cc = cc) + [
            "$(rootpath :{})".format(binary),
            "$(rootpath //xtask:xtask)",
        ] + args,
        data = [":" + binary, "//xtask:xtask", HERMETIC] + PINNED_TOOLS + ROOT_MARKERS + data +
               (by_host([_LINUX_CC, _LINUX_CC_FILES], []) if cc else []),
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
