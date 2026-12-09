// UI test for `nami_test_gate_in_body`: an item nested in a body is left before the body is. A
// function nested in a method's body, and the methods of an `impl` and of a trait in a function's
// body, are each left at their end, so the body left after them is the one around them; a
// `test` predicate in the nested function and in the method after it fires.

struct Counter;

impl Counter {
    // Fires twice: in the nested function, and in the method after it.
    fn next(&self) -> bool {
        fn nested() -> bool {
            cfg!(test)
        }
        nested() || cfg!(test)
    }
}

// Does not fire: the methods of an `impl` and of a trait in a function's body hold no predicate.
fn holder() -> u32 {
    struct Inner;

    impl Inner {
        fn one(&self) -> u32 {
            1
        }
    }

    trait Two {
        fn two(&self) -> u32 {
            2
        }
    }

    impl Two for Inner {}

    Inner.one() + Inner.two()
}

fn main() {
    assert!(!Counter.next(), "outside tests, neither predicate holds");
    assert_eq!(holder(), 3, "the nested methods run");
}
