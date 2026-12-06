# The hermetic environment of a Bazel test, sourced by every test wrapper in bazel/
# (docs/exec-plans/active/hermetic-bazel/plan.md, "What hermetic means here").
#
# Bazel's own test runner keeps Bazel's PATH; the test program never sees it. A wrapper gives
# the program a PATH of exactly one directory that it builds below $TEST_TMPDIR, or none at all:
#
# - the base: the programs of HERMETIC_BASE below, which every Linux machine and executor image
#   has (coreutils, findutils, grep, sed, bash and sh), linked from where the wrapper's own PATH
#   finds them, and glibc 2.39 or later, which hermetic_check_glibc checks;
# - the pinned tools that Bazel downloads by sha256: git from the Ubuntu packages of @test_tools,
#   rustup over the toolchains of @rustup_toolchains, cargo-nextest, and, for a test that links,
#   the C compiler of Bazel's C toolchain as `cc`, which the build itself links with
#   (ADR-20261206-1406: a known gap until the task hermetic-c-toolchain pins gcc).
#
# Nothing else: a program outside them is not found, and the test fails, naming it. The
# variables a pinned tool needs to find its own files point into its tree, and no variable of
# the host's environment reaches the test (hermetic_tools_env).
#
# Usage: `source "$PWD/bazel/hermetic.sh"` from a wrapper that Bazel runs in the runfiles of
# the main repository, where //bazel:hermetic.sh is a declared input.

# The programs of the base, by package: coreutils, findutils, grep, sed, bash, and the POSIX
# shell `sh`, which the tests' fake programs name in `#!/bin/sh` lines.
HERMETIC_BASE=(
  base64 basename cat chmod comm cp cut date dd df dirname du echo env expr false head id
  install join ln ls md5sum mkdir mkfifo mktemp mv nproc od paste printf pwd readlink realpath
  rm rmdir seq sha1sum sha256sum sleep sort split stat tail tee test timeout touch tr true
  truncate uname uniq wc yes
  find xargs
  grep
  sed
  bash
  sh
)

# The oldest glibc of the base: Ubuntu 24.04's, which the pinned packages need.
HERMETIC_GLIBC_MIN=(2 39)

# Where glibc lies on an x86_64 Linux machine, merged /usr or not.
HERMETIC_LIBC=(/usr/lib/x86_64-linux-gnu/libc.so.6 /lib/x86_64-linux-gnu/libc.so.6)

# The address that rustup would download from: it does not resolve, so an attempt to install a
# toolchain or a component fails instead of fetching one.
HERMETIC_NO_DOWNLOADS="https://static.rust-lang.invalid"

# The programs that rustup runs as proxies for the toolchain's own: each is a link to rustup.
HERMETIC_RUSTUP_PROXIES=(cargo cargo-clippy cargo-fmt clippy-driver rustc rustdoc rustfmt rustup)

hermetic_fail() {
  echo "hermetic.sh: $*" >&2
  exit 1
}

# Fails unless the base's glibc is HERMETIC_GLIBC_MIN or later, naming what it found.
hermetic_check_glibc() {
  local libc="" candidate banner version
  for candidate in "${HERMETIC_LIBC[@]}"; do
    if [[ -x "$candidate" ]]; then
      libc="$candidate"
      break
    fi
  done
  [[ -n "$libc" ]] || hermetic_fail "no glibc at ${HERMETIC_LIBC[*]}; the base needs glibc \
${HERMETIC_GLIBC_MIN[0]}.${HERMETIC_GLIBC_MIN[1]} or later (bazel/README.md)"
  banner="$("$libc")" || hermetic_fail "$libc does not run"
  version="$(sed -n '1s/.* version \([0-9][0-9]*\.[0-9][0-9]*\)\..*/\1/p' <<< "$banner")"
  [[ "$version" =~ ^([0-9]+)\.([0-9]+)$ ]] \
    || hermetic_fail "$libc names no version: ${banner%%$'\n'*}"
  local major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}"
  if ((major < HERMETIC_GLIBC_MIN[0] || (major == HERMETIC_GLIBC_MIN[0] \
    && minor < HERMETIC_GLIBC_MIN[1]))); then
    hermetic_fail "glibc $version at $libc; the base needs glibc \
${HERMETIC_GLIBC_MIN[0]}.${HERMETIC_GLIBC_MIN[1]} or later (bazel/README.md)"
  fi
}

# hermetic_absolute <path>: the path, made absolute against the current directory.
hermetic_absolute() {
  if [[ "$1" == /* ]]; then
    printf '%s\n' "$1"
  else
    printf '%s\n' "$PWD/$1"
  fi
}

# hermetic_bin <directory>: makes <directory> and links each program of the base into it, from
# where the absolute directories of the wrapper's own PATH find it. A missing one fails. The
# relative ones are left out: Bazel's test-setup.sh puts `.`, the runfiles, first, where a
# declared file could carry a base program's name.
hermetic_bin() {
  local bin="$1" program found directory
  local directories=()
  IFS=: read -r -a directories <<< "$PATH"
  mkdir -p "$bin"
  for program in "${HERMETIC_BASE[@]}"; do
    found=""
    for directory in "${directories[@]}"; do
      if [[ "$directory" == /* && -f "$directory/$program" && -x "$directory/$program" ]]; then
        found="$directory/$program"
        break
      fi
    done
    [[ -n "$found" ]] \
      || hermetic_fail "the base program $program is in no absolute directory of the wrapper's \
PATH: $PATH"
    ln -sfn "$found" "$bin/$program"
  done
}

# hermetic_link_programs <bin> <directory>: links every executable file of <directory> into
# <bin>, in place of a base program of the same name.
hermetic_link_programs() {
  local bin="$1" directory="$2" program
  [[ -d "$directory" ]] || hermetic_fail "$directory, a pinned tree's programs, is missing"
  for program in "$directory"/*; do
    if [[ -f "$program" && -x "$program" ]]; then
      ln -sfn "$program" "$bin/${program##*/}"
    fi
  done
}

# hermetic_copy <checkout> [relative paths to leave out...]: copies every file of the current
# directory, the runfiles, into <checkout>, dereferenced, with the files' modes and times. xtask
# walks the tree and rejects symlinks, and Bazel's runfiles are symlinks. Only declared data is
# copied: the test sees exactly its inputs, which is what makes its cached result trustworthy.
# A declared file whose link points nowhere fails, naming it, instead of being left out.
hermetic_copy() {
  local checkout="$1" relative
  shift
  local leave_out=()
  for relative in "$@"; do
    leave_out+=(! -path "./$relative")
  done
  local files="$TEST_TMPDIR/files" broken="$TEST_TMPDIR/broken"
  # With -L, find follows every link: one that is still a link points nowhere.
  find -L . -type l > "$broken"
  if [[ -s "$broken" ]]; then
    hermetic_fail "declared files whose links point nowhere: $(tr '\n' ' ' < "$broken")"
  fi
  find -L . -type f "${leave_out[@]}" -print0 > "$files"
  # The directories first, writable: `cp --parents` gives a directory it creates its source's
  # mode, and a read-only one would refuse the next file.
  mkdir -p "$checkout"
  (cd "$checkout" && sed -z 's|/[^/]*$||' "$files" | xargs -0 -r mkdir -p)
  xargs -0 -r cp -L --parents --preserve=mode,timestamps -t "$checkout" < "$files"
}

# hermetic_scratch <parent>: makes a fresh directory below the absolute directory <parent> and
# prints it. Cargo reads the `.cargo/config.toml` of every directory above the one it runs in,
# whatever CARGO_HOME says, so a cargo configuration in any directory above it fails, naming the
# file: the host's would otherwise reach the test, such as a `rustc-wrapper`.
hermetic_scratch() {
  local parent="$1" scratch directory name
  [[ "$parent" == /* ]] || hermetic_fail "the scratch parent $parent is not an absolute path"
  scratch="$(mktemp -d "$parent/nami-bazel.XXXXXX")" \
    || hermetic_fail "cannot make a scratch directory in $parent"
  directory="$(realpath "$scratch")"
  while [[ "$directory" != / ]]; do
    directory="$(dirname "$directory")"
    for name in config config.toml; do
      if [[ -e "${directory%/}/.cargo/$name" ]]; then
        rm -rf "$scratch"
        hermetic_fail "cargo would read ${directory%/}/.cargo/$name, above the scratch \
directory $scratch; move it, or give the wrapper another scratch parent"
      fi
    done
  done
  printf '%s\n' "$scratch"
}

# hermetic_options <arguments...>: reads the wrapper's options up to `--`, into HERMETIC_*:
#
#   --scratch-parent <dir>  where the scratch directory goes (required)
#   --tools <file>          the ROOT marker of @test_tools (required)
#   --toolchains <file>     the ROOT marker of @rustup_toolchains (required)
#   --rustup <file>         rustup-init (required)
#   --nextest <file>        cargo-nextest (required)
#   --cc <file>             the C compiler of Bazel's C toolchain, as `cc` (optional)
#
# Relative paths are runfiles paths. The arguments after `--` are left in HERMETIC_ARGUMENTS.
hermetic_options() {
  HERMETIC_SCRATCH_PARENT=""
  HERMETIC_TOOLS=""
  HERMETIC_TOOLCHAINS=""
  HERMETIC_RUSTUP=""
  HERMETIC_NEXTEST=""
  HERMETIC_CC=""
  while [[ $# -gt 0 && "$1" != -- ]]; do
    [[ $# -ge 2 ]] || hermetic_fail "the option $1 has no value"
    case "$1" in
      --scratch-parent) HERMETIC_SCRATCH_PARENT="$2" ;;
      --tools) HERMETIC_TOOLS="$(hermetic_absolute "$2")" ;;
      --toolchains) HERMETIC_TOOLCHAINS="$(hermetic_absolute "$2")" ;;
      --rustup) HERMETIC_RUSTUP="$(hermetic_absolute "$2")" ;;
      --nextest) HERMETIC_NEXTEST="$(hermetic_absolute "$2")" ;;
      --cc) HERMETIC_CC="$(hermetic_absolute "$2")" ;;
      *) hermetic_fail "unknown option $1" ;;
    esac
    shift 2
  done
  [[ "${1:-}" == -- ]] || hermetic_fail "the options end with --"
  shift
  local option variable
  for option in scratch-parent tools toolchains rustup nextest; do
    variable="HERMETIC_${option//-/_}"
    variable="${variable^^}"
    [[ -n "${!variable}" ]] || hermetic_fail "the option --$option is missing"
  done
  HERMETIC_ARGUMENTS=("$@")
}

# hermetic_tools_env <scratch>: builds the environment of a test that runs the pinned tools,
# from the options, into HERMETIC_ENV (for `env -i`): its PATH directory, rustup's and cargo's
# homes below <scratch>, an empty HOME, and the tools' own variables. Of the wrapper's own
# environment, only Bazel's TEST_* variables pass through.
hermetic_tools_env() {
  local scratch="$1"
  local tree="${HERMETIC_TOOLS%/*}/root"
  local libraries="$tree/usr/lib/x86_64-linux-gnu"
  local bin="$TEST_TMPDIR/bin"
  hermetic_bin "$bin"
  hermetic_link_programs "$bin" "$tree/usr/bin"
  local proxy
  for proxy in "${HERMETIC_RUSTUP_PROXIES[@]}"; do
    ln -sfn "$HERMETIC_RUSTUP" "$bin/$proxy"
  done
  ln -sfn "$HERMETIC_NEXTEST" "$bin/cargo-nextest"
  if [[ -n "$HERMETIC_CC" ]]; then
    ln -sfn "$HERMETIC_CC" "$bin/cc"
  fi

  local rustup_home="$scratch/rustup-home" toolchain
  local toolchains="${HERMETIC_TOOLCHAINS%/*}"
  mkdir -p "$rustup_home/toolchains" "$scratch/cargo-home" "$scratch/tmp" "$TEST_TMPDIR/home"
  for toolchain in "$toolchains"/toolchains/*; do
    ln -sfn "$toolchain" "$rustup_home/toolchains/${toolchain##*/}"
  done
  cp "$toolchains/settings.toml" "$rustup_home/settings.toml"

  HERMETIC_ENV=(
    "PATH=$bin"
    "HOME=$TEST_TMPDIR/home"
    "TMPDIR=$scratch/tmp"
    "CARGO_HOME=$scratch/cargo-home"
    "RUSTUP_HOME=$rustup_home"
    "RUSTUP_AUTO_INSTALL=0"
    "RUSTUP_DIST_SERVER=$HERMETIC_NO_DOWNLOADS"
    "RUSTUP_UPDATE_ROOT=$HERMETIC_NO_DOWNLOADS/rustup"
    # git's libraries. Every program of the test loads them first, the base's too: a base
    # program that needs a newer libpcre2 or zlib than the pinned ones fails to load, loudly.
    "LD_LIBRARY_PATH=$libraries"
    "GIT_EXEC_PATH=$tree/usr/lib/git-core"
    "GIT_TEMPLATE_DIR=$tree/usr/share/git-core/templates"
    "GIT_CONFIG_NOSYSTEM=1"
    # git must not find a repository above the copy: the output base may sit inside a checkout.
    "GIT_CEILING_DIRECTORIES=$scratch:$TEST_TMPDIR"
  )
  hermetic_test_variables
}

# hermetic_base_env: builds the environment of a test that runs only base programs into
# HERMETIC_ENV (for `env -i`): a PATH of the base and an empty HOME.
hermetic_base_env() {
  local bin="$TEST_TMPDIR/bin"
  hermetic_bin "$bin"
  mkdir -p "$TEST_TMPDIR/home"
  HERMETIC_ENV=("PATH=$bin" "HOME=$TEST_TMPDIR/home")
  hermetic_test_variables
}

# hermetic_test_variables: adds Bazel's TEST_* variables, such as TEST_TMPDIR, to HERMETIC_ENV.
# They are Bazel's, not the host's.
hermetic_test_variables() {
  local variable
  for variable in "${!TEST_@}"; do
    HERMETIC_ENV+=("$variable=${!variable}")
  done
}

hermetic_check_glibc
