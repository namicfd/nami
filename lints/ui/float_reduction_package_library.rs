// rustc-env:CARGO_MANIFEST_DIR={{cwd}}/{{src-base}}
// UI test for `nami_float_reduction`: a crate that is no test harness. Its sum is reported here,
// and also where the test `ui_in_a_tests_directory` compiles it again, in the `tests/` directory
// of a package: only a test harness there is an integration test.

fn sum_f64(values: &[f64]) -> f64 {
    values.iter().sum()
}

fn main() {
    let total = sum_f64(&[1.0, 2.0]);
    assert!(total.to_bits() == 3.0_f64.to_bits(), "a small sum is exact");
}
