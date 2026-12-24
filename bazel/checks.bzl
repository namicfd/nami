"""Checks of the checkout as tests: tidy's parts, cargo deny and the determinism hash."""

load("@rules_shell//shell:sh_binary.bzl", "sh_binary")
load("@rules_shell//shell:sh_test.bzl", "sh_test")
load(":cargo_package.bzl", "HERMETIC", "by_host")
load(":xtask.bzl", "PINNED_TOOLS", "ROOT_MARKERS", "hermetic_options")

def checkout_test(name, data, args, size = "medium"):
    """Runs `xtask <args>` in a copied tree that holds only `data`, with the pinned tools of
    bazel/hermetic.sh.

    Args:
        name: the test's name.
        data: the files of the checkout the command reads, the root markers included.
        args: the xtask command and its arguments.
        size: Bazel's test size. `medium` stops a test after 300 s; `small` stops it after 60 s,
            which tidy's sources part can exceed on a loaded macOS runner.
    """
    sh_test(
        name = name,
        size = size,
        srcs = ["//bazel:checkout_test.sh"],
        args = hermetic_options() + ["$(rootpath //xtask:xtask)"] + args,
        data = ["//xtask:xtask", HERMETIC] + PINNED_TOOLS + data,
    )

def tidy_test(name, part, data):
    """Runs `cargo xtask tidy --part <part>` over `data`, the files that part reads.

    Args:
        name: the test's name.
        part: the tidy part: sources, documents or references.
        data: the files the part reads (traced; bazel/README.md says how).
    """
    checkout_test(name = name, data = data, args = ["tidy", "--part", part])

def fmt_test(name, data):
    """Runs `cargo xtask fmt --check` over `data`: the workspace, `lints/`
    and its UI cases, with the rustfmt of the nightly that `lints/rust-toolchain.toml` pins,
    through the pinned rustup (bazel/rust_tools.bzl).

    Args:
        name: the test's name.
        data: the files the formatter reads: every Rust source and manifest, and the pins.
    """
    checkout_test(name = name, data = data, args = ["fmt", "--check"])

def determinism_hash(name, examples_package, examples, hashes):
    """The determinism hash of the canonical problem set (ADR-0005, `xtask/src/determinism.rs`).

    The test `name` runs the set twice with the examples that Bazel built and compares both runs'
    hashes with `hashes`. `bazel run` of `<name>_write` writes that file with the same program.

    With --config=release the test says so to the program, whose message then names the profile.
    It lies in no package that --config=release-checked tests, so the program never meets that
    profile, which it would call `release` too.

    Args:
        name: the test's name.
        examples_package: the package of the examples, as a path from the root.
        examples: the names of the examples that the set runs (`PROBLEMS`). One that is missing
            fails the first problem that names it.
        hashes: the file that holds the hashes, in that package.
    """
    binaries = ["//{}:{}_example".format(examples_package, example) for example in examples]
    checkout_test(
        name = name,
        args = ["determinism", "--examples", examples_package] + select({
            "//bazel:optimised": ["--profile", "release"],
            "//conditions:default": [],
        }),
        data = ROOT_MARKERS + binaries + ["//{}:{}".format(examples_package, hashes)],
    )
    sh_binary(
        name = name + "_write",
        srcs = ["//bazel:determinism_write.sh"],
        args = ["$(rootpath //xtask:xtask)", examples_package],
        data = ["//xtask:xtask"] + binaries,
    )

def deny_test(name, metadata, manifest, config):
    """Runs `cargo deny --offline check bans licenses sources` on a graph of crate_sources.

    Args:
        name: the test's name.
        metadata: the graph: a metadata file of @crate_sources.
        manifest: the graph's root manifest, below the workspace.
        config: the deny.toml to check against.
    """
    sh_test(
        name = name,
        size = "small",
        srcs = ["//bazel/deny:deny_test.sh"],
        # The scratch directory's parent, which deny_test.sh copies the workspace below so that
        # no cargo configuration lies above it (as hermetic_options's --scratch-parent); then the
        # release binary for the platform: Linux's, or the macOS jobs'.
        args = ["/tmp"] + by_host(
            ["$(rootpath @cargo_deny//:cargo-deny)"],
            ["$(rootpath @cargo_deny_macos//:cargo-deny)"],
        ) + [
            "$(rootpath {})".format(metadata),
            "$(rootpath {})".format(config),
            manifest,
        ],
        data = by_host(["@cargo_deny//:cargo-deny"], ["@cargo_deny_macos//:cargo-deny"]) + [
            HERMETIC,
            config,
            metadata,
            "@crate_sources//:top_level_files",
            "@crate_sources//:workspace",
        ],
    )
