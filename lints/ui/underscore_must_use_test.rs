// compile-flags: --test

// UI test for `nami_underscore_must_use` in test code, which is not exempt: a `should_panic` test
// that drops the result of the call it expects to panic still fires.

#[must_use]
fn checked(value: u32) -> u32 {
    assert!(value > 0, "value must be positive");
    value
}

fn fallible() -> Result<u32, String> {
    Ok(1)
}

// Goal: fires on a should_panic test that drops the must_use result of its call.
#[test]
#[should_panic(expected = "value must be positive")]
fn checked_rejects_zero() {
    let _checked = checked(0);
}

// Goal: fires on a test that drops a Result under an _name.
#[test]
fn fallible_is_dropped() {
    let _result = fallible();
}

// Goal: stays silent on a test that reads the Result.
#[test]
fn fallible_is_read() {
    let result = fallible();
    assert_eq!(result, Ok(1), "fallible succeeds");
}
