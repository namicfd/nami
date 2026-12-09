// compile-flags: --test
// rustc-env:CARGO_MANIFEST_DIR={{cwd}}/{{src-base}}
// UI test for `nami_float_reduction`: a test harness. Here, beside the other cases, it is no
// integration test, so its sum is reported. The `ui_cases` test compiles it again in the
// `tests/` directory of a package, where it is an integration test and reports nothing.

fn sum_f64(values: &[f64]) -> f64 {
    values.iter().sum()
}
