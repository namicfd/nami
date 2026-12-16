// UI test for `nami_recursion`: the bound on the types printed for one function in a message.
// Each function calls itself with its argument nested in more `Option`s. The message prints the
// call in full up to the bound, and elides the innermost types as `_` past it.

type Four<T> = Option<Option<Option<Option<T>>>>;

// Recursive, printed in full: 34 `Option`s around `T`.
fn nest34<T>(depth: u32) -> u32 {
    if depth == 0 {
        0
    } else {
        nest34::<Option<Option<Four<Four<Four<Four<Four<Four<Four<Four<T>>>>>>>>>>>(depth - 1)
    }
}

// Recursive, printed with the innermost types elided: 35 `Option`s around `T`.
fn nest35<T>(depth: u32) -> u32 {
    if depth == 0 {
        0
    } else {
        nest35::<Option<Option<Option<Four<Four<Four<Four<Four<Four<Four<Four<T>>>>>>>>>>>>(
            depth - 1,
        )
    }
}

fn main() {}
