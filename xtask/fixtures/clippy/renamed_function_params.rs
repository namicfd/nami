// expect: clippy::renamed_function_params
// A trait method implemented with a parameter name the trait does not use.

/// Something that can be compared with another of its kind.
pub trait Compare {
    /// True if `self` equals `other`.
    fn same(&self, other: &Self) -> bool;
}

/// A count.
#[derive(Debug)]
pub struct Count(pub u32);

impl Compare for Count {
    fn same(&self, that: &Self) -> bool {
        self.0 == that.0
    }
}
