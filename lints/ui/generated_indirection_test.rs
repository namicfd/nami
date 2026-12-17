// compile-flags: --test

// UI test for `nami_generated_indirection` in test code: a type that a macro writes inside a
// `#[cfg(test)]` module stays silent, and one outside it still fires in a test build.

macro_rules! pointer {
    ($name:ident) => {
        fn $name() -> fn(u32) -> u32 {
            core::convert::identity
        }
    };
}

// Goal: fires: outside the test module, also in a test build.
pointer!(shipped);

#[cfg(test)]
mod tests {
    // Goal: stays silent: the expansion is inside a `#[cfg(test)]` module.
    pointer!(tested);

    // Goal: the two generated functions both return the identity, so the case uses them.
    #[test]
    fn pointers_match() {
        assert_eq!(super::shipped()(1), tested()(1), "both are the identity");
    }
}
