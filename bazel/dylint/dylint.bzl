"""A dylint aspect, modelled on rules_rust's clippy aspect.

It runs the dylint driver (rustc with the lint libraries loaded) on every Rust target that
the command names, with the same arguments rules_rust gives rustc. The driver links against the
compiler, so the whole build must use the nightly that built it: `--config=dylint` selects the
nightly channel. Unlike `cargo dylint`, no fingerprint is needed: the lint library is an input of
every check, so an edit to the lints reruns them all.
"""

load("@rules_cc//cc:find_cc_toolchain.bzl", "use_cc_toolchain")
load("@rules_rust//rust/private:clippy.bzl", "get_clippy_ready_crate_info")
load("@rules_rust//rust/private:common.bzl", "rust_common")
load("@rules_rust//rust/private:providers.bzl", "LintsInfo")
load(
    "@rules_rust//rust/private:rustc.bzl",
    "collect_deps",
    "collect_inputs",
    "construct_arguments",
)
load(
    "@rules_rust//rust/private:utils.bzl",
    "determine_output_hash",
    "find_cc_toolchain",
    "find_toolchain",
)

def _dylint_aspect_impl(target, ctx):
    crate_info = get_clippy_ready_crate_info(target, ctx)
    if not crate_info:
        return []
    toolchain = find_toolchain(ctx)
    cc_toolchain, feature_configuration = find_cc_toolchain(ctx)
    dep_info, build_info, _ = collect_deps(
        deps = crate_info.deps.to_list(),
        proc_macro_deps = crate_info.proc_macro_deps.to_list(),
        aliases = crate_info.aliases,
        extra_named_deps = crate_info.extra_named_deps,
    )
    lint_flags = []
    lint_files = []
    if hasattr(ctx.rule.attr, "lint_config") and ctx.rule.attr.lint_config:
        lint_flags = ctx.rule.attr.lint_config[LintsInfo].rustc_lint_flags
        lint_files = ctx.rule.attr.lint_config[LintsInfo].rustc_lint_files
    compile_inputs, out_dir, build_env_files, build_flags_files, linkstamp_outs, ambiguous_libs = collect_inputs(
        ctx,
        ctx.rule.file,
        ctx.rule.files,
        depset([]),
        toolchain,
        cc_toolchain,
        feature_configuration,
        crate_info,
        dep_info,
        build_info,
        lint_files,
    )
    driver = ctx.executable._driver
    args, env = construct_arguments(
        ctx = ctx,
        attr = ctx.rule.attr,
        file = ctx.file,
        toolchain = toolchain,
        tool_file = driver,
        cc_toolchain = cc_toolchain,
        feature_configuration = feature_configuration,
        crate_info = crate_info,
        dep_info = dep_info,
        linkstamp_outs = linkstamp_outs,
        ambiguous_libs = ambiguous_libs,
        output_hash = determine_output_hash(crate_info.root, ctx.label),
        rust_flags = [],
        out_dir = out_dir,
        build_env_files = build_env_files,
        build_flags_files = build_flags_files,
        emit = ["dep-info", "metadata"],
        skip_expanding_rustc_env = True,
    )
    if crate_info.is_test:
        args.rustc_flags.add("--test")
    args.rustc_flags.add_all(lint_flags)
    marker = ctx.actions.declare_file(ctx.label.name + ".dylint.ok", sibling = crate_info.output)
    args.process_wrapper_flags.add("--touch-file", marker)
    library = ctx.file._library
    # nami has no dylint.toml; an empty one spares the library its `cargo metadata` lookup.
    env["DYLINT_TOML"] = ""
    env["DYLINT_LIBS"] = '["${{pwd}}/{}"]'.format(library.path)
    # The driver and the library link against the compiler's shared library.
    rustc_lib_dir = "${{pwd}}/{}".format(toolchain.rustc_lib.to_list()[0].dirname)
    extra_inputs = [library]
    macos = ctx.attr._macos[platform_common.ConstraintValueInfo]
    if ctx.target_platform_has_constraint(macos):
        # macOS drops DYLD_* variables when it starts a protected binary, such as the
        # sandbox-exec that Bazel's sandbox runs the action in, so the process wrapper sets
        # DYLD_LIBRARY_PATH itself, from a file, when it starts the driver.
        env_file = ctx.actions.declare_file(
            ctx.label.name + ".dylint.env",
            sibling = crate_info.output,
        )
        ctx.actions.write(env_file, "DYLD_LIBRARY_PATH={}\n".format(rustc_lib_dir))
        args.process_wrapper_flags.add("--env-file", env_file)
        extra_inputs.append(env_file)
    else:
        env["LD_LIBRARY_PATH"] = rustc_lib_dir
    ctx.actions.run(
        executable = ctx.executable._process_wrapper,
        inputs = depset(extra_inputs, transitive = [compile_inputs, toolchain.rustc_lib]),
        outputs = [marker],
        env = env,
        tools = [driver],
        arguments = args.all,
        mnemonic = "Dylint",
        progress_message = "Dylint %{label}",
        toolchain = "@rules_rust//rust:toolchain_type",
    )
    return [OutputGroupInfo(dylint_checks = depset([marker]))]

dylint_aspect = aspect(
    fragments = ["cpp"],
    attrs = {
        "_driver": attr.label(
            default = Label("//bazel/dylint:driver"),
            executable = True,
            cfg = "exec",
        ),
        "_error_format": attr.label(
            default = Label("@rules_rust//rust/settings:error_format"),
        ),
        "_extra_rustc_flag": attr.label(
            default = Label("@rules_rust//rust/settings:extra_rustc_flag"),
        ),
        "_library": attr.label(
            default = Label("//lints:nami_lints_for_platform"),
            allow_single_file = True,
            cfg = "exec",
        ),
        "_macos": attr.label(
            default = Label("@platforms//os:macos"),
        ),
        "_per_crate_rustc_flag": attr.label(
            default = Label("@rules_rust//rust/settings:per_crate_rustc_flag"),
        ),
        "_process_wrapper": attr.label(
            default = Label("@rules_rust//util/process_wrapper"),
            executable = True,
            cfg = "exec",
        ),
    },
    required_providers = [
        [rust_common.crate_info],
        [rust_common.test_crate_info],
    ],
    toolchains = [
        str(Label("@rules_rust//rust:toolchain_type")),
    ] + use_cc_toolchain(mandatory = False),
    implementation = _dylint_aspect_impl,
)
