//! `cargo xtask determinism`: the determinism hash of the canonical problem set (ADR-0005).
//!
//! The command runs each problem of [`PROBLEMS`] with the example problem binary that it names,
//! `advection`, `burgers`, `euler` or `shallow` (`crates/solver/examples/<name>.rs`), then runs the
//! whole set a second time, and hashes the outputs of each run. nami has no random numbers: a
//! problem's configuration is its seed, so the second run is the same-seed rerun, and it must give
//! the same bits. It then compares the hashes with [`HASHES_FILE`], which the gate on Linux
//! (`x86_64`) checked when the commit merged; on Linux `aarch64` the same comparison is the
//! cross-platform one (ADR-0005, Enforcement). With `--write`, after the rerun, it writes the
//! hashes to that file instead.
//!
//! **The gate's build is Bazel's.** `--examples <directory>` names the directory that holds the
//! example problem binaries that Bazel built, `<example>_example`, and the command runs those and
//! builds nothing. `bazel test //:determinism` runs it so, in every run of `//...` and with
//! `--config=release` too, and `bazel run //:determinism_write` writes the file
//! (`bazel/checks.bzl`, ADR-20261222-2121). Without `--examples`, the command runs only the
//! matrix's builds, through cargo: `--profile`, `--target-cpu` and `--miri`.
//!
//! **The hash** covers the data, not the index, whose commit and dirty flag change with every
//! commit (ADR-0041, point 8). It covers the data in global order, so that it does not depend on
//! how the domain is cut into blocks, or the blocks into record files. Each checkpoint adds, in
//! order, its variables and its global cells along x, y and z as little-endian `u32`, then each
//! value's bits as a little-endian `u64`, variable by variable, and within one z, then y, then x
//! from low to high. After the checkpoints, in the order of their numbers, the diagnostics file,
//! the run's `scalars` output, adds its length as a little-endian `u64` and its bytes: it holds
//! what no output does, each step's time step and the conservation totals, a reduction (ADR-0005,
//! point 4; ADR-0039), and its text has no field that differs between runs, such as a clock. A
//! problem's hash is the FNV-1a 64 hash of all that; it detects every change of one byte, and any
//! other change but with a chance of 2^-64.
//!
//! **A change of the hashes** is a change of output bits or the diagnostics file. The pull
//! request that makes it runs `bazel run //:determinism_write` and commits the file. When it
//! changes or removes a hash line that `main`'s file has, or changes `RESULTS_VERSION`, CI
//! labels it `changes-results`, and it waits for a human (ADR-0005, point 8; ADR-0008). A new
//! problem's line or an edited comment alone is not labelled (ADR-20261217-1026).
//!
//! **`RESULTS_VERSION`.** With `--results-version <base>`, the command runs no problem: it
//! compares the tree's [`HASHES_FILE`] with that of the commit `base`, and when the tree changes
//! or removes a hash line that the base has, it fails unless `RESULTS_VERSION` in
//! [`RESULTS_VERSION_FILE`] is the base's plus one (ADR-20261217-0324). A new problem's line or
//! an edited comment needs no increment, and the `changes-results` label plays no part. `ci`'s
//! gate runs it, with the base that `check-pr` takes.
//!
//! **The matrix.** With `--target-cpu`, `--profile` or `--miri`, the command builds and runs
//! the example otherwise than the gate does, and compares its hashes with the same file, which
//! holds the gate's: those of [`GATE_BUILD`] ([`Build`]). `--target-cpu <cpu>` builds for
//! another CPU, such as `x86-64`, which has no FMA, so that a multiply and an add contracted
//! into one would show. `--profile <profile>` builds with another cargo profile, such as
//! `release`. `--miri` runs [`MIRI_PROBLEM`] alone under Miri, on the dylint library's pinned
//! nightly and for [`MIRI_TARGET`]; Miri's seed randomises the rounding of the float
//! operations that have no guaranteed precision and the payloads of NaNs, and the rerun takes
//! another seed. The post-merge workflow runs each of them on Linux `x86_64`, and nightly
//! `--profile dev` and `--profile release` on Linux `aarch64`, all through cargo
//! (ADR-0005, ADR-0009). A difference fails the run, and its message names the build: against the
//! gate's when it differs from the file, or for a rerun that gives other bits, with Miri's two
//! seeds.
//!
//! **What it misses.** Code that the set does not run, such as another problem, scheme or equation
//! system, until a problem that runs it joins the set. What a checkpoint's index holds beyond the
//! layout of its data, such as its time and its step, and the run's `configuration.toml`. A new
//! problem's first hash, which no label shows to a human (ADR-20261217-1026), and any change of a
//! hash in a fork's pull request, which CI does not label. Bits that move on a
//! path no canonical problem runs, which keep `RESULTS_VERSION`; and an increment of it that no
//! changed line calls for. Nothing posts the convergence numbers before and after a change of
//! the hashes, which ADR-0008 asks for: the pull request's author gives them. A difference that
//! only another build than the gate's shows does not fail the pull request. It fails the post-merge
//! workflow if that runs the build: `target-cpu=x86-64`, the `release` profile, or Miri with
//! [`MIRI_PROBLEM`] alone, on Linux `x86_64`; the `dev` or the `release` profile on Linux
//! `aarch64`. Nothing compares the hashes of any other build, such as one with the
//! `release-checked` profile or for another target CPU.
//!
//! This command reads `.ndf` checkpoints of major version [`FORMAT_MAJOR`] from the bytes that
//! ADR-20261217-0003 documents, and the blocks' Morton keys of ADR-0038, with a reader of its own,
//! so that the hash does not trust nami's. An output of another major version fails it: such a
//! change of the format changes this reader in the same pull request.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, process, slice};

use crate::fmt::{pinned_nightly, toolchain_argument};
use crate::hook::TOOLCHAIN_VARIABLES;

/// The file that holds the hashes, from the workspace root.
pub const HASHES_FILE: &str = "crates/solver/determinism.txt";

/// The major version of the `.ndf` format that this command reads (ADR-20261217-0003).
pub const FORMAT_MAJOR: u32 = 1;

/// The checkpoint output of each problem's configuration: its directory in the run's.
pub const CHECKPOINTS_NAME: &str = "restart";

/// The diagnostics file of a run: the `scalars` output `log` of each problem's configuration.
pub const DIAGNOSTICS_NAME: &str = "log.jsonl";

/// The comment at the top of [`HASHES_FILE`], which `--write` writes.
const HASHES_HEAD: &str = "\
# The determinism hashes of the canonical problem set (ADR-0005), one line per problem, as
# `bazel run //:determinism_write` writes them (xtask/src/determinism.rs). A changed line is a
# change of output bits or the diagnostics file: CI labels the pull request `changes-results`,
# and RESULTS_VERSION in crates/solver/src/output.rs goes up by one (ADR-0041, point 6, as
# ADR-20261217-0324 amends it).
";

/// The directory of the example problem binaries, from the workspace root.
const EXAMPLES: &str = "crates/solver/examples";

/// One problem of the canonical set: a configuration of an example problem binary.
#[derive(Clone, Copy, Debug)]
pub struct Problem {
    /// Its name in [`HASHES_FILE`]: lower-case words joined by dashes, the first its example's.
    pub name: &'static str,
    /// The example that runs it, `<example>.rs` in `EXAMPLES`.
    pub example: &'static str,
    /// The configuration, without `run.directory`, which the command sets for each run.
    pub configuration: &'static str,
}

/// The canonical problem set: the example `advection` along each axis, with both profiles,
/// speeds of either sign and several Courant numbers, and the examples `burgers`, `euler` and
/// `shallow`, each with a few outputs.
///
/// The pulse with a negative speed runs along x as well as y, so that a change confined to
/// the pulse profile or a negative speed along x changes a hash too.
///
/// The first four run M0's combination: donor cell, LLF and forward Euler. Then comes one
/// problem per component that M0b adds, named after it: HLLE (with donor cell and forward
/// Euler), PLM with the minmod, van Leer and MC limiters, and SSP-RK2 and SSP-RK3. PLM runs
/// only under SSP-RK2 or SSP-RK3, and those only with PLM, so each of these five PLM problems
/// covers more than its own component, at a Courant number up to PLM's limit of ½. The six
/// M0b problems run six of advection's fourteen combinations, and with M0's, the set runs seven
/// of them.
///
/// The next three run Burgers' equation, each as one of the runs of `reference::burgers`: the
/// smooth profile with LLF, whose speed changes with the state, and the transonic Riemann
/// problem 2, from −1 to 1, once with the exact Riemann solver, which M1 adds, and once with
/// HLLE, whose term b⁺b⁻ is zero in every advection problem. The solver's test file
/// `crates/solver/tests/burgers_example.rs` holds copies of their configurations, and checks
/// their last outputs against `reference`: change both together.
///
/// The next four run the Euler equations, a system of five variables, whose state a `cos` or a
/// logarithm of `libm` can change. Three have outflow boundaries: Sod's shock tube with HLLC, which
/// M2 adds; Toro's test 2, which reaches a near vacuum, with HLLE; and Shu and Osher's problem,
/// whose initial averages take a cosine, with HLLC and SSP-RK3. The fourth is the periodic shear
/// wave with LLF, along y, so that the momenta are turned into the frame of the axis. The solver's
/// test file `crates/solver/tests/euler_example.rs` holds copies of their configurations, as
/// `burgers_example.rs` does of Burgers': change both together.
///
/// The last three run the shallow water equations over a bed, whose source term M3 adds, as the
/// M3 plan asks (`docs/exec-plans/active/m3-shallow-water/plan.md`, `m3-example`): a dam break with
/// hydrostatic HLLE, whose transverse velocities jump, so that hv is not zero; the lake at rest
/// over a bump with hydrostatic LLF and SSP-RK3; and the steady flow over a bump with donor cell.
/// The solver's test file `crates/solver/tests/shallow_example.rs` holds copies of their
/// configurations: change both together.
pub const PROBLEMS: [Problem; 20] = [
    Problem {
        name: "advection-smooth-x",
        example: "advection",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.8\nend = 1.0\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.25\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"forward Euler\"\n\
                        [advection]\nspeed = 1.0\nprofile = \"smooth\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-pulse-y",
        example: "advection",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 50\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.5\nend = 0.6\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.2\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"forward Euler\"\n\
                        [advection]\nspeed = -0.7\nprofile = \"pulse\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-smooth-z",
        example: "advection",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 1\ncells_z = 40\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.9\nend = 0.3\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.1\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"forward Euler\"\n\
                        [advection]\nspeed = 2.5\nprofile = \"smooth\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-pulse-x",
        example: "advection",
        configuration: "[mesh]\ncells_x = 48\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.6\nend = 0.5\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"forward Euler\"\n\
                        [advection]\nspeed = -1.3\nprofile = \"pulse\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-hlle-pulse-x",
        example: "advection",
        configuration: "[mesh]\ncells_x = 48\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.9\nend = 0.5\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.25\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"forward Euler\"\n\
                        [advection]\nspeed = -1.0\nprofile = \"pulse\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-plm-minmod-smooth-y",
        example: "advection",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 40\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.5\nend = 0.5\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.25\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM minmod\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"SSP-RK2\"\n\
                        [advection]\nspeed = 1.0\nprofile = \"smooth\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-plm-van-leer-pulse-z",
        example: "advection",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 1\ncells_z = 50\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.45\nend = 0.4\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.2\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM van Leer\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"SSP-RK3\"\n\
                        [advection]\nspeed = -0.8\nprofile = \"pulse\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-plm-mc-smooth-x",
        example: "advection",
        configuration: "[mesh]\ncells_x = 32\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.4\nend = 0.5\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.25\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM MC\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"SSP-RK3\"\n\
                        [advection]\nspeed = 1.5\nprofile = \"smooth\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-ssp-rk-two-pulse-y",
        example: "advection",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 36\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.5\nend = 0.6\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.3\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM MC\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"SSP-RK2\"\n\
                        [advection]\nspeed = -1.2\nprofile = \"pulse\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "advection-ssp-rk-three-smooth-z",
        example: "advection",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 1\ncells_z = 30\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.35\nend = 0.3\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.1\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM minmod\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"SSP-RK3\"\n\
                        [advection]\nspeed = 2.0\nprofile = \"smooth\"\n\
                        pulse_start = 0.3\npulse_end = 0.45\n",
    },
    Problem {
        name: "burgers-smooth-x",
        example: "burgers",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.3\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM van Leer\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"SSP-RK2\"\n\
                        [burgers]\nprofile = \"smooth\"\noffset = 1.0\nbump = 0.5\n\
                        state_a = -1.0\nstate_b = 1.0\n",
    },
    Problem {
        name: "burgers-exact-transonic-x",
        example: "burgers",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.3\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"exact\"\n\
                        integrator = \"forward Euler\"\n\
                        [burgers]\nprofile = \"riemann\"\noffset = 1.0\nbump = 0.5\n\
                        state_a = -1.0\nstate_b = 1.0\n",
    },
    Problem {
        name: "burgers-hlle-transonic-x",
        example: "burgers",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.3\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"forward Euler\"\n\
                        [burgers]\nprofile = \"riemann\"\noffset = 1.0\nbump = 0.5\n\
                        state_a = -1.0\nstate_b = 1.0\n",
    },
    Problem {
        name: "euler-hllc-sod-x",
        example: "euler",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"outflow\"\n\
                        [time]\ncourant = 0.45\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM MC\"\nriemann_solver = \"HLLC\"\n\
                        integrator = \"SSP-RK2\"\n\
                        [euler]\ngamma = 1.4\nprofile = \"shock tube\"\njump = 0.5\n\
                        left_density = 1.0\nleft_u = 0.0\nleft_v = 0.0\nleft_w = 0.0\n\
                        left_pressure = 1.0\n\
                        right_density = 0.125\nright_u = 0.0\nright_v = 0.0\nright_w = 0.0\n\
                        right_pressure = 0.1\n\
                        wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n",
    },
    Problem {
        name: "euler-hlle-toro-two-x",
        example: "euler",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"outflow\"\n\
                        [time]\ncourant = 0.45\nend = 0.15\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.075\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"HLLE\"\n\
                        integrator = \"forward Euler\"\n\
                        [euler]\ngamma = 1.4\nprofile = \"shock tube\"\njump = 0.5\n\
                        left_density = 1.0\nleft_u = -2.0\nleft_v = 0.0\nleft_w = 0.0\n\
                        left_pressure = 0.4\n\
                        right_density = 1.0\nright_u = 2.0\nright_v = 0.0\nright_w = 0.0\n\
                        right_pressure = 0.4\n\
                        wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n",
    },
    Problem {
        name: "euler-shu-osher-x",
        example: "euler",
        configuration: "[mesh]\ncells_x = 200\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"outflow\"\n\
                        [time]\ncourant = 0.45\nend = 0.18\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.045\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM MC\"\nriemann_solver = \"HLLC\"\n\
                        integrator = \"SSP-RK3\"\n\
                        [euler]\ngamma = 1.4\nprofile = \"shu-osher\"\njump = 0.5\n\
                        left_density = 1.0\nleft_u = 0.0\nleft_v = 0.0\nleft_w = 0.0\n\
                        left_pressure = 1.0\n\
                        right_density = 0.125\nright_u = 0.0\nright_v = 0.0\nright_w = 0.0\n\
                        right_pressure = 0.1\n\
                        wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n",
    },
    Problem {
        name: "euler-shear-y",
        example: "euler",
        configuration: "[mesh]\ncells_x = 1\ncells_y = 64\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.45\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM van Leer\"\nriemann_solver = \"LLF\"\n\
                        integrator = \"SSP-RK2\"\n\
                        [euler]\ngamma = 1.4\nprofile = \"wave\"\njump = 0.5\n\
                        left_density = 1.0\nleft_u = 0.0\nleft_v = 0.0\nleft_w = 0.0\n\
                        left_pressure = 1.0\n\
                        right_density = 0.125\nright_u = 0.0\nright_v = 0.0\nright_w = 0.0\n\
                        right_pressure = 0.1\n\
                        wave_density = 0.5\nwave_v = 0.25\nwave_w = -0.125\n",
    },
    Problem {
        name: "shallow-hydrostatic-hlle-dam-break-x",
        example: "shallow",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"outflow\"\n\
                        [time]\ncourant = 0.45\nend = 0.1\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.05\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM MC\"\n\
                        riemann_solver = \"hydrostatic HLLE\"\n\
                        integrator = \"SSP-RK2\"\n\
                        [shallow]\ngravity = 9.8\nprofile = \"dam break\"\njump = 0.5\n\
                        left_depth = 1.0\nleft_u = 0.0\nleft_v = 0.5\n\
                        right_depth = 0.7\nright_u = 0.0\nright_v = -0.25\n",
    },
    Problem {
        name: "shallow-hydrostatic-llf-lake-x",
        example: "shallow",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.45\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"PLM van Leer\"\n\
                        riemann_solver = \"hydrostatic LLF\"\n\
                        integrator = \"SSP-RK3\"\n\
                        [shallow]\ngravity = 9.8\nprofile = \"lake over a bump\"\njump = 0.5\n\
                        left_depth = 1.0\nleft_u = 0.0\nleft_v = 0.5\n\
                        right_depth = 0.7\nright_u = 0.0\nright_v = -0.25\n",
    },
    Problem {
        name: "shallow-steady-flow-x",
        example: "shallow",
        configuration: "[mesh]\ncells_x = 64\ncells_y = 1\ncells_z = 1\n\
                        boundary = \"periodic\"\n\
                        [time]\ncourant = 0.45\nend = 0.25\n\
                        [memory]\nbudget_bytes = 1048576\n\
                        [output.restart]\nkind = \"checkpoint\"\n\
                        time_interval = 0.125\n\
                        [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                        [scheme]\nreconstruction = \"donor cell\"\n\
                        riemann_solver = \"hydrostatic HLLE\"\n\
                        integrator = \"forward Euler\"\n\
                        [shallow]\ngravity = 9.8\nprofile = \"steady flow\"\njump = 0.5\n\
                        left_depth = 1.0\nleft_u = 0.0\nleft_v = 0.5\n\
                        right_depth = 0.7\nright_u = 0.0\nright_v = -0.25\n",
    },
];

/// The build whose hashes [`HASHES_FILE`] holds: the gate's, on Linux `x86_64`, with the
/// `dev` profile and the target CPU of `.cargo/config.toml`.
pub const GATE_BUILD: &str = "the `dev` profile with `target-cpu=x86-64-v3` on linux x86_64";

/// The canonical problem that `--miri` runs.
///
/// It is the one with the fewest cell updates, 48 cells for 28 steps of one stage. Miri
/// interprets the example, many thousand times slower than a native build runs it, so the
/// whole set would take it far longer than this one problem.
pub const MIRI_PROBLEM: &str = "advection-hlle-pulse-x";

/// The target that `--miri` interprets the example for.
///
/// On `x86_64` and `aarch64` libm computes `sqrt` with inline assembly, which Miri cannot run, and
/// its `force-soft-floats` feature, which the post-merge `miri` job sets for the crates' tests,
/// cannot be set for the example: `cargo run` selects one package, and `solver` depends on libm
/// only through `kernels`. For `riscv64gc` libm has no assembly, and it computes `sqrt` in
/// software, correctly rounded, as the gate's hardware instruction is.
pub const MIRI_TARGET: &str = "riscv64gc-unknown-linux-gnu";

/// The command's usage, which a run with other options prints.
const USAGE: &str = "usage: cargo xtask determinism \
                     <--examples <directory> [--write | --profile <profile>] \
                     | --profile <profile> | --target-cpu <cpu> | --miri \
                     | --results-version <base>>; the gate's hashes are `bazel test \
                     //:determinism`, and `bazel run //:determinism_write` writes them";

/// The file that declares `RESULTS_VERSION`, from the workspace root.
pub const RESULTS_VERSION_FILE: &str = "crates/solver/src/output.rs";

/// What every line that declares `RESULTS_VERSION` holds, and no other line.
const RESULTS_VERSION_DECLARATION: &str = "pub const RESULTS_VERSION: u32 = ";

/// What `cargo xtask determinism` is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode<'option> {
    /// Run the set as the gate does, and write its hashes to [`HASHES_FILE`].
    Write,
    /// Run the set with the build, and compare its hashes with [`HASHES_FILE`].
    Check(Build<'option>),
    /// Run nothing: compare the tree's [`HASHES_FILE`] and `RESULTS_VERSION` with those of the
    /// commit that it names, the base of a pull request ([`check_results_version`]).
    ResultsVersion(&'option str),
}

/// What the command is asked to do, and where its examples come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request<'option> {
    /// What to do.
    pub mode: Mode<'option>,
    /// The directory that holds the example binaries that Bazel built ([`built_example`]), from
    /// the workspace root; `None` for the builds that cargo makes, and for
    /// [`Mode::ResultsVersion`], which runs nothing.
    pub examples: Option<&'option str>,
}

/// How the command builds and runs the example: as the gate does, or otherwise, for one pair
/// of the matrix, whose other build is [`GATE_BUILD`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build<'option> {
    /// As the gate builds it, with the `dev` profile and the target CPU of `.cargo/config.toml`,
    /// on whichever platform the command runs.
    Gate,
    /// With the cargo profile that it names, such as `release`.
    Profile(&'option str),
    /// For the CPU that it names, such as `x86-64`, through `RUSTFLAGS`, which replaces the
    /// flags of `.cargo/config.toml`.
    TargetCpu(&'option str),
    /// Under Miri, on the dylint library's pinned nightly, for [`MIRI_TARGET`], with
    /// [`MIRI_PROBLEM`] alone.
    ///
    /// The libm functions that `kernels::math` wraps are computed by libm for this target in
    /// software, in integer arithmetic and basic float operations whose results
    /// IEEE 754 fixes and Miri does not randomise. So in practice the seed randomises NaN
    /// payloads and addresses more than rounding: the run catches a result that depends on
    /// either, and a float operation without a guaranteed precision that got past clippy's bans.
    Miri,
}

/// A run of the example, as a [`Build`] makes it: the program and its arguments before the
/// example's own, and the variables it sets and removes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    /// The cargo to run, or the example that Bazel built.
    pub program: OsString,
    /// Its arguments before the example's own: cargo's end with a `--`.
    pub arguments: Vec<String>,
    /// The variables it sets, with their values.
    pub variables: Vec<(&'static str, String)>,
    /// The variables it removes.
    pub removed: Vec<&'static str>,
}

/// What the command's `options` ask for, or `None` for options that it does not take.
///
/// The gate's hashes are those of Bazel's build, so checking or writing them needs `--examples`;
/// `--target-cpu` and `--miri` build otherwise than Bazel's targets, so they refuse it.
#[must_use]
pub fn request<'option>(options: &[&'option str]) -> Option<Request<'option>> {
    let (examples, rest) = match options {
        ["--examples", directory, rest @ ..] => (Some(*directory), rest),
        _ => (None, options),
    };
    let mode = parse(rest)?;
    let taken = match mode {
        Mode::Write | Mode::Check(Build::Gate) => examples.is_some(),
        Mode::Check(Build::Profile(_)) => true,
        Mode::Check(Build::TargetCpu(_) | Build::Miri) | Mode::ResultsVersion(_) => {
            examples.is_none()
        }
    };
    let named = examples.is_none_or(|directory| !directory.is_empty());
    (taken && named).then_some(Request { mode, examples })
}

/// The mode that `options`, without `--examples`, ask for, or `None` for options that it does not
/// take.
#[must_use]
pub fn parse<'option>(options: &[&'option str]) -> Option<Mode<'option>> {
    let mode = match *options {
        [] => Mode::Check(Build::Gate),
        ["--write"] => Mode::Write,
        ["--profile", profile] if plain(profile) => Mode::Check(Build::Profile(profile)),
        ["--target-cpu", cpu] if plain(cpu) => Mode::Check(Build::TargetCpu(cpu)),
        ["--miri"] => Mode::Check(Build::Miri),
        ["--results-version", base] if plain(base) => Mode::ResultsVersion(base),
        _ => return None,
    };
    if let Mode::Check(Build::Profile(value) | Build::TargetCpu(value)) = mode {
        assert!(plain(value), "a profile or a CPU is a plain name: {value:?}");
    }
    Some(mode)
}

/// Whether `value` can name a profile, a CPU or a commit: ASCII letters and digits, `-`, `_`
/// and `.`, and first a letter or a digit, so that no option is taken for another's value.
fn plain(value: &str) -> bool {
    let mut letters = value.chars();
    let starts = letters.next().is_some_and(|letter| letter.is_ascii_alphanumeric());
    starts && letters.all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
}

impl Build<'_> {
    /// The problems that it runs: the whole set, or under Miri [`MIRI_PROBLEM`] alone.
    #[must_use]
    pub fn problems(self) -> &'static [Problem] {
        let all: &'static [Problem] = &PROBLEMS;
        if self != Self::Miri {
            return all;
        }
        let found = all.iter().find(|problem| problem.name == MIRI_PROBLEM);
        let problem = found.expect("MIRI_PROBLEM names a problem of the set");
        assert_eq!(problem.name, MIRI_PROBLEM, "the problem that Miri runs");
        slice::from_ref(problem)
    }

    /// The invocation, through cargo, of the example of `problem` for this build's run `number`;
    /// the runs are counted from one. Bazel makes the gate's build, which [`built_example`] runs.
    /// Under Miri the number is the seed, so that the rerun randomises floats otherwise than the
    /// first run, and the example runs on `nightly`, the dylint library's pinned nightly, which
    /// `+<nightly>` alone picks; the other builds run the cargo of `cargo_program`.
    #[must_use]
    pub fn invocation(self, problem: &Problem, nightly: &str, number: u32) -> Invocation {
        assert!(number > 0, "the runs are counted from 1");
        assert!(plain(problem.example), "an example is a plain name: {}", problem.example);
        assert_ne!(self, Self::Gate, "Bazel makes the gate's build, not cargo");
        let mut arguments = Vec::new();
        let mut variables = Vec::new();
        let mut removed = Vec::new();
        let program = if self == Self::Miri {
            arguments.extend([toolchain_argument(nightly), "miri".to_owned()]);
            removed.extend(TOOLCHAIN_VARIABLES);
            OsString::from("cargo")
        } else {
            cargo_program()
        };
        let run = ["run", "--locked", "--quiet", "-p", "solver", "--example", problem.example];
        arguments.extend(run.map(str::to_owned));
        match self {
            Self::Gate => {}
            Self::Profile(profile) => arguments.extend(["--profile", profile].map(str::to_owned)),
            Self::TargetCpu(cpu) => variables.push(("RUSTFLAGS", format!("-C target-cpu={cpu}"))),
            Self::Miri => {
                arguments.extend(["--target", MIRI_TARGET].map(str::to_owned));
                let flags = format!("-Zmiri-disable-isolation -Zmiri-seed={number}");
                variables.push(("MIRIFLAGS", flags));
            }
        }
        arguments.push("--".to_owned());
        assert!(arguments.iter().any(|argument| argument == "--locked"), "the lockfile holds");
        Invocation { program, arguments, variables, removed }
    }

    /// This build, as a failure names it, and what a result that changes with it depends on;
    /// `None` for the gate's build, whose comparison [`compare`] makes.
    fn differs(self) -> Option<(String, &'static str)> {
        let platform = format!("{} {}", env::consts::OS, env::consts::ARCH);
        let named = match self {
            Self::Gate => return None,
            Self::Profile(profile) => (
                format!("the `{profile}` profile on {platform}"),
                "the optimisations of the profile, or on the platform where that is not the gate's",
            ),
            Self::TargetCpu(cpu) => (
                format!("`target-cpu={cpu}` on {platform}"),
                "the instructions of the CPU, such as an FMA that fuses a multiply and an add",
            ),
            Self::Miri => (
                format!("Miri, for {MIRI_TARGET}, with seed 1 and then seed 2"),
                "the rounding of a float operation without a guaranteed precision, a NaN's \
                 payload or an address, which Miri's seed randomises",
            ),
        };
        assert_ne!(named.0, GATE_BUILD, "a build other than the gate's names itself otherwise");
        Some(named)
    }
}

/// The invocation of the example of `problem` that Bazel built, in the directory `examples`: the
/// binary of `cargo_package`'s target `<example>_example` (`bazel/cargo_package.bzl`).
#[must_use]
pub fn built_example(examples: &Path, problem: &Problem) -> Invocation {
    assert!(plain(problem.example), "an example is a plain name: {}", problem.example);
    assert!(examples.is_absolute(), "the program runs from any directory: {}", examples.display());
    let program = examples.join(format!("{}_example", problem.example)).into_os_string();
    Invocation { program, arguments: Vec::new(), variables: Vec::new(), removed: Vec::new() }
}

/// FNV-1a 64's offset basis.
const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;

/// FNV-1a 64's prime.
const FNV_PRIME: u64 = 0x0100_0000_01B3;

/// The first bytes of an output's block table, the file `blocks`.
const MAGIC: &[u8; 8] = b"NDFBLOCK";

/// The bytes of one value, a little-endian `f64`.
const VALUE_BYTES: usize = 8;

/// The most record files of an output, whose names have three digits up to it.
const FILES_MAX: u64 = 1000;

/// The most values that an output's mesh may span, and that one block may store.
///
/// A canonical problem is at most 64 cells, and the bound, far above any of them, keeps a
/// damaged index from making [`gather`] allocate more than 64 MiB, 16 bytes per value,
/// before a check fails.
const VALUES_MAX: u64 = 1 << 22;

/// The most outputs of one problem that the command reads: the bound on its loop.
const OUTPUTS_MAX: usize = 10_000;

/// A problem's hash, as the set's run gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hashed {
    /// The problem's name.
    pub name: &'static str,
    /// The FNV-1a 64 hash of its outputs and its diagnostics file.
    pub hash: u64,
}

/// An FNV-1a 64 hash, fed byte by byte.
#[derive(Clone, Copy, Debug)]
struct Fnv(u64);

impl Fnv {
    /// Adds `bytes` to the hash.
    fn add(&mut self, bytes: &[u8]) {
        assert!(!bytes.is_empty(), "each addition to the hash holds bytes");
        self.0 = bytes
            .iter()
            .fold(self.0, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME));
    }
}

/// What an output's index says of its blocks, which all have the same shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    /// The variables that each block holds.
    variables: u64,
    /// The cells of the mesh along x, y and z.
    cells: [u64; 3],
    /// The cells of a block along x, y and z.
    block_cells: [u64; 3],
    /// The number of blocks.
    blocks: u64,
    /// The bytes of a block's record in the block table.
    record_bytes: u64,
    /// The number of record files.
    files: u64,
}

/// Where one block's values lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Block {
    /// The number of its record file.
    file: u64,
    /// Where its values start in that file, in bytes.
    offset: u64,
    /// Its place along x, y and z, in blocks.
    corner: [u64; 3],
}

impl Shape {
    /// The bytes of one block's values. A shape that [`read_shape`] accepted has blocks of at most
    /// [`VALUES_MAX`] values.
    fn block_bytes(&self) -> u64 {
        let values = self.variables * self.block_cells.iter().product::<u64>();
        assert!(values > 0, "a block holds values");
        assert!(values <= VALUES_MAX, "a read shape's block holds at most VALUES_MAX values");
        values * 8
    }
}

/// Runs `cargo xtask determinism` with `options`, as `USAGE` lists them.
pub fn run(options: &[&str]) -> ExitCode {
    let Some(Request { mode, examples }) = request(options) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let build = match mode {
        Mode::Write => Build::Gate,
        Mode::Check(build) => build,
        Mode::ResultsVersion(base) => return run_results_version(base),
    };
    let root = crate::workspace_root();
    let nightly = if build == Build::Miri { pinned_nightly(&root) } else { Ok(String::new()) };
    let outcome = nightly.and_then(|toolchain| {
        let built = examples.map(|directory| root.join(directory));
        let hashes = hash_build(&root, build, built.as_deref(), &toolchain)?;
        let text = hashes_text(&hashes);
        print!("{}", text.strip_prefix(HASHES_HEAD).expect("the text starts with its head"));
        let path = root.join(HASHES_FILE);
        if mode == Mode::Write {
            fs::write(&path, &text).map_err(|error| format!("{}: {error}", path.display()))
        } else {
            let found = fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            compare_build(&found, &hashes, build)
        }
    });
    let ran = build.differs().map_or_else(String::new, |(named, _)| format!(" ({named})"));
    match outcome {
        Ok(()) if mode == Mode::Write => {
            println!("determinism: the rerun gave the same bits; wrote {HASHES_FILE}");
            ExitCode::SUCCESS
        }
        Ok(()) => {
            println!(
                "determinism: the rerun{ran} gave the same bits, and they match {HASHES_FILE}"
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("determinism: {error}");
            eprintln!("{}", crate::WAY_OUT);
            ExitCode::FAILURE
        }
    }
}

/// Runs `--results-version <base>` at the workspace root ([`results_version_at`]).
fn run_results_version(base: &str) -> ExitCode {
    assert!(plain(base), "the base is a plain name: {base:?}");
    match results_version_at(&crate::workspace_root(), base) {
        Ok(said) => {
            println!("determinism: {said}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("determinism: {error}");
            eprintln!("{}", crate::WAY_OUT);
            ExitCode::FAILURE
        }
    }
}

/// [`check_results_version`] on the [`HASHES_FILE`] and [`RESULTS_VERSION_FILE`] of the commit
/// `base` and of the tree, in the checkout at `root`.
fn results_version_at(root: &Path, base: &str) -> Result<String, String> {
    assert!(plain(base), "the base is a plain name: {base:?}");
    let both = |path: &str| -> Result<[String; 2], String> {
        let tree = root.join(path);
        let head =
            fs::read_to_string(&tree).map_err(|error| format!("{}: {error}", tree.display()))?;
        Ok([committed(root, base, path)?, head])
    };
    let [base_hashes, head_hashes] = both(HASHES_FILE)?;
    let [base_source, head_source] = both(RESULTS_VERSION_FILE)?;
    check_results_version(base, [&base_hashes, &head_hashes], [&base_source, &head_source])
}

/// The text of `path` in the commit `base`, which `git show` reads in the checkout at `root`.
fn committed(root: &Path, base: &str, path: &str) -> Result<String, String> {
    assert!(!path.is_empty(), "a path to read");
    let object = format!("{base}:{path}");
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &object])
        .output()
        .map_err(|error| format!("`git show {object}`: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("`git show {object}` failed ({}): {}", output.status, said.trim()));
    }
    String::from_utf8(output.stdout).map_err(|error| format!("{object} is not UTF-8: {error}"))
}

/// Checks that a changed existing hash line comes with an increment of `RESULTS_VERSION`.
///
/// A tree that changes or removes a hash line of [`HASHES_FILE`] that the commit `base` has
/// must increment `RESULTS_VERSION` by one (ADR-20261217-0324, points 1 and 2).
/// `hashes` and `sources` hold the texts of [`HASHES_FILE`] and [`RESULTS_VERSION_FILE`], the
/// base's first and the tree's second. A new problem's line or an edited comment needs no
/// increment, and the `changes-results` label plays no part.
///
/// # Errors
///
/// Names each hash line of the base that the tree changes or removes, the line that the tree
/// has for that problem, and the version that `RESULTS_VERSION` must have; or says which file
/// does not declare `RESULTS_VERSION` once.
pub fn check_results_version(
    base: &str,
    hashes: [&str; 2],
    sources: [&str; 2],
) -> Result<String, String> {
    let [base_hashes, head_hashes] = hashes;
    let mut changed = String::new();
    let mut count = 0_u32;
    for line in base_hashes.lines().filter(|line| is_hash_line(line)) {
        if head_hashes.lines().any(|kept| kept == line) {
            continue;
        }
        let name = line.split_once(' ').map_or(line, |(problem, _)| problem);
        let prefix = format!("{name} ");
        let held = head_hashes.lines().find(|kept| kept.starts_with(&prefix));
        let now = held.map_or_else(|| "no line".to_owned(), |kept| format!("`{kept}`"));
        write!(changed, " `{line}`, for which the tree has {now};")
            .expect("writing to a String cannot fail");
        count += 1;
    }
    let before = results_version(&format!("{base}:{RESULTS_VERSION_FILE}"), sources[0])?;
    let after = results_version(RESULTS_VERSION_FILE, sources[1])?;
    if count == 0 {
        return Ok(format!(
            "no hash line of {HASHES_FILE} that {base} has changes, so RESULTS_VERSION ({after}) \
             need not go up (ADR-20261217-0324)"
        ));
    }
    let bumped =
        before.checked_add(1).ok_or_else(|| format!("RESULTS_VERSION {before} is the last"))?;
    assert!(bumped > before, "the increment goes up");
    if after == bumped {
        return Ok(format!(
            "{count} hash lines of {HASHES_FILE} that {base} has change, and RESULTS_VERSION \
             goes from {before} to {after} (ADR-20261217-0324)"
        ));
    }
    Err(format!(
        "the tree changes or removes hash lines of {HASHES_FILE} that {base} has:{changed} so \
         RESULTS_VERSION in {RESULTS_VERSION_FILE} must go up by one, from {before} to \
         {bumped}, but the tree has {after} (ADR-20261217-0324). If the change is meant, set \
         RESULTS_VERSION to {bumped} and explain the change in the pull request; if it is not, \
         find what changed the bits, and run `bazel run //:determinism_write` once it is fixed"
    ))
}

/// True for a hash line of [`HASHES_FILE`]: a line that is neither blank nor a comment.
fn is_hash_line(line: &str) -> bool {
    !line.trim().is_empty() && !line.starts_with('#')
}

/// The value of `RESULTS_VERSION` that `source`, the text of the file `named`, declares on its
/// one line that starts with [`RESULTS_VERSION_DECLARATION`].
fn results_version(named: &str, source: &str) -> Result<u32, String> {
    let mut declared = source.lines().filter_map(|line| {
        line.strip_prefix(RESULTS_VERSION_DECLARATION).and_then(|rest| rest.strip_suffix(';'))
    });
    let (Some(value), None) = (declared.next(), declared.next()) else {
        return Err(format!(
            "{named} does not declare RESULTS_VERSION on exactly one line that starts with \
             `{RESULTS_VERSION_DECLARATION}` and ends with `;`"
        ));
    };
    let version = value
        .parse::<u32>()
        .map_err(|error| format!("{named}: RESULTS_VERSION `{value}` is not a u32: {error}"))?;
    assert!(source.contains(RESULTS_VERSION_DECLARATION), "the declaration was found");
    Ok(version)
}

/// Runs the problems of `build` twice with it, from the workspace at `root`, in a scratch
/// directory that it removes after, and returns their hashes ([`hash_twice`]), or the error,
/// which names a build other than the gate's, and so Miri's two seeds. `examples` is the
/// directory of the binaries that Bazel built ([`built_example`]), or `None` for cargo's build,
/// and `nightly` the toolchain that Miri runs on ([`Build::invocation`]).
fn hash_build(
    root: &Path,
    build: Build<'_>,
    examples: Option<&Path>,
    nightly: &str,
) -> Result<Vec<Hashed>, String> {
    if examples.is_none() {
        examples_exist(root, build.problems())?;
    }
    let scratch = env::temp_dir().join(format!("nami-determinism-{}", process::id()));
    let shown = scratch_text(&scratch)?;
    let mut number = 0_u32;
    let result = hash_twice(&scratch, build.problems(), &mut |problem, directory| {
        number += 1;
        let invocation = examples.map_or_else(
            || build.invocation(problem, nightly, number),
            |built| built_example(built, problem),
        );
        run_problem(root, &invocation, problem, directory)
    });
    if let Err(error) = fs::remove_dir_all(&scratch) {
        eprintln!("determinism: cannot remove {shown}: {error}");
    }
    let runs = 2 * build.problems().len();
    assert!(
        result.is_err() || usize::try_from(number).ok() == Some(runs),
        "each problem ran twice"
    );
    match build.differs() {
        Some((named, _)) => result.map_err(|error| format!("with {named}: {error}")),
        None => result,
    }
}

/// Checks that the example of each of `problems` exists in the workspace at `root`, before
/// anything is built.
///
/// # Errors
///
/// Names the first problem whose example does not, and the file that would hold it.
fn examples_exist(root: &Path, problems: &[Problem]) -> Result<(), String> {
    assert!(!problems.is_empty(), "the set holds a problem");
    for problem in problems {
        assert!(plain(problem.example), "an example is a plain name: {}", problem.example);
        let file = format!("{EXAMPLES}/{}.rs", problem.example);
        if !root.join(&file).is_file() {
            return Err(format!(
                "problem `{}` runs the example `{}`, but {file} does not exist: name an example \
                 of `solver` in `PROBLEMS`, or add the file",
                problem.name, problem.example
            ));
        }
    }
    Ok(())
}

/// Runs `problem` with its example as `invocation` says, from the workspace at `root`, writing
/// its outputs to `directory`.
fn run_problem(
    root: &Path,
    invocation: &Invocation,
    problem: &Problem,
    directory: &Path,
) -> Result<(), String> {
    assert!(!problem.configuration.contains("directory"), "the command sets the directory");
    let shown = scratch_text(directory)?;
    fs::create_dir_all(directory).map_err(|error| format!("{shown}: {error}"))?;
    let configuration = directory.with_extension("toml");
    fs::write(&configuration, problem.configuration)
        .map_err(|error| format!("{}: {error}", configuration.display()))?;
    let mut program = Command::new(&invocation.program);
    let variables = invocation.variables.iter().map(|(name, value)| (*name, value));
    let set = program.args(&invocation.arguments).envs(variables);
    let command = invocation.removed.iter().fold(set, |command, name| command.env_remove(name));
    let output = command
        .arg("run")
        .arg(&configuration)
        .arg("--set")
        .arg(format!("run.directory=\"{shown}\""))
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run {}: {error}", invocation.program.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("problem `{}` failed: {}", problem.name, stderr.trim_end()));
    }
    Ok(())
}

/// The text of `directory`, which the solver's configuration gets as a TOML string, or why it
/// cannot: it must be absolute, UTF-8, and hold no quote, backslash or line break. The directory
/// comes from `TMPDIR`, so a bad one is an operating error.
fn scratch_text(directory: &Path) -> Result<&str, String> {
    let plain = directory.to_str().filter(|text| !text.contains(['"', '\\', '\n', '\r']));
    let text = plain.filter(|_| directory.is_absolute()).ok_or_else(|| {
        format!(
            "the scratch directory {} is not an absolute UTF-8 path without quotes, \
             backslashes or line breaks: the solver runs in the workspace root, and the path \
             goes into its TOML string unescaped; set TMPDIR to an absolute, plain path",
            directory.display()
        )
    })?;
    assert!(!text.is_empty(), "an absolute path is not empty");
    Ok(text)
}

/// The cargo that runs this command (`$CARGO`, when it is set and not empty), or `cargo` on
/// the `PATH`. An empty `CARGO` is the environment's, so it falls back rather than failing an
/// assertion.
fn cargo_program() -> OsString {
    let set = env::var_os("CARGO").filter(|program| !program.is_empty());
    let program = set.unwrap_or_else(|| OsString::from("cargo"));
    assert!(!program.is_empty(), "a cargo to run");
    program
}

/// Runs `problems` twice with `run`, each run in a directory of its own under `scratch`, and
/// returns the hash of each problem, or says which problem the rerun gave other bits for.
///
/// `run` writes a problem's checkpoints and its diagnostics file to the directory it is given.
///
/// # Errors
///
/// A problem that cannot run, an output that cannot be read, or a rerun with other bits.
pub fn hash_twice(
    scratch: &Path,
    problems: &[Problem],
    run: &mut dyn FnMut(&Problem, &Path) -> Result<(), String>,
) -> Result<Vec<Hashed>, String> {
    assert!(!problems.is_empty(), "the set holds a problem");
    if scratch.exists() {
        fs::remove_dir_all(scratch).map_err(|error| format!("{}: {error}", scratch.display()))?;
    }
    let first = hash_set(&scratch.join("first"), problems, run)?;
    let second = hash_set(&scratch.join("second"), problems, run)?;
    assert_eq!(first.len(), second.len(), "both runs hash every problem");
    for (before, after) in first.iter().zip(&second) {
        assert_eq!(before.name, after.name, "both runs hash the problems in order");
        if before.hash != after.hash {
            return Err(format!(
                "problem `{}` gave other bits when it ran again with the same configuration: \
                 fnv1a64:{:016x}, then fnv1a64:{:016x}; the solver is not deterministic \
                 (ADR-0005)",
                before.name, before.hash, after.hash
            ));
        }
    }
    Ok(first)
}

/// Runs each of `problems` with `run`, into a directory of its own under `directory`, and hashes
/// its outputs and its diagnostics file.
fn hash_set(
    directory: &Path,
    problems: &[Problem],
    run: &mut dyn FnMut(&Problem, &Path) -> Result<(), String>,
) -> Result<Vec<Hashed>, String> {
    let mut hashes = Vec::with_capacity(problems.len());
    for problem in problems {
        let outputs = directory.join(problem.name);
        run(problem, &outputs)?;
        let hash = hash_outputs(&outputs)
            .map_err(|error| format!("problem `{}`: {error}", problem.name))?;
        hashes.push(Hashed { name: problem.name, hash });
    }
    assert_eq!(hashes.len(), problems.len(), "one hash per problem");
    Ok(hashes)
}

/// The hash of the checkpoints of the run in `directory`, the directories
/// `<CHECKPOINTS_NAME>/NNNNNN.ndf`, in the order of their numbers, then of its diagnostics file,
/// [`DIAGNOSTICS_NAME`].
///
/// # Errors
///
/// A directory without outputs or without diagnostics, or a file that cannot be read.
pub fn hash_outputs(directory: &Path) -> Result<u64, String> {
    let checkpoints = directory.join(CHECKPOINTS_NAME);
    let shown = checkpoints.display();
    let entries = fs::read_dir(&checkpoints).map_err(|error| format!("{shown}: {error}"))?;
    let mut outputs: Vec<(u64, PathBuf)> = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| format!("{shown}: {error}"))?.path();
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let digits = name.strip_suffix(".ndf").filter(|digits| digits.len() == 6);
        if let Some(number) = digits.and_then(|text| text.parse::<u64>().ok()) {
            outputs.push((number, path));
        }
    }
    if outputs.is_empty() || outputs.len() > OUTPUTS_MAX {
        return Err(format!("{shown} holds {} outputs, not 1 to {OUTPUTS_MAX}", outputs.len()));
    }
    outputs.sort();
    let mut hash = Fnv(FNV_OFFSET);
    for (_, path) in &outputs {
        hash_output(path, &mut hash).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let path = directory.join(DIAGNOSTICS_NAME);
    let diagnostics = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    if diagnostics.is_empty() {
        return Err(format!(
            "{} is empty: a run writes a line after its last step",
            path.display()
        ));
    }
    let length = u64::try_from(diagnostics.len()).expect("a file's length fits in u64");
    hash.add(&length.to_le_bytes());
    hash.add(&diagnostics);
    assert_eq!(usize::try_from(length).ok(), Some(diagnostics.len()), "the length added");
    Ok(hash.0)
}

/// Adds the checkpoint in `directory` to `hash`: its variables, its global cells along each axis,
/// and the bits of its values in global order.
fn hash_output(directory: &Path, hash: &mut Fnv) -> Result<(), String> {
    let read =
        |name: &str| fs::read(directory.join(name)).map_err(|error| format!("`{name}`: {error}"));
    let index = String::from_utf8(read("index.toml")?).map_err(|_| "the index is not UTF-8")?;
    let shape = read_shape(&index)?;
    let blocks = read_blocks(&read("blocks")?, shape)?;
    let files: Result<Vec<Vec<u8>>, String> =
        (0..shape.files).map(|file| read(&format!("data-{file:03}"))).collect();
    let values = gather(shape, &blocks, &files?)?;
    let [along_x, along_y, along_z] = shape.cells;
    for count in [shape.variables, along_x, along_y, along_z] {
        let narrow = u32::try_from(count).map_err(|_| format!("{count} cells overflow u32"))?;
        hash.add(&narrow.to_le_bytes());
    }
    for bits in &values {
        hash.add(&bits.to_le_bytes());
    }
    let cells: u64 = shape.cells.iter().product();
    let gathered = u64::try_from(values.len()).ok();
    assert_eq!(gathered, Some(shape.variables * cells), "one value per variable and global cell");
    Ok(())
}

/// The shape that the text `index` of an `index.toml` gives.
///
/// It refuses an index of another major version, one that requires a feature, one of refined
/// blocks, one of a variable that is not a cell average stored as `f64`, and one past
/// [`VALUES_MAX`].
fn read_shape(index: &str) -> Result<Shape, String> {
    let mut section = "";
    let mut entries: Vec<(String, &str)> = Vec::new();
    for line in index.lines() {
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            section = name;
            continue;
        }
        if let Some((key, value)) = line.split_once(" = ") {
            entries.push((format!("{section}.{key}"), value));
        }
    }
    let find = |name: &str| entries.iter().find(|(key, _)| key == name).map(|&(_, value)| value);
    let version = (find("format.name"), find("format.major"));
    if version != (Some("\"ndf\""), Some(FORMAT_MAJOR.to_string().as_str())) {
        return Err(format!(
            "the index is of format {version:?}, and this command reads ndf {FORMAT_MAJOR}: \
             update xtask/src/determinism.rs with the format"
        ));
    }
    let variable = |field: &str| {
        let matches = |key: &str| key.starts_with("variable.") && key.ends_with(field);
        entries.iter().filter(|(key, _)| matches(key)).map(|&(_, value)| value).collect::<Vec<_>>()
    };
    let requires = entries.iter().any(|(key, _)| key.starts_with("requires."));
    let averages = variable(".centring").iter().all(|&value| value == "\"cell\"")
        && variable(".type").iter().all(|&value| value == "\"f64\"");
    if requires || !averages || find("mesh.levels") != Some("1") {
        return Err("the hash covers cell averages in f64 on one level only".to_owned());
    }
    let count = |name: &str| {
        let parsed = find(name).and_then(|value| value.parse::<u32>().ok());
        let positive = parsed.filter(|&number| number > 0).map(u64::from);
        positive.ok_or_else(|| format!("the index gives no count from 1 as `{name}`"))
    };
    let along = |name: &str| -> Result<[u64; 3], String> {
        let [along_x, along_y, along_z] =
            ["x", "y", "z"].map(|axis| count(&format!("{name}.{axis}")));
        Ok([along_x?, along_y?, along_z?])
    };
    let shape = Shape {
        variables: u64::try_from(variable(".position").len()).expect("a length fits in u64"),
        cells: along("mesh.cells")?,
        block_cells: along("mesh.block_cells")?,
        blocks: count("blocks.count")?,
        record_bytes: count("blocks.record_bytes")?,
        files: count("files.count")?,
    };
    let values = |cells: [u64; 3]| {
        cells.iter().try_fold(shape.variables, |running, &extent| running.checked_mul(extent))
    };
    let bounded = [shape.cells, shape.block_cells]
        .iter()
        .all(|&cells| values(cells).is_some_and(|held| (1..=VALUES_MAX).contains(&held)));
    if !bounded || shape.blocks > VALUES_MAX || shape.files > FILES_MAX {
        return Err(format!("the index gives no variable, or more than {VALUES_MAX} values"));
    }
    assert!(shape.block_bytes() > 0, "an accepted block holds values");
    Ok(shape)
}

/// The blocks that `table`, the bytes of the file `blocks`, lists for an output of `shape`. In
/// each record file the blocks lie one after another, from its first byte.
fn read_blocks(table: &[u8], shape: Shape) -> Result<Vec<Block>, String> {
    let records =
        table.strip_prefix(MAGIC).ok_or("the block table does not start with `NDFBLOCK`")?;
    let held = u64::try_from(records.len()).expect("a length fits in u64");
    if shape.record_bytes < 32 || held != shape.blocks * shape.record_bytes {
        return Err(format!("the block table holds {held} bytes of records, not {shape:?}'s"));
    }
    let step = usize::try_from(shape.record_bytes).expect("a u32 fits in usize");
    let mut ends = vec![0_u64; usize::try_from(shape.files).expect("at most FILES_MAX")];
    let mut blocks = Vec::new();
    for record in records.chunks_exact(step) {
        let (words, _) = record.as_chunks::<8>();
        let mut fields = words.iter().map(|word| u64::from_le_bytes(*word));
        let mut next = || fields.next().expect("a record holds at least four fields");
        let (key, file, offset, length) = (next(), next(), next(), next());
        let found = usize::try_from(file).ok().and_then(|position| ends.get_mut(position));
        let end =
            found.ok_or_else(|| format!("a block lies in record file {file} of the output"))?;
        if offset != *end || length != shape.block_bytes() {
            return Err(format!("a block holds {length} bytes at byte {offset}, not at {end}"));
        }
        *end += length;
        let place = corner(key).ok_or_else(|| format!("the key {key:#x} is not of level 0"))?;
        blocks.push(Block { file, offset, corner: place });
    }
    assert_eq!(u64::try_from(blocks.len()).ok(), Some(shape.blocks), "one block per record");
    Ok(blocks)
}

/// The place of the block whose Morton key is `key`, in blocks from the mesh's lowest corner along
/// x, y and z, or `None` for a key of a refined level.
///
/// The lowest five bits hold the level; above them, the 19 bits of each coordinate are
/// interleaved (ADR-0038, point 2), x in the lowest bit of each three, as the module doc of
/// `base::morton` says.
fn corner(key: u64) -> Option<[u64; 3]> {
    if key.trailing_zeros() < 5 {
        return None;
    }
    let corner = [0, 1, 2].map(|axis| {
        (0..19).fold(0_u64, |place, bit| place | (((key >> (5 + 3 * bit + axis)) & 1) << bit))
    });
    assert!(corner.iter().all(|&place| place < 1 << 19), "a coordinate has 19 bits: {corner:?}");
    Some(corner)
}

/// The bits of each value of `blocks`, which lie in the record files `files`, in global order:
/// variable by variable, then z, y and x. Fails unless each file ends with its last block, the
/// blocks cover each cell of the mesh once, and every value is finite.
fn gather(shape: Shape, blocks: &[Block], files: &[Vec<u8>]) -> Result<Vec<u64>, String> {
    for (number, stored) in (0_u64..).zip(files) {
        let held = blocks.iter().filter(|block| block.file == number).count();
        let length = u64::try_from(held).expect("a length fits in u64") * shape.block_bytes();
        if u64::try_from(stored.len()).ok() != Some(length) {
            return Err(format!("record file {number} holds {} bytes, not {length}", stored.len()));
        }
    }
    let length = shape.cells.iter().product::<u64>() * shape.variables;
    let mut values: Vec<Option<u64>> =
        vec![None; usize::try_from(length).expect("bounded by VALUES_MAX")];
    for (number, block) in blocks.iter().enumerate() {
        let [start_x, start_y, start_z] = block.corner;
        let [size_x, size_y, size_z] = shape.block_cells;
        let start = [start_x * size_x, start_y * size_y, start_z * size_z];
        let ends = shifted(start, shape.block_cells);
        if ends.iter().zip(shape.cells).any(|(&end, cells)| end > cells) {
            return Err(format!("block {number} lies outside the mesh"));
        }
        let position = usize::try_from(block.file).expect("bounded by FILES_MAX");
        let stored = files.get(position).expect("read_blocks checked the block's file");
        for (variable, cell) in interior(shape.variables, shape.block_cells) {
            let local = linear(variable, cell, shape.block_cells);
            let bits = read_value(stored, block.offset + local * 8)
                .map_err(|problem| format!("block {number} {problem}"))?;
            let global = linear(variable, shifted(cell, start), shape.cells);
            let slot = values.get_mut(usize::try_from(global).expect("bounded by VALUES_MAX"));
            if slot.expect("the mesh holds every block").replace(bits).is_some() {
                return Err(format!("block {number} overlaps another block"));
            }
        }
    }
    let gathered: Option<Vec<u64>> = values.into_iter().collect();
    gathered.ok_or_else(|| "the blocks leave a cell of the domain uncovered".to_owned())
}

/// The bits of the value at byte `byte` of `stored`, which must be finite.
fn read_value(stored: &[u8], byte: u64) -> Result<u64, String> {
    let start = usize::try_from(byte).expect("an offset within the data fits in usize");
    let word = stored.get(start..start + VALUE_BYTES).expect("the data holds the block");
    let value = f64::from_le_bytes(word.try_into().expect("eight bytes make a value"));
    if !value.is_finite() {
        return Err("holds a value that is not finite: NaN and infinity are bugs (ADR-0005)".into());
    }
    assert!(byte.is_multiple_of(8), "values are aligned to eight bytes: {byte}");
    Ok(value.to_bits())
}

/// The cells along x, y and z of a box of `cells`, each with each of `variables` variables.
fn interior(variables: u64, cells: [u64; 3]) -> impl Iterator<Item = (u64, [u64; 3])> {
    let [along_x, along_y, along_z] = cells;
    assert!(variables > 0, "a block holds a variable");
    assert!(cells.iter().all(|&count| count > 0), "a block has cells along each axis");
    (0..variables).flat_map(move |variable| {
        (0..along_z).flat_map(move |at_z| {
            (0..along_y)
                .flat_map(move |at_y| (0..along_x).map(move |at_x| (variable, [at_x, at_y, at_z])))
        })
    })
}

/// `cell` moved by `offset` along each axis.
fn shifted(cell: [u64; 3], offset: [u64; 3]) -> [u64; 3] {
    let [at_x, at_y, at_z] = cell;
    let [by_x, by_y, by_z] = offset;
    let moved = [at_x + by_x, at_y + by_y, at_z + by_z];
    assert!(moved.iter().zip(cell).all(|(&after, before)| after >= before), "no overflow");
    moved
}

/// The position of `variable` at `cell` in values laid out `[variable][z][y][x]` with `shape`
/// cells along x, y and z.
fn linear(variable: u64, cell: [u64; 3], shape: [u64; 3]) -> u64 {
    let [at_x, at_y, at_z] = cell;
    let [along_x, along_y, along_z] = shape;
    assert!(at_x < along_x, "the cell lies within the shape along x");
    assert!(at_y < along_y, "the cell lies within the shape along y");
    assert!(at_z < along_z, "the cell lies within the shape along z");
    ((variable * along_z + at_z) * along_y + at_y) * along_x + at_x
}

/// The text of [`HASHES_FILE`] for `hashes`: its comment, then one line per problem.
#[must_use]
pub fn hashes_text(hashes: &[Hashed]) -> String {
    assert!(!hashes.is_empty(), "the set holds a problem");
    let mut text = HASHES_HEAD.to_owned();
    for Hashed { name, hash } in hashes {
        writeln!(text, "{name} fnv1a64:{hash:016x}").expect("writing to a String cannot fail");
    }
    let lines = HASHES_HEAD.lines().count() + hashes.len();
    assert_eq!(text.lines().count(), lines, "the comment and one line per problem");
    text
}

/// Compares `found`, the text of [`HASHES_FILE`], with `computed`, the text that the run gives.
///
/// # Errors
///
/// Names each line that differs, and says what a meant and an unmeant change call for.
pub fn compare(found: &str, computed: &str) -> Result<(), String> {
    assert!(computed.starts_with(HASHES_HEAD), "the computed text has the file's comment");
    if found == computed {
        return Ok(());
    }
    let mut differ = String::new();
    for line in computed.lines().filter(|line| !found.lines().any(|kept| kept == *line)) {
        write!(differ, " the run gives `{line}`;").expect("writing to a String cannot fail");
    }
    for line in found.lines().filter(|line| !computed.lines().any(|run| run == *line)) {
        write!(differ, " the file holds `{line}`;").expect("writing to a String cannot fail");
    }
    let platform = format!("{} {}", env::consts::OS, env::consts::ARCH);
    Err(format!(
        "the hashes differ from {HASHES_FILE}:{differ} on the gate this is a change of output \
         bits or the diagnostics file, and on another platform than the gate's linux x86_64 \
         (this run is on {platform}) it may also be a difference between the two platforms \
         (ADR-0005). If the change is meant, run `bazel run //:determinism_write`; if it \
         changes or removes a line that the file has on main, increment RESULTS_VERSION in \
         crates/solver/src/output.rs and explain the change in the pull request, which CI \
         labels `changes-results` (a new problem's line alone needs neither, \
         ADR-20261217-0324, ADR-20261217-1026). If it is not, find what changed the bits"
    ))
}

/// Compares `hashes`, which `build` gave, with `found`, the text of [`HASHES_FILE`].
///
/// The gate's build is compared with [`compare`], to the letter, and another build's hash of
/// each problem with the file's line for it, since the gate already compared the rest of the
/// file.
///
/// # Errors
///
/// Names the two builds that differ and each line that differs, and says what to look for.
pub fn compare_build(found: &str, hashes: &[Hashed], build: Build<'_>) -> Result<(), String> {
    let computed = hashes_text(hashes);
    let Some((named, depends)) = build.differs() else { return compare(found, &computed) };
    let lines = computed.strip_prefix(HASHES_HEAD).expect("the text starts with its head");
    let mut differ = String::new();
    for line in lines.lines().filter(|line| !found.lines().any(|kept| kept == *line)) {
        let name = line.split_once(' ').map_or(line, |(problem, _)| problem);
        let prefix = format!("{name} ");
        let held = found.lines().find(|kept| kept.starts_with(&prefix));
        let file = held.map_or_else(|| "no line".to_owned(), |kept| format!("`{kept}`"));
        write!(differ, " the run gives `{line}`, and the file holds {file};")
            .expect("writing to a String cannot fail");
    }
    assert_eq!(lines.lines().count(), hashes.len(), "a line per hashed problem");
    if differ.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the pair that differs: {named} gives other hashes than {GATE_BUILD}, whose hashes \
         {HASHES_FILE} holds:{differ} if `bazel test //:determinism` passes on \
         this tree, as the gate made it pass on main, the two builds give other bits, which \
         ADR-0005 rules out: find the operation whose result depends on {depends}"
    ))
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use reference::combinations::{Row, TABLE};

    use super::{
        Build, CHECKPOINTS_NAME, DIAGNOSTICS_NAME, EXAMPLES, FNV_OFFSET, Fnv, GATE_BUILD, Hashed,
        MIRI_PROBLEM, MIRI_TARGET, Mode, PROBLEMS, Problem, built_example, compare, compare_build,
        examples_exist, hash_outputs, hash_twice, hashes_text, parse, request, scratch_text,
    };
    use crate::tidy::scratch::Scratch;

    /// A test checkpoint: the files that the hash reads.
    #[derive(Clone)]
    struct TestOutput {
        /// The text of `index.toml`.
        index: String,
        /// The bytes of `blocks`.
        table: Vec<u8>,
        /// The bytes of each record file.
        files: Vec<Vec<u8>>,
    }

    /// A block of a test checkpoint.
    #[derive(Clone)]
    struct TestBlock {
        /// Its Morton key.
        key: u64,
        /// The record file that holds it.
        file: usize,
        /// Its values, `[variable][z][y][x]`.
        values: Vec<f64>,
    }

    /// The value of the test field at the global cell `cell`: distinct in every cell.
    fn field(cell: [u64; 3]) -> f64 {
        let [at_x, at_y, at_z] = cell.map(|index| f64::from(u32::try_from(index).expect("small")));
        let value = 1.0 + at_x * 0.5 + at_y * 0.25 + at_z * 0.125;
        assert!(value.is_finite(), "the field is finite");
        value
    }

    /// The cells of a box of `cells` along x, y and z, x fastest.
    fn cells_of(cells: [u64; 3]) -> Vec<[u64; 3]> {
        let [along_x, along_y, along_z] = cells;
        let mut listed = Vec::new();
        for at_z in 0..along_z {
            for at_y in 0..along_y {
                listed.extend((0..along_x).map(|at_x| [at_x, at_y, at_z]));
            }
        }
        assert!(!listed.is_empty(), "a box holds cells");
        listed
    }

    /// The block of key `key` in record file `file`, of `cells` from the global cell `start` on,
    /// holding the test field as its one variable.
    fn block(key: u64, file: usize, start: [u64; 3], cells: [u64; 3]) -> TestBlock {
        let global = |cell: [u64; 3]| [start[0] + cell[0], start[1] + cell[1], start[2] + cell[2]];
        let values: Vec<f64> =
            cells_of(cells).into_iter().map(|cell| field(global(cell))).collect();
        assert!(!values.is_empty(), "a block holds values");
        TestBlock { key, file, values }
    }

    /// The checkpoint of `blocks`, each of `block_cells`, in a mesh of `cells`, with one record
    /// file or as many as the blocks name.
    fn output(cells: [u64; 3], block_cells: [u64; 3], blocks: &[TestBlock]) -> TestOutput {
        let first = blocks.first().expect("an output holds a block");
        let size = usize::try_from(block_cells.iter().product::<u64>()).expect("small");
        let file_count = blocks.iter().map(|held| held.file + 1).max().expect("a block");
        let mut index = format!(
            "[format]\nname = \"ndf\"\nmajor = 1\nminor = 0\n\n[output]\nname = \"restart\"\n\
             kind = \"checkpoint\"\ntime = 5e-1\nsteps = 7\n\n[mesh]\n\
             cells.x = {}\ncells.y = {}\ncells.z = {}\n\
             block_cells.x = {}\nblock_cells.y = {}\nblock_cells.z = {}\nlevels = 1\n",
            cells[0], cells[1], cells[2], block_cells[0], block_cells[1], block_cells[2],
        );
        for position in 0..first.values.len().div_ceil(size) {
            write!(
                index,
                "\n[variable.u{position}]\nposition = {position}\ncentring = \"cell\"\n\
                 type = \"f64\"\n"
            )
            .expect("writing to a String cannot fail");
        }
        let count = blocks.len();
        write!(
            index,
            "\n[blocks]\ncount = {count}\nrecord_bytes = 32\n\n[files]\ncount = {file_count}\n"
        )
        .expect("writing to a String cannot fail");
        let mut table = b"NDFBLOCK".to_vec();
        let mut files = vec![Vec::new(); file_count];
        for held in blocks {
            let bytes: Vec<u8> = held.values.iter().flat_map(|value| value.to_le_bytes()).collect();
            let stored = files.get_mut(held.file).expect("the file is counted");
            table.extend_from_slice(&held.key.to_le_bytes());
            for number in [held.file, stored.len(), bytes.len()] {
                table.extend_from_slice(&u64::try_from(number).expect("small").to_le_bytes());
            }
            stored.extend_from_slice(&bytes);
        }
        assert_eq!(table.len(), 8 + 32 * count, "a record of 32 bytes per block");
        TestOutput { index, table, files }
    }

    /// Writes `held` as the checkpoint `number` of the run in `directory`.
    fn write_output(directory: &Path, number: u32, held: &TestOutput) {
        let path = directory.join(CHECKPOINTS_NAME).join(format!("{number:06}.ndf"));
        fs::create_dir_all(&path).expect("the scratch tree is writable");
        fs::write(path.join("index.toml"), &held.index).expect("the scratch tree is writable");
        fs::write(path.join("blocks"), &held.table).expect("the scratch tree is writable");
        for (file, bytes) in held.files.iter().enumerate() {
            fs::write(path.join(format!("data-{file:03}")), bytes).expect("it is writable");
        }
        assert!(path.is_dir(), "the output is written");
    }

    /// The diagnostics of a test run.
    const DIAGNOSTICS: &str = r#"{"step":1,"time":1e0,"totals":{"u":1.5e-1}}"#;

    /// Writes `text` as the diagnostics file in `directory`.
    fn write_diagnostics(directory: &Path, text: &str) {
        let path = directory.join(DIAGNOSTICS_NAME);
        fs::write(&path, text).expect("the scratch tree is writable");
        assert!(path.is_file(), "the diagnostics are written");
    }

    /// The hash of `held` as the only checkpoint of a run in a directory under `scratch`, with the
    /// test diagnostics, or the error.
    fn hash_of(scratch: &Scratch, name: &str, held: &TestOutput) -> Result<u64, String> {
        let directory = scratch.root().join(name);
        write_output(&directory, 0, held);
        write_diagnostics(&directory, DIAGNOSTICS);
        hash_outputs(&directory)
    }

    /// A 2-D output of 4 by 4 cells along x and y in one block.
    fn whole() -> TestOutput {
        output([4, 4, 1], [4, 4, 1], &[block(0, 0, [0; 3], [4, 4, 1])])
    }

    /// The output of [`whole`] with the lowest bit of its last value, at x 3 and y 3, flipped.
    fn flipped() -> TestOutput {
        let mut changed = block(0, 0, [0; 3], [4, 4, 1]);
        let value = changed.values.last_mut().expect("a block holds values");
        assert_eq!(*value, field([3, 3, 0]), "the last value");
        *value = f64::from_bits(value.to_bits() ^ 1);
        output([4, 4, 1], [4, 4, 1], &[changed])
    }

    /// The output of [`whole`] cut into two blocks along y, in two record files, the upper block
    /// in the first. The upper block's key has the lowest bit of y set, bit 6.
    fn split() -> TestOutput {
        let lower = block(0, 1, [0, 0, 0], [4, 2, 1]);
        let upper = block(1 << 6, 0, [0, 2, 0], [4, 2, 1]);
        output([4, 4, 1], [4, 2, 1], &[lower, upper])
    }

    // Goal: running the set twice, where every run writes the same bits, gives one hash per
    // problem, the hash of its outputs, and runs each problem once in each of the two runs:
    // the same-seed rerun of ADR-0005, which passes when the solver is deterministic.
    #[test]
    fn same_seed_rerun_gives_the_same_hash() {
        let scratch = Scratch::new("determinism-rerun");
        let mut runs = Vec::new();
        let result =
            hash_twice(&scratch.root().join("runs"), &PROBLEMS, &mut |problem, directory| {
                runs.push(problem.name);
                write_output(directory, 0, &whole());
                write_output(directory, 1, &split());
                write_diagnostics(directory, DIAGNOSTICS);
                Ok(())
            });
        let hashes = result.expect("the rerun gives the same bits");
        let names: Vec<&str> = PROBLEMS.iter().map(|problem| problem.name).collect();
        let found: Vec<&str> = hashes.iter().map(|hashed| hashed.name).collect();
        assert_eq!(found, names, "one hash per problem, in order");
        assert_eq!(runs, [names.clone(), names].concat(), "each problem runs once in each run");
        let expected = scratch.root().join("expected");
        write_output(&expected, 0, &whole());
        write_output(&expected, 1, &split());
        write_diagnostics(&expected, DIAGNOSTICS);
        let hash = hash_outputs(&expected).expect("the outputs hash");
        assert!(hashes.iter().all(|hashed| hashed.hash == hash), "the outputs' hash: {hashes:?}");
    }

    // Goal: a rerun that changes one bit of one interior value of one output fails, and names
    // the problem: the gate fails on a solver that is not deterministic.
    #[test]
    fn a_rerun_with_other_bits_fails() {
        let scratch = Scratch::new("determinism-other-bits");
        let mut calls = 0_u32;
        let result =
            hash_twice(&scratch.root().join("runs"), &PROBLEMS, &mut |problem, directory| {
                calls += 1;
                let mut held = whole();
                let second_run = usize::try_from(calls).expect("small") > PROBLEMS.len();
                if second_run && problem.name == "advection-pulse-y" {
                    held = flipped();
                }
                write_output(directory, 0, &held);
                write_diagnostics(directory, DIAGNOSTICS);
                Ok(())
            });
        let error = result.expect_err("the rerun gave other bits");
        assert!(error.contains("`advection-pulse-y`"), "names the problem: {error}");
        assert!(error.contains("ADR-0005"), "names the rule: {error}");
    }

    // Goal: a rerun whose outputs are the same but whose diagnostics differ in one digit of a
    // conservation total, a file of the same length, fails and names the problem: the bytes of
    // the diagnostics are hashed, not only their length. They hold the time steps and the
    // totals, a reduction, which no output holds.
    #[test]
    fn a_rerun_with_other_diagnostics_fails() {
        let scratch = Scratch::new("determinism-other-diagnostics");
        let changed = DIAGNOSTICS.replace("1.5e-1", "1.6e-1");
        assert_eq!(changed.len(), DIAGNOSTICS.len(), "the change keeps the file's length");
        assert_ne!(changed, DIAGNOSTICS, "the change changes the file");
        let mut calls = 0_u32;
        let result =
            hash_twice(&scratch.root().join("runs"), &PROBLEMS, &mut |problem, directory| {
                calls += 1;
                let second_run = usize::try_from(calls).expect("small") > PROBLEMS.len();
                write_output(directory, 0, &whole());
                let other = second_run && problem.name == "advection-smooth-z";
                write_diagnostics(directory, if other { &changed } else { DIAGNOSTICS });
                Ok(())
            });
        let error = result.expect_err("the rerun gave other diagnostics");
        assert!(error.contains("`advection-smooth-z`"), "names the problem: {error}");
    }

    // Goal: a run that leaves no diagnostics file cannot be hashed, and the error names the
    // file, and an empty one cannot either: every run writes a line after its last step.
    #[test]
    fn a_run_without_diagnostics_fails() {
        let scratch = Scratch::new("determinism-no-diagnostics");
        let directory = scratch.root().join("run");
        write_output(&directory, 0, &whole());
        let missing = hash_outputs(&directory).expect_err("a run without diagnostics fails");
        assert!(missing.contains(DIAGNOSTICS_NAME), "names the file: {missing}");
        write_diagnostics(&directory, "");
        let empty = hash_outputs(&directory).expect_err("empty diagnostics fail");
        assert!(empty.contains("is empty"), "says the file is empty: {empty}");
    }

    // Goal: a bad scratch directory is an error, never a panic, before any process starts: a
    // relative path, which the solver, running in the workspace root, would read elsewhere, and
    // one with a quote, a backslash or a line break, which the command writes into the solver's
    // TOML string unescaped. `TMPDIR` sets it, so a bad one is an operating error.
    #[test]
    fn a_bad_scratch_directory_is_an_error() {
        for bad in ["relative-tmp/run", "/tmp/a\"b/run", "/tmp/a\\b/run", "/tmp/a\nb/run"] {
            let error = scratch_text(Path::new(bad)).expect_err("a bad directory is refused");
            assert!(error.contains("set TMPDIR"), "says the fix for {bad:?}: {error}");
        }
        assert_eq!(
            scratch_text(Path::new("/tmp/nami-determinism-1/run")),
            Ok("/tmp/nami-determinism-1/run")
        );
    }

    // Goal: the hash reads the cells in global order. The same field cut into blocks in another
    // way, dealt to two record files, hashes the same, while one bit of one value changes the
    // hash, and so does a field at other places.
    #[test]
    fn the_hash_reads_the_interior_in_global_order() {
        let scratch = Scratch::new("determinism-global-order");
        let reference = hash_of(&scratch, "whole", &whole()).expect("one block hashes");
        let cut = hash_of(&scratch, "split", &split()).expect("two blocks hash");
        assert_eq!(cut, reference, "the cut of the domain into blocks is not hashed");
        let changed = hash_of(&scratch, "flipped", &flipped()).expect("hashes");
        assert_ne!(changed, reference, "a changed value changes the hash");
        let mut swapped = split();
        swapped.files.swap(0, 1);
        let moved = hash_of(&scratch, "swapped", &swapped).expect("hashes");
        assert_ne!(moved, reference, "the halves of the field in each other's place");
        let narrower = output([2, 8, 1], [2, 8, 1], &[block(0, 0, [0; 3], [2, 8, 1])]);
        let narrower_hash = hash_of(&scratch, "narrower", &narrower).expect("hashes");
        assert_ne!(narrower_hash, reference, "another shape changes the hash");
        let mut fnv = Fnv(FNV_OFFSET);
        fnv.add(b"a");
        assert_eq!(fnv.0, 0xAF63_DC4C_8601_EC8C, "FNV-1a 64 hashes `a` as published");
    }

    // Goal: the hash reads `.ndf` checkpoints from the bytes that ADR-20261217-0003 documents, in
    // the order of their numbers, and the scalars after them, and nothing else: the build that an
    // index records, a checkpoint's configuration, and a `.partial` or `.old` that a crash left
    // change nothing. Method: two checkpoints of four cells along x in two blocks, whose table is
    // written out here record by record, and the hash fed by hand with their shape, their values
    // and the scalars.
    #[test]
    fn the_hash_reads_ndf_checkpoints_and_scalars() {
        let scratch = Scratch::new("determinism-ndf");
        let run = scratch.root().join("run");
        let held = |values: [f64; 4]| {
            let [first, second, third, fourth] = values;
            // The lowest bit of x lies above the five bits of the level: 32.
            let blocks = [
                TestBlock { key: 0, file: 0, values: vec![first, second] },
                TestBlock { key: 32, file: 0, values: vec![third, fourth] },
            ];
            output([4, 1, 1], [2, 1, 1], &blocks)
        };
        let (early, late) = ([0.5, -0.0, 1.0e-300, 4.0], [1.5, 2.5, -3.5, 5.0e-324]);
        let first = held(early);
        let records: [u64; 8] = [0, 0, 0, 16, 32, 0, 16, 16];
        let table: Vec<u8> = b"NDFBLOCK"
            .iter()
            .copied()
            .chain(records.into_iter().flat_map(u64::to_le_bytes))
            .collect();
        assert_eq!(first.table, table, "each record: key, file, offset and length");
        write_output(&run, 10, &held(late));
        write_output(&run, 9, &first);
        write_diagnostics(&run, DIAGNOSTICS);

        let mut expected = Fnv(FNV_OFFSET);
        for values in [early, late] {
            for count in [1_u32, 4, 1, 1] {
                expected.add(&count.to_le_bytes());
            }
            for value in values {
                expected.add(&value.to_bits().to_le_bytes());
            }
        }
        expected.add(&u64::try_from(DIAGNOSTICS.len()).expect("small").to_le_bytes());
        expected.add(DIAGNOSTICS.as_bytes());
        assert_eq!(hash_outputs(&run), Ok(expected.0), "the checkpoints, then the scalars");

        let mut built = first;
        built.index.push_str("\n[build]\ncommit = \"0123\"\ntree = \"dirty\"\n");
        write_output(&run, 9, &built);
        let checkpoints = run.join(CHECKPOINTS_NAME);
        fs::write(checkpoints.join("000009.ndf/configuration.toml"), "[time]\nend = 1.0\n")
            .expect("the scratch tree is writable");
        for left in ["000011.ndf.partial", "000009.ndf.old"] {
            fs::create_dir_all(checkpoints.join(left)).expect("the scratch tree is writable");
        }
        assert_eq!(hash_outputs(&run), Ok(expected.0), "the build and what a crash left");
        write_diagnostics(&run, &DIAGNOSTICS.replace("1.5e-1", "1.6e-1"));
        assert_ne!(hash_outputs(&run), Ok(expected.0), "the scalars are hashed");
    }

    /// An output of one block of 3 by 2 by 2 cells along x, y and z that holds two variables:
    /// variable `v` is the test field plus `10 v`, and the bits `flip` of variable 1's first value
    /// are flipped.
    fn two_variables(flip: u64) -> TestOutput {
        let mut both = block(0, 0, [0; 3], [3, 2, 2]);
        let mut second: Vec<f64> = both.values.iter().map(|value| value + 10.0).collect();
        let value = second.first_mut().expect("a block holds values");
        assert_eq!(*value, field([0; 3]) + 10.0, "variable 1's first value");
        *value = f64::from_bits(value.to_bits() ^ flip);
        both.values.append(&mut second);
        assert_eq!(both.values.len(), 2 * 3 * 2 * 2, "each variable holds 3 by 2 by 2 cells");
        output([3, 2, 2], [3, 2, 2], &[both])
    }

    // Goal: the hash reads the values variable-major, `[variable][z][y][x]`: the hash of a
    // two-variable output with two cells along z equals FNV-1a 64 fed every value of variable
    // 0 in global order, then every value of variable 1, so a gather that puts the variable
    // anywhere else, last or between z and y, fails. A change of one bit in one variable
    // changes the hash.
    #[test]
    fn the_hash_reads_the_variables_one_after_another() {
        let scratch = Scratch::new("determinism-variables");
        let found = hash_of(&scratch, "two", &two_variables(0)).expect("two variables hash");
        let mut expected = Fnv(FNV_OFFSET);
        for count in [2_u32, 3, 2, 2] {
            expected.add(&count.to_le_bytes());
        }
        let cells = cells_of([3, 2, 2]);
        assert_eq!(cells.len(), 3 * 2 * 2, "every cell, x fastest");
        for offset in [0.0, 10.0] {
            for &cell in &cells {
                let value = field(cell) + offset;
                expected.add(&value.to_bits().to_le_bytes());
            }
        }
        let length = u64::try_from(DIAGNOSTICS.len()).expect("small");
        expected.add(&length.to_le_bytes());
        expected.add(DIAGNOSTICS.as_bytes());
        assert_eq!(found, expected.0, "variable 0's cells, then variable 1's, in global order");
        let changed = hash_of(&scratch, "flipped", &two_variables(1)).expect("hashes");
        assert_ne!(changed, found, "a changed value of variable 1 changes the hash");
    }

    // Goal: the cap of `VALUES_MAX`, 2^22 values, fails an output by its index alone, before
    // anything large is allocated: a mesh of more cells, and a block of more.
    #[test]
    fn outputs_past_the_value_cap_fail() {
        let scratch = Scratch::new("determinism-value-cap");
        for (name, key) in [("mesh", "\ncells.x = "), ("block", "\nblock_cells.x = ")] {
            let mut wide = whole();
            wide.index = wide.index.replace(&format!("{key}4\n"), &format!("{key}4194305\n"));
            let error = hash_of(&scratch, name, &wide).expect_err("an output past the cap fails");
            assert!(error.contains("more than 4194304 values"), "{name}: {error}");
        }
    }

    // Goal: an output that cannot be hashed fails with a message that says why: another block
    // table, another major version, a feature, blocks that overlap, leave a cell uncovered or lie
    // outside the mesh, a value that is not finite, a file cut short, and a run without outputs.
    #[test]
    fn outputs_that_cannot_be_hashed_fail() {
        let scratch = Scratch::new("determinism-unreadable");
        let failure = |name: &str, held: &TestOutput| {
            hash_of(&scratch, name, held).expect_err("the output cannot be hashed")
        };
        let mut other = whole();
        other.table.get_mut(..8).expect("the magic").copy_from_slice(b"NAMIDATA");
        assert!(failure("magic", &other).contains("NDFBLOCK"), "another table");
        for (name, from, into, reason) in [
            ("version", "major = 1\n", "major = 2\n", "update xtask/src/determinism.rs"),
            ("levels", "levels = 1\n", "levels = 2\n", "one level only"),
            ("faces", "\"cell\"\n", "\"face_x\"\n", "cell averages in f64"),
            ("feature", "[mesh]\n", "[requires]\nzstd = true\n\n[mesh]\n", "cell averages in f64"),
        ] {
            let mut edited = whole();
            edited.index = edited.index.replacen(from, into, 1);
            assert_ne!(edited.index, whole().index, "{name}: the edit changes the index");
            let error = failure(name, &edited);
            assert!(error.contains(reason), "{name}: {error}");
        }
        // Blocks of two cells along x in a mesh of four, by the first and second blocks' keys.
        for (name, keys, reason) in [
            ("overlap", &[0_u64, 0][..], "overlaps"),
            ("gap", &[32], "uncovered"),
            ("outside", &[0, 64], "outside the mesh"),
            ("level", &[0, 33], "not of level 0"),
        ] {
            let blocks: Vec<TestBlock> =
                keys.iter().map(|&key| block(key, 0, [0; 3], [2, 1, 1])).collect();
            let error = failure(name, &output([4, 1, 1], [2, 1, 1], &blocks));
            assert!(error.contains(reason), "{name}: {error}");
        }
        let mut infinite = block(0, 0, [0; 3], [2, 1, 1]);
        *infinite.values.first_mut().expect("a block holds values") = f64::INFINITY;
        let not_finite = failure("not-finite", &output([2, 1, 1], [2, 1, 1], &[infinite]));
        assert!(not_finite.contains("not finite"), "{not_finite}");
        let mut short = whole();
        let stored = short.files.first_mut().expect("one record file");
        stored.truncate(stored.len() - 8);
        assert!(failure("short", &short).contains("bytes, not"), "a file cut short");
        let empty = scratch.root().join("empty");
        fs::create_dir_all(empty.join(CHECKPOINTS_NAME)).expect("the scratch tree is writable");
        let none = hash_outputs(&empty).expect_err("no outputs");
        assert!(none.contains("0 outputs"), "{none}");
    }

    // Goal: the hashes are compared with the file to the letter. A changed hash fails with the
    // line the run gives and the one the file holds, and says what a meant change calls for.
    #[test]
    fn the_hashes_file_is_compared_line_by_line() {
        let scratch = Scratch::new("determinism-compare");
        let mut runs = 0_u32;
        let computed = hash_twice(&scratch.root().join("runs"), &PROBLEMS, &mut |_, directory| {
            runs += 1;
            write_output(directory, 0, &whole());
            write_diagnostics(directory, DIAGNOSTICS);
            Ok(())
        });
        let text = hashes_text(&computed.expect("the rerun gives the same bits"));
        assert_eq!(compare(&text, &text), Ok(()), "the same text matches");
        let edited = text.replacen("fnv1a64:", "fnv1a64:0", 1);
        let error = compare(&edited, &text).expect_err("a changed hash fails");
        assert!(error.contains("the run gives `advection-smooth-x fnv1a64:"), "{error}");
        assert!(error.contains("the file holds `advection-smooth-x fnv1a64:0"), "{error}");
        assert!(error.contains("bazel run //:determinism_write"), "{error}");
        assert!(error.contains("`changes-results`"), "{error}");
        assert!(error.contains("RESULTS_VERSION"), "{error}");
        assert_eq!(usize::try_from(runs).expect("small"), 2 * PROBLEMS.len(), "two runs");
    }

    // Goal: the command takes no option, `--write`, `--profile <profile>`, `--target-cpu <cpu>`
    // or `--miri`, one at a time, and refuses anything else: a value that is missing, empty or
    // another option, two options at once, and an option it does not know.
    #[test]
    fn the_options_choose_one_build() {
        assert_eq!(parse(&[]), Some(Mode::Check(Build::Gate)), "no option: the gate's build");
        assert_eq!(parse(&["--write"]), Some(Mode::Write), "`--write` writes the gate's hashes");
        let release = parse(&["--profile", "release"]);
        assert_eq!(release, Some(Mode::Check(Build::Profile("release"))), "a profile");
        let cpu = parse(&["--target-cpu", "x86-64"]);
        assert_eq!(cpu, Some(Mode::Check(Build::TargetCpu("x86-64"))), "a target CPU");
        assert_eq!(parse(&["--miri"]), Some(Mode::Check(Build::Miri)), "Miri");
        let refused: [&[&str]; 7] = [
            &["--profile"],
            &["--profile", ""],
            &["--profile", "--write"],
            &["--target-cpu", "-C"],
            &["--write", "--miri"],
            &["--miri", "--profile", "release"],
            &["--release"],
        ];
        for options in refused {
            assert_eq!(parse(options), None, "refused: {options:?}");
        }
    }

    // Goal: the gate's hashes come from Bazel's build alone: `--examples <directory>` comes first
    // and goes with no option, `--write` or a profile. Without it, the command neither checks nor
    // writes the gate's hashes, and with it, it refuses a build that Bazel does not make and an
    // empty directory.
    #[test]
    fn the_gate_s_hashes_need_bazel_s_examples() {
        fn asked<'option>(options: &[&'option str]) -> Option<(bool, Mode<'option>)> {
            request(options).map(|found| (found.examples.is_some(), found.mode))
        }
        assert_eq!(asked(&["--examples", "d"]), Some((true, Mode::Check(Build::Gate))));
        assert_eq!(asked(&["--examples", "d", "--write"]), Some((true, Mode::Write)));
        let release = Mode::Check(Build::Profile("release"));
        assert_eq!(asked(&["--examples", "d", "--profile", "release"]), Some((true, release)));
        assert_eq!(asked(&["--profile", "release"]), Some((false, release)), "cargo's release");
        assert_eq!(asked(&["--miri"]), Some((false, Mode::Check(Build::Miri))), "cargo's Miri");
        assert_eq!(asked(&["--results-version", "b"]), Some((false, Mode::ResultsVersion("b"))));
        let refused: [&[&str]; 8] = [
            &[],
            &["--write"],
            &["--examples"],
            &["--examples", ""],
            &["--write", "--examples", "d"],
            &["--examples", "d", "--miri"],
            &["--examples", "d", "--target-cpu", "x86-64"],
            &["--examples", "d", "--results-version", "b"],
        ];
        for options in refused {
            assert_eq!(asked(options), None, "refused: {options:?}");
        }
    }

    // Goal: each build runs the example as it says: the gate's runs the binary that Bazel built,
    // `<example>_example`, with no argument or variable of its own; the others run cargo's locked
    // run of the example, a profile with `--profile`; a
    // target CPU through `RUSTFLAGS`, which replaces the flags of `.cargo/config.toml`; and
    // Miri on the pinned nightly, which only `+<nightly>` picks, for `MIRI_TARGET`, with
    // isolation off, so that the example can read its configuration and write its outputs,
    // with the run's number as its seed, and on `MIRI_PROBLEM` alone.
    #[test]
    fn each_build_runs_the_example_as_it_says() {
        let example = ["run", "--locked", "--quiet", "-p", "solver", "--example", "advection"];
        let with = |extra: &[&str]| -> Vec<String> {
            example.iter().chain(extra).chain(&["--"]).map(|word| (*word).to_owned()).collect()
        };
        let found = PROBLEMS.iter().find(|problem| problem.name == MIRI_PROBLEM);
        let of_miri = found.expect("Miri's problem, of the example `advection`, is in the set");
        let gate = built_example(Path::new("/bazel/crates/solver"), of_miri);
        assert_eq!(gate.program, "/bazel/crates/solver/advection_example", "Bazel's binary");
        assert!(gate.arguments.is_empty(), "the binary takes only the run's own: {gate:?}");
        assert!(gate.variables.is_empty(), "the gate's build sets no variable: {gate:?}");
        assert!(gate.removed.is_empty(), "the gate's build removes no variable: {gate:?}");
        let release = Build::Profile("release").invocation(of_miri, "", 2);
        assert_eq!(release.arguments, with(&["--profile", "release"]), "the release profile");
        let cpu = Build::TargetCpu("x86-64").invocation(of_miri, "", 1);
        assert_eq!(release.program, cpu.program, "the cargo that runs the command");
        assert_eq!(cpu.arguments, with(&[]), "only the flags change: {cpu:?}");
        assert_eq!(cpu.variables, [("RUSTFLAGS", "-C target-cpu=x86-64".to_owned())], "{cpu:?}");
        let interpreted = Build::Miri.invocation(of_miri, "nightly-2026-08-20", 2);
        assert_eq!(interpreted.program, "cargo", "the rustup proxy, which reads `+<nightly>`");
        let mut expected = vec!["+nightly-2026-08-20".to_owned(), "miri".to_owned()];
        expected.extend(with(&["--target", MIRI_TARGET]));
        assert_eq!(interpreted.arguments, expected, "Miri's run of the example for its target");
        let flags = "-Zmiri-disable-isolation -Zmiri-seed=2".to_owned();
        assert_eq!(interpreted.variables, [("MIRIFLAGS", flags)], "the run's number is its seed");
        let toolchain = ["RUSTUP_TOOLCHAIN", "RUSTUP_TOOLCHAIN_SOURCE"];
        assert_eq!(
            interpreted.removed, toolchain,
            "no toolchain that the proxy of `cargo xtask` set"
        );
        let names = |build: Build<'_>| -> Vec<&str> {
            build.problems().iter().map(|problem| problem.name).collect()
        };
        assert_eq!(names(Build::Miri), [MIRI_PROBLEM], "Miri runs one problem of the set");
        let all: Vec<&str> = PROBLEMS.iter().map(|problem| problem.name).collect();
        assert_eq!(names(Build::TargetCpu("x86-64")), all, "the other builds run the whole set");
    }

    // Goal: `GATE_BUILD` names the target CPU that `.cargo/config.toml` sets for the gate's
    // platform, Linux `x86_64`, so that the two cannot drift apart, and the config sets no
    // other flag there, so that `--target-cpu`, whose `RUSTFLAGS` replace the config's, changes
    // only the CPU.
    #[test]
    fn the_gate_build_names_the_configured_cpu() {
        let path = crate::workspace_root().join(".cargo/config.toml");
        let config =
            fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let table = config.split_once("[target.x86_64-unknown-linux-gnu]\n").map(|(_, rest)| rest);
        let flags = table.and_then(|rest| {
            rest.lines().take_while(|line| !line.starts_with('[')).find_map(|line| {
                line.strip_prefix("rustflags = [\"-C\", \"target-cpu=")?.strip_suffix("\"]")
            })
        });
        let cpu = flags.expect("the gate's target sets only `-C target-cpu=<cpu>`");
        let named = format!("`target-cpu={cpu}`");
        assert!(GATE_BUILD.contains(&named), "GATE_BUILD names {named}: {GATE_BUILD}");
        assert!(!cpu.contains(['"', ',']), "one flag, the target CPU: {cpu}");
    }

    // Goal: a build other than the gate's compares the hash of each problem that it ran with
    // the file's line for that problem, so that Miri's one problem passes when its line is
    // the file's. A difference names the pair, this build and the gate's, with both lines and
    // what to look for. The gate's build compares the whole text, as `compare` does.
    #[test]
    fn a_build_that_differs_names_the_pair() {
        let numbered = PROBLEMS.iter().zip(1_u64..);
        let hashes: Vec<Hashed> =
            numbered.map(|(problem, hash)| Hashed { name: problem.name, hash }).collect();
        let file = hashes_text(&hashes);
        let one: Vec<Hashed> =
            hashes.iter().filter(|hashed| hashed.name == MIRI_PROBLEM).cloned().collect();
        assert_eq!(compare_build(&file, &one, Build::Miri), Ok(()), "Miri's line is the file's");
        let release = compare_build(&file, &hashes, Build::Profile("release"));
        assert_eq!(release, Ok(()), "the same hashes pass");
        let mut other = hashes.clone();
        other.get_mut(1).expect("a second problem").hash ^= 1;
        let error = compare_build(&file, &other, Build::TargetCpu("x86-64"))
            .expect_err("a changed hash fails");
        assert!(error.contains("the pair that differs: `target-cpu=x86-64` on "), "{error}");
        assert!(error.contains(GATE_BUILD), "names the gate's build: {error}");
        let given = "the run gives `advection-pulse-y fnv1a64:0000000000000003`";
        assert!(error.contains(given), "the run's line: {error}");
        let held = "the file holds `advection-pulse-y fnv1a64:0000000000000002`";
        assert!(error.contains(held), "the file's line: {error}");
        assert!(error.contains("FMA"), "says what to look for: {error}");
        let gate = compare_build(&file, &other, Build::Gate).expect_err("the gate's text differs");
        assert!(gate.contains("bazel run //:determinism_write"), "as `compare` says: {gate}");
        let mut changed = one;
        changed.get_mut(0).expect("Miri's problem").hash ^= 1;
        let seeds = compare_build(&file, &changed, Build::Miri).expect_err("Miri's hash differs");
        let named = format!("Miri, for {MIRI_TARGET}, with seed 1 and then seed 2 gives other");
        assert!(seeds.contains(&named), "names Miri, its target and its seeds: {seeds}");
    }

    // Goal: each canonical problem has a name of its own, in lower-case words joined by
    // dashes, as a line of the hashes file needs, and none sets the output directory, which the
    // command sets for each run.
    #[test]
    fn the_problems_are_named_once_and_set_no_directory() {
        let mut names: Vec<&str> = PROBLEMS.iter().map(|problem| problem.name).collect();
        let words = |name: &&str| {
            name.split('-').all(|word| {
                !word.is_empty() && word.chars().all(|letter| letter.is_ascii_lowercase())
            })
        };
        assert!(names.iter().all(words), "lower-case words joined by dashes: {names:?}");
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PROBLEMS.len(), "each problem has a name of its own");
        let directory = |problem: &Problem| problem.configuration.contains("directory");
        assert!(!PROBLEMS.iter().any(directory), "no problem sets the output directory");
    }

    // Goal: each canonical problem runs with the example that it names. In the gate's build, the
    // command runs that example's binary; in every other, cargo's command line names the example
    // once, before the `--`. The problem's name starts with the example's, and its configuration
    // has the example's own table. Before cargo builds anything, the command refuses a problem
    // whose example has no file. Method: a scratch tree that holds each example's file, then
    // lacks one of them at a time: Bazel gives this test no crate's code to look in.
    #[test]
    fn each_canonical_problem_runs_with_the_example_it_names() {
        let builds = [Build::Profile("release"), Build::TargetCpu("x86-64"), Build::Miri];
        for problem in &PROBLEMS {
            let (name, example) = (problem.name, problem.example);
            assert!(name.starts_with(&format!("{example}-")), "{name} is named after {example}");
            let table = format!("\n[{example}]\n");
            assert!(problem.configuration.contains(&table), "{name} sets the keys of {example}");
            let built = built_example(Path::new("/bazel"), problem);
            assert_eq!(built.program, *format!("/bazel/{example}_example"), "{name}: the gate's");
            for build in builds {
                let arguments = build.invocation(problem, "nightly-2026-08-20", 1).arguments;
                let named: Vec<&str> = arguments
                    .iter()
                    .skip_while(|argument| *argument != "--example")
                    .take(2)
                    .map(String::as_str)
                    .collect();
                assert_eq!(named, ["--example", example], "{name}, {build:?}: {arguments:?}");
                let count = arguments.iter().filter(|argument| *argument == "--example").count();
                assert_eq!(count, 1, "{name}, {build:?}: one example: {arguments:?}");
            }
        }

        let scratch = Scratch::new("determinism-examples");
        let file = |example: &str| scratch.root().join(EXAMPLES).join(format!("{example}.rs"));
        fs::create_dir_all(scratch.root().join(EXAMPLES)).expect("the scratch tree is writable");
        for problem in &PROBLEMS {
            fs::write(file(problem.example), "").expect("the scratch tree is writable");
        }
        assert_eq!(examples_exist(scratch.root(), &PROBLEMS), Ok(()), "every example exists");
        for example in ["advection", "burgers", "euler"] {
            fs::remove_file(file(example)).expect("the set runs the example, so it was written");
            let error = examples_exist(scratch.root(), &PROBLEMS).expect_err("no such example");
            let missing = format!("crates/solver/examples/{example}.rs does not exist");
            assert!(error.contains(&missing), "names the file: {error}");
            fs::write(file(example), "").expect("the scratch tree is writable");
        }
    }

    /// The keys of the `scheme` table, in its order.
    const SCHEME_KEYS: [&str; 3] = ["reconstruction", "riemann_solver", "integrator"];

    /// The components that the `scheme` table of `problem` chooses, in the order of
    /// [`SCHEME_KEYS`].
    fn scheme_of(problem: &Problem) -> [&'static str; 3] {
        let (_, table) = problem.configuration.split_once("[scheme]\n").expect("a scheme table");
        SCHEME_KEYS.map(|key| {
            let value = table.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(" = "));
            let quoted = value.unwrap_or_else(|| panic!("{}: the scheme sets {key}", problem.name));
            let text = quoted.strip_prefix('"').and_then(|rest| rest.strip_suffix('"'));
            text.unwrap_or_else(|| panic!("{}: {key} is a string", problem.name))
        })
    }

    /// The word that names a component in a canonical problem's name, such as `plm-van-leer` in
    /// `advection-plm-van-leer-...` for `PLM van Leer`, as `reference::combinations::TABLE`
    /// names the component.
    const COMPONENT_WORDS: [(&str, &str); 6] = [
        ("HLLE", "hlle"),
        ("PLM minmod", "plm-minmod"),
        ("PLM van Leer", "plm-van-leer"),
        ("PLM MC", "plm-mc"),
        ("SSP-RK2", "ssp-rk-two"),
        ("SSP-RK3", "ssp-rk-three"),
    ];

    /// The scheme components that `row` of the table chooses (reconstruction, Riemann solver and
    /// integrator), in the order of [`SCHEME_KEYS`].
    const fn scheme_of_row(row: &Row) -> [&'static str; 3] {
        let combination = row.combination;
        [combination.reconstruction, combination.riemann_solver, combination.integrator]
    }

    /// The scheme components of the advection rows of `reference::combinations::TABLE` that M0's
    /// row, the table's first, does not choose, each once with its position in [`SCHEME_KEYS`],
    /// and M0's scheme. Fails for an advection row whose coordinates or boundaries are not M0's:
    /// a canonical problem cannot choose those, since its configuration has no key for them.
    fn components_beyond_m0() -> (Vec<(usize, &'static str)>, [&'static str; 3]) {
        let m0_row = TABLE.first().expect("the table starts with M0's row");
        let m0_scheme = scheme_of_row(m0_row);
        let advection =
            TABLE.iter().filter(|row| row.combination.system == m0_row.combination.system);
        let mesh_of = |row: &Row| (row.combination.coordinates, row.combination.boundaries);
        for row in advection.clone() {
            assert_eq!(
                mesh_of(row),
                mesh_of(m0_row),
                "{}: no canonical problem can run other coordinates or boundaries than M0's; \
                 give the configuration a key for them, a problem that runs the row, and this \
                 test a check of them",
                row.combination
            );
        }
        let chosen = advection.flat_map(|row| scheme_of_row(row).into_iter().enumerate());
        let mut components = Vec::new();
        for (position, component) in chosen {
            let in_m0 = m0_scheme.get(position) == Some(&component);
            if !in_m0 && !components.contains(&(position, component)) {
                components.push((position, component));
            }
        }
        assert!(!components.is_empty(), "the table has advection components beyond M0's");
        (components, m0_scheme)
    }

    // Goal: the canonical set runs every scheme component (reconstruction, Riemann solver and
    // integrator) of the advection rows of `reference`'s table of combinations beyond M0's
    // row, each in a problem named after it, so that the determinism hash covers them all; and
    // every other problem of the example `advection` runs M0's combination, as its line in the
    // hashes file was written for. A component that the table gains fails until it has a word in
    // `COMPONENT_WORDS` and a canonical problem; an advection row with other coordinates or
    // boundaries than M0's fails, since no problem can choose them. Method: read the table, and
    // the `scheme` table of each problem.
    #[test]
    fn the_canonical_set_covers_every_m0b_component() {
        let (components, m0_scheme) = components_beyond_m0();
        let word_of = |component: &str| {
            let found = COMPONENT_WORDS.iter().find(|(named, _)| *named == component);
            let word = found.map(|&(_, word)| word);
            word.unwrap_or_else(|| {
                panic!(
                    "{component}, in reference::combinations::TABLE, has no word in \
                     COMPONENT_WORDS: add one, and a canonical problem named after it that runs it"
                )
            })
        };
        let words: Vec<&str> =
            components.iter().map(|&(_, component)| word_of(component)).collect();
        let stale: Vec<&str> = COMPONENT_WORDS
            .iter()
            .map(|&(named, _)| named)
            .filter(|named| !components.iter().any(|&(_, component)| component == *named))
            .collect();
        assert!(
            stale.is_empty(),
            "COMPONENT_WORDS names {stale:?}, which no advection row of the table chooses beyond \
             M0's: drop them"
        );
        for (&(position, component), word) in components.iter().zip(&words) {
            let named = PROBLEMS.iter().filter(|problem| {
                let runs = scheme_of(problem).get(position) == Some(&component);
                runs && problem.name.starts_with(&format!("advection-{word}-"))
            });
            assert_eq!(named.count(), 1, "one problem is named after {component} and runs it");
        }
        let names_a_component = |problem: &&Problem| {
            let prefix = |word: &str| format!("advection-{word}-");
            words.iter().any(|word| problem.name.starts_with(&prefix(word)))
        };
        let named_count = PROBLEMS.iter().filter(names_a_component).count();
        assert_eq!(named_count, components.len(), "one problem per component beyond M0's");
        let advection = PROBLEMS.iter().filter(|problem| problem.example == "advection");
        for problem in advection.clone().filter(|problem| !names_a_component(problem)) {
            assert_eq!(scheme_of(problem), m0_scheme, "{} runs M0's combination", problem.name);
        }
        assert!(named_count < advection.count(), "M0's combination keeps problems of its own");
    }

    // Goal: the canonical set runs what M1 adds, so that the determinism hash covers it: Burgers'
    // equation, with each Riemann solver that it has, and the exact solver in a problem named after
    // it. The exact solver and HLLE each run the transonic Riemann problem 2, from -1 to 1, where
    // the one takes the sonic state and the other's term with both signal speeds is not zero; the
    // third problem runs the smooth profile. Method: read the configuration of each problem.
    #[test]
    fn the_canonical_set_covers_every_m1_component() {
        let transonic = "profile = \"riemann\"\noffset = 1.0\nbump = 0.5\n\
                         state_a = -1.0\nstate_b = 1.0\n";
        let m1_problems = [
            ("burgers-smooth-", "LLF", "profile = \"smooth\"\n"),
            ("burgers-exact-", "exact", transonic),
            ("burgers-hlle-", "HLLE", transonic),
        ];
        for (prefix, riemann_solver, values) in m1_problems {
            let named: Vec<&Problem> =
                PROBLEMS.iter().filter(|problem| problem.name.starts_with(prefix)).collect();
            let [problem] = named[..] else {
                panic!("one problem is named `{prefix}...`, not {}", named.len());
            };
            assert_eq!(problem.example, "burgers", "{} runs Burgers' equation", problem.name);
            let [_, chosen, _] = scheme_of(problem);
            assert_eq!(chosen, riemann_solver, "{}: its Riemann solver", problem.name);
            let table = problem.configuration.split_once("\n[burgers]\n").map(|(_, table)| table);
            let held = table.expect("a problem of the example sets its keys");
            assert!(held.starts_with(values), "{}: its profile: {held}", problem.name);
        }
        let burgers = PROBLEMS.iter().filter(|problem| problem.example == "burgers").count();
        assert_eq!(burgers, m1_problems.len(), "every problem of the example is listed above");
    }

    // Goal: the canonical set runs what M2 adds, so that the determinism hash covers it: the Euler
    // system, HLLC in a problem named after it, and outflow boundaries, each in a problem that has
    // the profile and the scheme of the M2 plan (`m2-example`); and the shear wave, whose
    // transverse velocities are not zero, along an axis other than x. Method: read the
    // configuration of each problem.
    #[test]
    fn the_canonical_set_covers_every_m2_component() {
        let shock_tube = "profile = \"shock tube\"\n";
        let m2_problems = [
            ("euler-hllc-sod-", ["PLM MC", "HLLC", "SSP-RK2"], "outflow", shock_tube),
            (
                "euler-hlle-toro-two-",
                ["donor cell", "HLLE", "forward Euler"],
                "outflow",
                shock_tube,
            ),
            (
                "euler-shu-osher-",
                ["PLM MC", "HLLC", "SSP-RK3"],
                "outflow",
                "profile = \"shu-osher\"\n",
            ),
            (
                "euler-shear-",
                ["PLM van Leer", "LLF", "SSP-RK2"],
                "periodic",
                "profile = \"wave\"\n",
            ),
        ];
        for (prefix, scheme, boundary, profile) in m2_problems {
            let named: Vec<&Problem> =
                PROBLEMS.iter().filter(|problem| problem.name.starts_with(prefix)).collect();
            let [problem] = named[..] else {
                panic!("one problem is named `{prefix}...`, not {}", named.len());
            };
            assert_eq!(problem.example, "euler", "{} runs the Euler equations", problem.name);
            assert_eq!(scheme_of(problem), scheme, "{}: its scheme", problem.name);
            let line = format!("\nboundary = \"{boundary}\"\n");
            assert!(problem.configuration.contains(&line), "{}: its boundaries", problem.name);
            let table = problem.configuration.split_once("\n[euler]\n").map(|(_, table)| table);
            let held = table.expect("a problem of the example sets its keys");
            assert!(held.contains(profile), "{}: its profile: {held}", problem.name);
        }
        let euler = PROBLEMS.iter().filter(|problem| problem.example == "euler");
        assert_eq!(
            euler.count(),
            m2_problems.len(),
            "every problem of the example is listed above"
        );
        let shear = PROBLEMS.iter().find(|problem| problem.name.starts_with("euler-shear-"));
        let turned = shear.expect("the shear wave is a canonical problem").configuration;
        assert!(turned.contains("\ncells_y = 64\n"), "the shear wave runs along y");
        assert!(turned.contains("\nwave_v = 0.25\nwave_w = -0.125\n"), "it has both velocities");
    }

    // Goal: the canonical set runs what M3 adds, so that the determinism hash covers it: the
    // shallow water equations with each hydrostatic solver in a problem named after it, over a
    // bed that is not flat both at rest and under moving water, whose source term is not zero, and
    // with a transverse velocity. Each problem has the profile and the scheme of the M3 plan
    // (`m3-example`). Method: read the configuration of each problem.
    #[test]
    fn the_canonical_set_covers_every_m3_component() {
        let m3_problems = [
            (
                "shallow-hydrostatic-hlle-dam-break-",
                ["PLM MC", "hydrostatic HLLE", "SSP-RK2"],
                "outflow",
                "profile = \"dam break\"\n",
            ),
            (
                "shallow-hydrostatic-llf-lake-",
                ["PLM van Leer", "hydrostatic LLF", "SSP-RK3"],
                "periodic",
                "profile = \"lake over a bump\"\n",
            ),
            (
                "shallow-steady-flow-",
                ["donor cell", "hydrostatic HLLE", "forward Euler"],
                "periodic",
                "profile = \"steady flow\"\n",
            ),
        ];
        for (prefix, scheme, boundary, profile) in m3_problems {
            let named: Vec<&Problem> =
                PROBLEMS.iter().filter(|problem| problem.name.starts_with(prefix)).collect();
            let [problem] = named[..] else {
                panic!("one problem is named `{prefix}...`, not {}", named.len());
            };
            assert_eq!(problem.example, "shallow", "{} runs shallow water", problem.name);
            assert_eq!(scheme_of(problem), scheme, "{}: its scheme", problem.name);
            let line = format!("\nboundary = \"{boundary}\"\n");
            assert!(problem.configuration.contains(&line), "{}: its boundaries", problem.name);
            let table = problem.configuration.split_once("\n[shallow]\n").map(|(_, table)| table);
            let held = table.expect("a problem of the example sets its keys");
            assert!(held.contains(profile), "{}: its profile: {held}", problem.name);
        }
        let shallow = PROBLEMS.iter().filter(|problem| problem.example == "shallow");
        assert_eq!(
            shallow.count(),
            m3_problems.len(),
            "every problem of the example is listed above"
        );
        let is_dam_break =
            |problem: &&Problem| problem.name.starts_with("shallow-hydrostatic-hlle-dam-break-");
        let dam_break = PROBLEMS.iter().find(is_dam_break).expect("the dam break is canonical");
        for value in ["\nleft_v = 0.5\n", "\nright_v = -0.25\n"] {
            assert!(dam_break.configuration.contains(value), "the dam break has {value:?}");
        }
    }

    /// The scheme components that the rows of the systems beyond advection choose and no advection
    /// row does, each once, with the example of its system, the system's name in lower case, and
    /// its position in [`SCHEME_KEYS`]. Only the systems that have a canonical problem count.
    fn components_beyond_advection() -> Vec<(String, usize, &'static str)> {
        let advection = TABLE.iter().filter(|row| row.combination.system == "advection");
        let shared: Vec<(usize, &str)> =
            advection.flat_map(|row| scheme_of_row(row).into_iter().enumerate()).collect();
        assert!(!shared.is_empty(), "the table has advection rows");
        let example_of = |row: &Row| row.combination.system.to_lowercase();
        let is_run = |row: &&Row| PROBLEMS.iter().any(|problem| problem.example == example_of(row));
        let mut components: Vec<(String, usize, &str)> = TABLE
            .iter()
            .filter(is_run)
            .flat_map(|row| {
                let chosen = scheme_of_row(row).into_iter().enumerate();
                chosen.map(move |(position, component)| (example_of(row), position, component))
            })
            .filter(|(_, position, component)| !shared.contains(&(*position, *component)))
            .collect();
        components.sort_unstable();
        components.dedup();
        let is_position = |entry: &(String, usize, &str)| entry.1 < SCHEME_KEYS.len();
        assert!(components.iter().all(is_position), "each is one of the scheme's components");
        components
    }

    // Goal: the canonical set follows `reference`'s table of combinations for each system beyond
    // advection that has a canonical problem, whose example has the system's name in lower case:
    // each of its problems runs a scheme that has a row of the system, and each component of its
    // rows that no advection row chooses, such as Burgers' Riemann solver `exact`, has one problem
    // named after it that runs it. A system without a canonical problem, whose rows land before the
    // solver runs it, is not checked. Method: read the table, and each problem's `scheme` table.
    #[test]
    fn the_canonical_set_covers_the_components_of_the_other_systems() {
        let components = components_beyond_advection();
        let exact = ("burgers".to_owned(), 1, "exact");
        assert!(components.contains(&exact), "Burgers' exact solver: {components:?}");
        for (example, position, component) in components {
            let prefix = format!("{example}-{}-", component.to_lowercase().replace(' ', "-"));
            let named = PROBLEMS.iter().filter(|problem| {
                let runs = scheme_of(problem).get(position) == Some(&component);
                runs && problem.example == example && problem.name.starts_with(&prefix)
            });
            assert_eq!(named.count(), 1, "one problem, `{prefix}...`, runs {component}");
        }
        for problem in PROBLEMS.iter().filter(|problem| problem.example != "advection") {
            let has_row = TABLE.iter().any(|row| {
                let is_system = row.combination.system.to_lowercase() == problem.example;
                is_system && scheme_of_row(row) == scheme_of(problem)
            });
            assert!(has_row, "{}: its scheme has a row of its system", problem.name);
        }
    }

    /// A [`super::HASHES_FILE`] with two problems, as a base holds it.
    const BASE_HASHES: &str = "\
# A comment.
advection-smooth-x fnv1a64:0000000000000001
advection-pulse-y fnv1a64:0000000000000002
";

    /// A [`super::RESULTS_VERSION_FILE`] that declares `version`.
    fn source(version: u32) -> String {
        format!(
            "/// The version.\npub const RESULTS_VERSION: u32 = {version};\nconst MAGIC: u8 = 0;\n"
        )
    }

    /// [`super::check_results_version`] of `head` against [`BASE_HASHES`], with the base's
    /// version 1 and the tree's `version`.
    fn checked(head: &str, version: u32) -> Result<String, String> {
        let sources = [source(1), source(version)];
        super::check_results_version("main", [BASE_HASHES, head], [&sources[0], &sources[1]])
    }

    // Goal: a tree that keeps every hash line of the base passes with its RESULTS_VERSION
    // unchanged, also when it adds a new problem's line or edits a comment, and so does one
    // that changes or removes an existing line and increments RESULTS_VERSION by one
    // (ADR-20261217-0324, point 1).
    #[test]
    fn an_existing_hash_line_that_changes_increments_results_version() {
        assert!(checked(BASE_HASHES, 1).is_ok(), "the same file");
        let added = format!("{BASE_HASHES}advection-pulse-x fnv1a64:0000000000000003\n");
        assert!(checked(&added, 1).is_ok(), "a new problem's line needs no increment");
        let commented = BASE_HASHES.replace("# A comment.", "# Another comment.\n#");
        assert!(checked(&commented, 1).is_ok(), "an edited comment needs no increment");
        let changed = BASE_HASHES.replace(":0000000000000001", ":00000000000000ff");
        let said = checked(&changed, 2).expect("a changed line with the increment passes");
        assert!(said.contains("from 1 to 2"), "{said}");
        let removed = BASE_HASHES.replace("advection-pulse-y fnv1a64:0000000000000002\n", "");
        assert!(checked(&removed, 2).is_ok(), "a removed line with the increment passes");
    }

    // Goal: a tree that changes, removes or renames a hash line of the base fails unless
    // RESULTS_VERSION goes up by exactly one, and the error names the base's line, the tree's
    // line for that problem, the version it must have and the fix (ADR-20261217-0324,
    // point 2).
    #[test]
    fn a_changed_hash_line_without_the_increment_fails() {
        let changed = BASE_HASHES.replace(":0000000000000001", ":00000000000000ff");
        let error = checked(&changed, 1).expect_err("a changed line without the increment");
        assert!(error.contains("`advection-smooth-x fnv1a64:0000000000000001`"), "{error}");
        assert!(error.contains("the tree has `advection-smooth-x fnv1a64:00000000000000ff`"));
        assert!(error.contains("set RESULTS_VERSION to 2"), "{error}");
        assert!(error.contains("ADR-20261217-0324"), "{error}");
        assert!(!error.contains("advection-pulse-y"), "only the changed line: {error}");
        assert!(checked(&changed, 3).is_err(), "an increment by two fails");
        assert!(checked(&changed, 0).is_err(), "a decrement fails");
        let renamed = BASE_HASHES.replace("advection-pulse-y", "advection-pulse-z");
        let lost = checked(&renamed, 1).expect_err("a renamed line without the increment");
        assert!(
            lost.contains(
                "`advection-pulse-y fnv1a64:0000000000000002`, for which the tree has no line"
            ),
            "{lost}"
        );
    }

    /// Runs git with `arguments` in `root`, with an identity of its own, since CI's runners have
    /// none, and asserts that it succeeds.
    fn git(root: &Path, arguments: &[&str]) {
        let identity = ["-c", "user.name=nami-test", "-c", "user.email=nami-test@invalid"];
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(identity)
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .status()
            .expect("git runs");
        assert!(status.success(), "git {arguments:?} succeeds in {}", root.display());
    }

    // Goal: the command reads the base's two files from a commit with `git show` and the
    // tree's from disk: in a git repository whose commit holds the base's files, a tree that
    // changes a hash line fails without the increment and passes with it, and a base that names
    // no commit fails, naming the `git show` that failed.
    #[test]
    fn the_increment_is_checked_against_a_commit() {
        let scratch = Scratch::new("determinism-results-version");
        let root = scratch.root();
        git(root, &["init", "--quiet"]);
        scratch.write(super::HASHES_FILE, BASE_HASHES);
        scratch.write(super::RESULTS_VERSION_FILE, &source(1));
        git(root, &["add", "--all"]);
        git(root, &["commit", "--quiet", "-m", "base"]);
        let kept = super::results_version_at(root, "HEAD").expect("the tree is the commit");
        assert!(kept.contains("need not go up"), "{kept}");
        let changed = BASE_HASHES.replace(":0000000000000001", ":00000000000000ff");
        scratch.write(super::HASHES_FILE, &changed);
        let error = super::results_version_at(root, "HEAD").expect_err("no increment");
        assert!(error.contains("set RESULTS_VERSION to 2"), "{error}");
        scratch.write(super::RESULTS_VERSION_FILE, &source(2));
        let bumped = super::results_version_at(root, "HEAD").expect("the increment");
        assert!(bumped.contains("from 1 to 2"), "{bumped}");
        let unknown = super::results_version_at(root, "nosuchcommit").expect_err("no commit");
        assert!(unknown.contains("`git show nosuchcommit:"), "{unknown}");
    }

    // Goal: a RESULTS_VERSION that the base or the tree does not declare on exactly one line
    // fails, so that the check never passes on a file it cannot read; and the option takes the
    // base commit as its one value.
    #[test]
    fn results_version_is_read_from_its_one_declaration() {
        let kept = [BASE_HASHES, BASE_HASHES];
        let one = source(1);
        let twice = format!("{one}{one}");
        let unended = "pub const RESULTS_VERSION: u32 = 1\n";
        let cases = [["", &one], [&twice, &one], [&one, ""], [&one, unended]];
        for [base, tree] in cases {
            let outcome = super::check_results_version("main", kept, [base, tree]);
            assert!(outcome.is_err(), "a file without one declaration fails: {base:?}, {tree:?}");
        }
        assert!(super::check_results_version("main", kept, [&one, &one]).is_ok(), "one each");
        let odd = "pub const RESULTS_VERSION: u32 = one;\n";
        let outcome = super::check_results_version("main", kept, [odd, &source(1)]);
        assert!(outcome.expect_err("not a number").contains("is not a u32"), "a number");
        assert_eq!(parse(&["--results-version", "8a42e3c"]), Some(Mode::ResultsVersion("8a42e3c")));
        for refused in [&["--results-version"][..], &["--results-version", "--write"]] {
            assert_eq!(parse(refused), None, "refused: {refused:?}");
        }
    }
}
