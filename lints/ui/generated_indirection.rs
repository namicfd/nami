// UI test for `nami_generated_indirection`: a `dyn` or function pointer type that a macro's
// expansion writes fires, at the outermost macro call in this file; one written in the source, also
// as a macro's argument, and what core's derives and `format_args!` write stay silent.

use std::fmt::Debug;

// Goal: fires, twice: the expansion writes a `dyn` type, once per call.
macro_rules! boxed_callback {
    ($name:ident) => {
        struct $name {
            callback: Box<dyn Fn(u32) -> u32>,
        }
    };
}

boxed_callback!(First);
boxed_callback!(Second);

// Goal: fires: the expansion writes a function pointer type.
macro_rules! pointer_table {
    () => {
        static TABLE: [fn(u32) -> u32; 1] = [identity];
    };
}

pointer_table!();

// Goal: fires: a function pointer type in a body that the expansion writes, a cast.
macro_rules! as_pointer {
    ($function:ident) => {
        $function as fn(u32) -> u32
    };
}

// Goal: fires: the `fn` comes from the macro's body and its parameter list from the input, a
// shape that tidy does not see in macro tokens.
macro_rules! pointer_alias {
    ($name:ident, $arguments:tt, $result:ty) => {
        type $name = fn $arguments -> $result;
    };
}

pointer_alias!(Alias, (u32), u32);

// Goal: fires: only core's and std's `format_args!` is exempt, not a local macro of that name.
macro_rules! format_args {
    () => {
        static FORMATTER: fn(u32) -> u32 = identity;
    };
}

format_args!();

// Goal: stays silent: the `dyn` type is the macro's argument, written in this file.
macro_rules! holder {
    ($name:ident, $field:ty) => {
        struct $name {
            field: $field,
        }
    };
}

holder!(Passed, Box<dyn Debug>);

// Goal: stays silent: written in the source, not by a macro (tidy reads it).
struct Written {
    callback: fn(u32) -> u32,
}

// Goal: stays silent: core's `#[derive(Debug)]` writes `&[&dyn Debug]` for more than five fields.
#[derive(Debug)]
struct Wide {
    first: u32,
    second: u32,
    third: u32,
    fourth: u32,
    fifth: u32,
    sixth: u32,
}

fn identity(value: u32) -> u32 {
    value
}

fn main() {
    let first = First { callback: Box::new(identity) };
    let second = Second { callback: Box::new(identity) };
    let pointer = as_pointer!(identity);
    let passed = Passed { field: Box::new(1_u32) };
    let written = Written { callback: identity };
    let wide = Wide { first: 1, second: 2, third: 3, fourth: 4, fifth: 5, sixth: 6 };
    // Goal: stays silent: what `format_args!` writes, through `println!`.
    println!("{wide:?} {:?}", passed.field);
    let _ = (first.callback)(1) + (second.callback)(2) + pointer(3) + (written.callback)(4);
    let _ = TABLE[0](5);
}

// Goal: fires once, at the `outer_alias!` call written here, and names `inner_alias`, the
// innermost macro, whose expansion writes the function pointer type.
macro_rules! inner_alias {
    ($name:ident) => {
        type $name = fn(u32) -> u32;
    };
}

macro_rules! outer_alias {
    ($name:ident) => {
        inner_alias!($name);
    };
}

outer_alias!(Nested);
