// expect: clippy::disallowed_names
// Every abbreviation that `disallowed-names` in `clippy.toml` lists, and one of the names that
// clippy lists by default (ADR-20261223-0701).

/// The sum of the counts and one.
#[must_use]
pub fn sum_counts(counts: [u32; 12]) -> u32 {
    let [tmp, temp, val, idx, ctx, cfg, src, cnt, res, ret, data, info] = counts;
    let foo = 1;
    foo + tmp + temp + val + idx + ctx + cfg + src + cnt + res + ret + data + info
}
