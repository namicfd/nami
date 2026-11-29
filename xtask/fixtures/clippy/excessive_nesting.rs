// expect: clippy::excessive_nesting
// Blocks nested deeper than `excessive-nesting-threshold` in clippy.toml.

/// Counts down through five nested conditions.
pub fn nested(flag: bool) -> u32 {
    if flag {
        if flag {
            if flag {
                if flag {
                    if flag {
                        return 5;
                    }
                }
            }
        }
    }
    0
}
