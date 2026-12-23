// expect: clippy::upper_case_acronyms
// An acronym in capitals inside a longer name, which only
// `upper-case-acronyms-aggressive = true` in clippy.toml reports.

/// A solver named the wrong way.
pub struct FluxHLLC;
