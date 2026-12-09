// UI test for `nami_test_gate_in_body` on a `cfg` with more than one predicate, which the
// compiler rejects: the lint reads it as no test code, so the gate in the function fires, before
// the compiler's own error.

#[cfg(test, unix)]
fn malformed() -> bool {
    cfg!(test)
}

fn main() {}
