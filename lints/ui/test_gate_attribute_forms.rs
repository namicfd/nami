// UI test for `nami_test_gate_in_body` on the forms of attributes, predicates and macro calls
// that the main case does not hold. A function is test code only under `#[test]` or a `cfg`
// whose predicate implies `test`: not under another attribute naming `test`, a doc comment,
// `not(test)`, `test = ".."` or an empty `any()`. A `cfg_attr` nested in another that applies a
// `cfg` fires, and so does a `cfg!` in the signature of a function nested in a body. A test
// scope with a second attribute after it, `any(test)`, a function nested in a method, a method
// in a function, a `cfg_attr` or `cfg` that does not name `test`, another attribute that names
// `test` and `cfg`, a macro call outside any body, and a `#[..]` in a macro's tokens that is no
// `cfg` naming `test` do not.

/// Takes any tokens and expands to nothing.
macro_rules! ignore {
    ($($tokens:tt)*) => {};
}

// Fires: a `cfg_attr` inside another applies a `cfg` under `test`.
fn nested_removal(value: u32) -> u32 {
    #[cfg_attr(test, cfg_attr(unix, cfg(any())))]
    let value = value + 1;
    value
}

// Fires: an attribute that names `test` but is no `cfg` makes no test code.
#[allow(test)]
fn allowed_test() -> bool {
    cfg!(test)
}

/// Fires: a doc comment makes no test code.
fn documented() -> bool {
    cfg!(test)
}

// Fires: `not(test)` builds outside tests.
#[cfg(not(test))]
fn not_tested() -> bool {
    cfg!(test)
}

// Fires: `test = ".."` is another predicate than `test`.
#[cfg(test = "x")]
fn test_valued() -> bool {
    cfg!(test)
}

// Fires: an empty `any()` builds nowhere, so it is no test code.
#[cfg(any())]
fn never() -> bool {
    cfg!(test)
}

// Fires: the signature of a function nested in a body is in the outer body.
fn outer() -> usize {
    fn inner() -> [u8; cfg!(test) as usize] {
        [0; cfg!(unix) as usize * 0]
    }
    inner().len()
}

// Does not fire: the function is test code, whatever attribute follows its `cfg`.
#[cfg(test)]
#[inline]
fn tested() -> bool {
    cfg!(test)
}

// Does not fire: `any(test)` implies `test`.
#[cfg(any(test))]
fn any_tested() -> bool {
    cfg!(test)
}

struct Counter;

impl Counter {
    // Does not fire: a function nested in a method, and the method's body after it.
    fn total(&self) -> u32 {
        fn one() -> u32 {
            1
        }
        one() + one()
    }
}

// Does not fire: a method of an `impl` in a function's body, and the body after it.
fn local_impl() -> u32 {
    struct Local;
    impl Local {
        fn two(&self) -> u32 {
            2
        }
    }
    Local.two()
}

// Does not fire: a `cfg_attr` or a `cfg` that does not name `test`, and attributes other than
// `cfg` and `cfg_attr` that name `test` and `cfg`, also as an attribute that a `cfg_attr`
// applies.
fn allowed() -> u32 {
    #[allow(test, cfg)]
    let value = 1;
    #[cfg_attr(unix, cfg(any()))]
    let _unused = 2;
    #[cfg(debug_assertions)]
    let _debug = 3;
    #[cfg_attr(test, allow(unused, cfg))]
    let other = 4;
    value + other
}

// Does not fire: a macro call outside any body.
ignore!(cfg!(test));

// Does not fire: a `#[..]` in a macro's tokens that starts with a group, whose first token has
// no group after it, that is no `cfg`, or that is a `cfg` not naming `test`.
fn tokens() {
    ignore!(#[1] test);
    ignore!(#[(cfg)] test);
    ignore!(
        #[cfg]
        test
    );
    ignore!(
        #[allow(test)]
        value
    );
    ignore!(
        #[cfg(unix)]
        value
    );
}

fn main() {
    tokens();
    println!(
        "{} {} {} {} {} {} {}",
        nested_removal(1),
        Counter.total(),
        allowed(),
        allowed_test(),
        documented(),
        outer(),
        local_impl()
    );
}
