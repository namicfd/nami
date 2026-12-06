"""`rustup_toolchains`: the toolchains that rules_rust pins, laid out for a rustup home.

xtask's tests run rustup's interface: `cargo`, `cargo clippy`, `cargo fmt` and `rustfmt`, with a
`+<toolchain>` argument or a `rust-toolchain.toml` (bazel/README.md, "xtask's tests"). rustup
runs a toolchain that it finds in `$RUSTUP_HOME/toolchains/<name>`, whoever put it there, so the
test wrappers give it these, and no other (bazel/hermetic.sh): an attempt to install one fails.

Each toolchain is a repository of rules_rust: its `lib` directory is linked in, and each program
of its `bin`, not downloaded again. rules_rust's repositories expose no target that holds a whole
tree, so this one does: `:toolchains` holds every file of `bin` and `lib`, but the rustc-dev
component's, which only the dylint driver links against and which no test runs. That component
is the last archive rules_rust unpacks, so the repository's `manifest.in` lists its files; the
rule checks that it does, and fails otherwise.

One exception: with `rustfmt_version` set, rules_rust puts the nightly's rustfmt and cargo-fmt
into every toolchain, and the nightly's rustfmt cannot load the stable compiler's library. A
rustup toolchain has its own, so `components` replaces those programs with the ones of the
toolchain's own rustfmt archive, pinned by the sha256 that MODULE.bazel gives rules_rust.
"""

# The directory of the rustc-dev component's sources, which only its manifest lists.
RUSTC_DEV_SOURCES = "lib/rustlib/rustc-src/"

# Where static.rust-lang.org keeps a release's component archives.
DIST = "https://static.rust-lang.org/dist/"

def _component_programs(rctx, version, archive, sha256):
    """Unpacks a component archive of `version`; returns its programs by name, as paths."""
    stem = archive.removesuffix(".tar.xz")
    if stem == archive or not stem.endswith("-{}-{}".format(version, rctx.attr.target)):
        fail("{}: {} is no .tar.xz archive of {} for {}".format(
            rctx.attr.name,
            archive,
            version,
            rctx.attr.target,
        ))
    component = stem.removesuffix("-{}-{}".format(version, rctx.attr.target))
    output = "components/{}/{}".format(version, component)
    rctx.download_and_extract(url = DIST + archive, sha256 = sha256, output = output)
    found = [
        entry
        for entry in rctx.path("{}/{}".format(output, stem)).readdir()
        if entry.basename.startswith(component)
    ]
    if len(found) != 1:
        fail("{}: {} holds {} component directories, not one".format(
            rctx.attr.name,
            archive,
            len(found),
        ))
    return {program.basename: program for program in found[0].get_child("bin").readdir()}

def _rustup_toolchains_impl(rctx):
    excluded = []
    names = []
    for label, version in rctx.attr.toolchains.items():
        tools = rctx.path(label).dirname.dirname
        name = "{}-{}".format(version, rctx.attr.target)
        names.append(name)
        programs = {program.basename: program for program in tools.get_child("bin").readdir()}
        for archive in rctx.attr.components.get(version, []):
            if archive not in rctx.attr.sha256s:
                fail("{}: no sha256 for {}".format(rctx.attr.name, archive))
            programs.update(_component_programs(
                rctx,
                version,
                archive,
                rctx.attr.sha256s[archive],
            ))
        for program, path in programs.items():
            rctx.symlink(path, "toolchains/{}/bin/{}".format(name, program))
        rctx.symlink(tools.get_child("lib"), "toolchains/{}/lib".format(name))
        manifest = rctx.read(tools.get_child("manifest.in")).splitlines()
        files = [line.removeprefix("file:") for line in manifest if line]
        if not [path for path in files if path.startswith(RUSTC_DEV_SOURCES)]:
            fail(("{}: {} does not list rustc-dev's files ({}); rules_rust's layout changed, " +
                  "see bazel/rust_tools.bzl").format(rctx.attr.name, tools, RUSTC_DEV_SOURCES))
        excluded += ["toolchains/{}/{}".format(name, path) for path in files]
    if len({name: None for name in names}) != len(names):
        fail("{}: two toolchains share a name: {}".format(rctx.attr.name, names))
    default = "{}-{}".format(rctx.attr.default, rctx.attr.target)
    if default not in names:
        fail("{}: the default toolchain {} is none of {}".format(rctx.attr.name, default, names))
    rctx.file("ROOT", "The toolchains are in toolchains/, beside this file.\n")

    # rustup's settings: the toolchain that runs where no `+<toolchain>`, RUSTUP_TOOLCHAIN or
    # rust-toolchain.toml names one, such as in a scratch crate below TMPDIR.
    rctx.file("settings.toml", """\
version = "12"
default_toolchain = "{}"
profile = "minimal"

[overrides]
""".format(default))
    rctx.file("BUILD.bazel", """\
exports_files(["ROOT"])

filegroup(
    name = "toolchains",
    srcs = ["ROOT", "settings.toml"] + glob(
        ["toolchains/*/bin/**", "toolchains/*/lib/**"],
        exclude = {excluded},
    ),
    visibility = ["//visibility:public"],
)
""".format(excluded = repr(excluded)))

rustup_toolchains = repository_rule(
    implementation = _rustup_toolchains_impl,
    attrs = {
        "components": attr.string_list_dict(
            doc = "Component archives whose programs replace rules_rust's, by version, such " +
                  "as `rustfmt-1.100.0-x86_64-unknown-linux-gnu.tar.xz`.",
        ),
        "default": attr.string(
            doc = "The version of the default toolchain, as rust-toolchain.toml pins it.",
            mandatory = True,
        ),
        "sha256s": attr.string_dict(
            doc = "The sha256 of each archive of `components`: MODULE.bazel's RUST_SHA256S.",
        ),
        "target": attr.string(
            doc = "The target triple of every toolchain, the host's: `x86_64-unknown-linux-gnu` " +
                  "or the macOS jobs' `aarch64-apple-darwin` (bazel/bazel.sh).",
            mandatory = True,
        ),
        "toolchains": attr.label_keyed_string_dict(
            doc = "A file in `bin/` of each rules_rust tools repository, and the toolchain's " +
                  "version or channel, such as `1.100.0` or `nightly-2026-08-20`.",
            mandatory = True,
        ),
    },
    doc = "rules_rust's toolchains, each as `toolchains/<version>-<target>` of a rustup home.",
)
