//! The scripts that may have the executable bit, for the rule `executable`.
//!
//! The list is a file of its own because it has a code owner (`.github/CODEOWNERS`): a longer list
//! loosens the rule, and nothing but the owner's review sees that (ADR-20261222-1448, point 3).

/// The files that may have the executable bit (`executable`): the scripts that are run directly.
pub(super) const EXECUTABLES: [&str; 12] = [
    "bazel/bazel.sh",
    "bazel/check-full.sh",
    "bazel/check.sh",
    "bazel/checkout_test.sh",
    "bazel/crate_test.sh",
    "bazel/deny/deny_test.sh",
    "bazel/determinism_write.sh",
    "bazel/ratchet.sh",
    "bazel/sweep.sh",
    "bazel/test_integrity.sh",
    "bazel/workspace_status.sh",
    "bazel/xtask_test.sh",
];
