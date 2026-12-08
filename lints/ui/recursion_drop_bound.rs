// UI test for `nami_recursion`: a `where` bound that names `Drop`. A `Drop` impl may not add
// bounds of its own (E0367), but a caller may bound a type by `Drop`. Resolving the type's
// `drop` then picks the caller's bound, not the impl, so the drops of a value of that type are
// not known, and the search fails closed. The compiler only warns of such a bound.

use std::marker::PhantomData;

struct Wrapper<T> {
    marker: PhantomData<T>,
}

impl<T> Drop for Wrapper<T> {
    fn drop(&mut self) {}
}

// Reported: the drop of `wrapper` does not resolve under the bound, so it is not known.
fn consume<U>(wrapper: Wrapper<U>)
where
    Wrapper<U>: Drop,
{
    let kept = &wrapper;
    assert!(core::mem::size_of_val(kept) == 0, "a wrapper holds no data");
}

struct Looping<T> {
    marker: PhantomData<T>,
}

// Recursive: dropping a `Looping` calls `again`, which drops another.
impl<T> Drop for Looping<T> {
    fn drop(&mut self) {
        again::<T>(Looping { marker: PhantomData });
    }
}

// Reported: under its bound, the drop of `value` does not resolve, so it is not known.
fn again<T>(value: Looping<T>)
where
    Looping<T>: Drop,
{
    let kept = &value;
    assert!(core::mem::size_of_val(kept) == 0, "a looping value holds no data");
}

fn main() {
    consume(Wrapper::<u8> { marker: PhantomData });
}
