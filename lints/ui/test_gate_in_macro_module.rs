// compile-flags: --test

// UI test for `nami_test_gate_in_body` on a module in a file of its own that a `macro_rules!`
// declares: the attribute's text is the macro's short `#[cfg($p)]`, while the predicate that the
// compiler traced, from the call, is longer. The predicate implies `test`, so the module is test
// code and the gate in its helper does not fire; the lint reads the traced predicate without
// running out, and does not crash. The module's file is the one of `test_gate_in_module.rs`.

macro_rules! gated {
    ($p:meta) => {
        #[cfg($p)]
        mod test_gate_in_module_tests;
    };
}

gated!(all(test, not(a), not(b), not(c), not(d), not(e), not(f)));
