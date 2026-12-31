# nami

<p align="center">
  <img src="docs/branding/wordmark-dark.png" alt="nami" width="640">
</p>

nami is a finite-volume framework for hyperbolic conservation laws (advection, Burgers, shallow
water, Euler, MHD), written in Rust in TigerStyle.

## Prerequisites

nami builds on x86_64 Linux and on Apple Silicon Macs. It needs:

- **git**, and a clone of this repository.
- **On a Mac, Apple's command line tools:** `xcode-select --install`.
- **On Linux, a Wayland desktop** for the viewer's window. The simulations need none.
- **bazelisk v1.31.0,** which fetches the right Bazel. `bazel/bazel.sh` runs only this version, and
  checks its sha256. Install it from the root of the checkout, into `tools-local/`, which git
  ignores. On Linux:

  ```sh
  mkdir -p tools-local
  curl --fail --location --output tools-local/bazelisk \
    https://github.com/bazelbuild/bazelisk/releases/download/v1.31.0/bazelisk-linux-amd64
  chmod +x tools-local/bazelisk
  ```

  On a Mac:

  ```sh
  mkdir -p tools-local
  curl --fail --location --output tools-local/bazelisk \
    https://github.com/bazelbuild/bazelisk/releases/download/v1.31.0/bazelisk-darwin-arm64
  chmod +x tools-local/bazelisk
  ```

Rust need not be installed: Bazel brings its own.

## First run

From the root of the checkout, run Sod's shock tube, and look at it:

```sh
bazel/bazel.sh run --config=release //crates/solver:euler_example -- run crates/solver/examples/sod.toml
bazel/bazel.sh run --config=release //apps/viewer -- open runs/sod
```

The first build of each downloads what it needs and takes a while. The run writes to `runs/sod`,
which git ignores. The window opens on the density at the end time: the slider goes through the
times, and the tabs `spacetime` and `scalars` show the whole run and its totals.

`--set` changes a value of the configuration for one run. To compare two schemes, run the same
problem with another Riemann solver, into a directory of its own, and open both runs:

```sh
bazel/bazel.sh run --config=release //crates/solver:euler_example -- run crates/solver/examples/sod.toml \
  --set 'scheme.riemann_solver="LLF"' --set 'run.directory="runs/llf"'
bazel/bazel.sh run --config=release //apps/viewer -- open runs/sod runs/llf
```

There is an example for each system but MHD, which is not built yet, with a configuration beside
it. Its documentation, at the top of the `.rs` file, explains the keys and the schemes.

| Example | Target | Configuration |
|---|---|---|
| [Advection](crates/solver/examples/advection.rs) | `//crates/solver:advection_example` | `crates/solver/examples/pulse.toml` |
| [Burgers](crates/solver/examples/burgers.rs) | `//crates/solver:burgers_example` | `crates/solver/examples/rarefaction.toml` |
| [Euler](crates/solver/examples/euler.rs) | `//crates/solver:euler_example` | `crates/solver/examples/sod.toml` |
| [Shallow water](crates/solver/examples/shallow.rs) | `//crates/solver:shallow_example` | `crates/solver/examples/dam_break.toml` |

## Documentation

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md): how the code is organised.
- [`docs/TIGER_STYLE.md`](docs/TIGER_STYLE.md): the style guide.
- [`docs/design/`](docs/design/): the policy decisions, and the reasons behind the rules.
- [`bazel/README.md`](bazel/README.md): the build, the tests and the checks.
- [`AGENTS.md`](AGENTS.md): the guide for the coding agents that write most of the code.

MIT licensed: see [`LICENSE`](LICENSE).
