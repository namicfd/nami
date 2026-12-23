// expect: clippy::lossy_float_literal
// A float literal that the type cannot hold exactly.

/// 2^24 + 1 does not fit an `f32`.
pub const LOSSY: f32 = 16_777_217.0;
