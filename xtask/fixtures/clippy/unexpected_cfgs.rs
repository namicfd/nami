// expect: unexpected_cfgs
// A `cfg` name that the lint table does not declare.

/// Compiled under a configuration that does not exist.
#[cfg(not_a_declared_cfg)]
pub fn hidden() {}
