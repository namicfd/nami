"""Libraries built for a target with no `std`, as `just bare-metal` builds them with cargo.

`bare_metal` builds its `libraries` for the platform //bazel:x86_64-unknown-none, on the stable
toolchain whatever channel the build selects, so that a dependency or a `cfg` that pulls in
`std` fails the build (ADR-0003). The target lies in `//...`, so every `bazel build` or
`bazel test` of `//...` builds it, bazel/check.sh and bazel/check-full.sh included. A pattern
such as `//...` skips a target that is incompatible with its platform without an error, so
bazel/check-full.sh, CI's form of the build, also names the target, which then fails. The
aspects of --config=check and --config=dylint follow `deps`, not `libraries`: they check the
libraries in the build's own platform only.
"""

def _bare_metal_transition_impl(_settings, _attr):
    return {
        "//command_line_option:platforms": [Label("//bazel:x86_64-unknown-none")],
        # The pinned nightly of --config=dylint has no standard library for the triple in
        # MODULE.bazel; cargo's bare-metal build is on the stable toolchain too.
        "@rules_rust//rust/toolchain/channel": "stable",
    }

_bare_metal_transition = transition(
    implementation = _bare_metal_transition_impl,
    inputs = [],
    outputs = [
        "//command_line_option:platforms",
        "@rules_rust//rust/toolchain/channel",
    ],
)

def _bare_metal_impl(ctx):
    if not ctx.attr.libraries:
        fail("{}: bare_metal needs at least one library".format(ctx.label))
    files = depset(transitive = [lib[DefaultInfo].files for lib in ctx.attr.libraries])
    return [DefaultInfo(files = files)]

bare_metal = rule(
    implementation = _bare_metal_impl,
    doc = "Builds `libraries` for x86_64-unknown-none, a target with no `std`.",
    attrs = {
        "libraries": attr.label_list(
            doc = "The rust_library targets to build for the platform.",
            cfg = _bare_metal_transition,
            mandatory = True,
        ),
    },
)
