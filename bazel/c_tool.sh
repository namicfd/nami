#!/usr/bin/env bash
# A program of the pinned C toolchain, @c_toolchain (bazel/debs.bzl, deb_c_toolchain): the
# repository holds one copy of this script per tool, as bin/<tool>, and each runs the tool of
# that name from the repository's root/, the Ubuntu packages of gcc and binutils.
#
# Bazel's link actions run it through the C toolchain that MODULE.bazel registers, and a test
# that links (xtask_test(cc = True)) as `cc`, through a link that bazel/hermetic.sh makes: the
# script follows that link to find the repository. It gives the tool:
#
# - the packages' own libraries (libgmp, libmpfr, libisl, libbfd and the rest) first, through
#   LD_LIBRARY_PATH: of the host only glibc, which runs every program of the base;
# - a PATH of root/usr/bin alone, so that a program the tool looks for is the tree's or none;
# - for gcc and cpp, the repository's sysroot/ (libc6-dev, the C library it links against,
#   and the kernel headers) as --sysroot, and root/usr/bin/ as -B, where gcc finds `as` and
#   `ld` before anywhere else. gcc finds cc1, collect2, crtbegin.o and libgcc relative to
#   itself, in root/.
#
# Nothing of the host's /usr/bin, /usr/lib/gcc or /usr/include reaches the tool: a file that
# the tree lacks fails the tool. Bazel's link actions run the tree's `ld`. A rustc that asks
# for its own rust-lld instead (-fuse-ld=lld, with a -B of its own after this one) gets it,
# with the start files and libraries above.
set -euo pipefail

# Its own path: in Bazel's execution root, as given, relative to the action's directory, so
# that the headers a compile reports lie below the execution root, where Bazel checks them
# against the declared files; through bazel/hermetic.sh's `cc` link, which lies outside the
# repository, resolved.
self="${BASH_SOURCE[0]}"
if [[ ! -d "${self%/bin/*}/root" ]]; then
  self="$(realpath -- "$self")"
fi
repository="${self%/bin/*}"
tool="${self##*/}"
root="$repository/root"
sysroot="$repository/sysroot"
[[ -d "$root/usr/bin" && -d "$sysroot/usr/lib" ]] \
  || { echo "c_tool.sh: $repository holds no root/ and sysroot/ of the C toolchain" >&2; exit 1; }
absolute="$root"
[[ "$absolute" == /* ]] || absolute="$PWD/$absolute"

export LD_LIBRARY_PATH="$absolute/usr/lib/x86_64-linux-gnu"
export PATH="$absolute/usr/bin"
case "$tool" in
  gcc | cpp)
    # gcc's own headers and the sysroot's by the path given here, not by the resolved one gcc
    # finds itself, in stock gcc's order and after every directory the caller names: the
    # -idirafter options come after the caller's, and mark the directories system headers.
    # -nostdinc drops the stdc-predef.h that stock gcc includes in a hosted compile, so it is
    # included here, from the sysroot: in every compile, -ffreestanding too, by its path, so
    # not as a system header.
    exec "$root/usr/bin/x86_64-linux-gnu-$tool-13" "--sysroot=$sysroot" "-B$root/usr/bin/" \
      -nostdinc -include "$sysroot/usr/include/stdc-predef.h" "$@" \
      -idirafter "$root/usr/lib/gcc/x86_64-linux-gnu/13/include" \
      -idirafter "$sysroot/usr/include/x86_64-linux-gnu" -idirafter "$sysroot/usr/include"
    ;;
  *)
    exec "$root/usr/bin/x86_64-linux-gnu-$tool" "$@"
    ;;
esac
