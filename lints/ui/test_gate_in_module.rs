// compile-flags: --test

// UI test for `nami_test_gate_in_body` on a module in a file of its own: under `--test`, the
// compiler hands the lint the module's `#[cfg(test)]` as the trace of a `cfg` it found true,
// which makes the module test code, so the gate in its helper does not fire. The same holds for
// the module that a `macro_rules!` writes from the same file. The module's file is also a case
// of its own, `test_gate_in_module_tests.rs`, where it is no test module.

#[cfg(test)]
mod test_gate_in_module_tests;

// Does not fire, and does not crash the lint: a `macro_rules!` writes the same module, so the
// attribute's text is the macro's short `#[cfg($p)]`, while the predicate that the compiler
// traced, from the call, is longer.
macro_rules! gated {
    ($p:meta) => {
        #[cfg($p)]
        #[path = "test_gate_in_module_tests.rs"]
        mod gated_tests;
    };
}

gated!(all(test, not(a), not(b), not(c), not(d), not(e), not(f)));

// Fires: a function outside the module is not test code.
fn shipped() -> bool {
    cfg!(test)
}

// Goal: the function that ships is called from a test, so it is used.
#[test]
fn shipped_is_called() {
    assert!(shipped(), "the test build sees `test`");
}
