// expect: clippy::excessive_nesting
// Blocks nested deeper than `excessive-nesting-threshold` in clippy.toml.

/// Returns 5 from inside five nested conditions on `flag`, and 0 when `flag` is false.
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
