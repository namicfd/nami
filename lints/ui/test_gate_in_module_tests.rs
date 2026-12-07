// compile-flags: --test

// The module of `test_gate_in_module.rs`. Compiled there, under its `#[cfg(test)]`, it is test
// code and stays quiet. Compiled as a case of its own, as the UI harness also does, it is no test
// module, so the gate in its helper fires.

fn helper() -> bool {
    cfg!(test)
}

// Goal: the helper is called from a test, so it is used.
#[test]
fn helper_runs() {
    assert!(helper(), "the helper sees the test build");
}
