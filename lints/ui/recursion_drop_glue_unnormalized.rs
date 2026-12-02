// UI test for `nami_recursion`: a type that the walk of what it holds cannot finish, because a
// type that its fields hold does not normalize. Such a type is reported, whatever its doc says:
// the depth-cap exemption (ADR-20261202-0649, point 2) applies only where the walk finishes.

trait Step {
    type Output;
}

impl Step for u8 {
    type Output = u8;
}

// Each `Grow` adds one step to the normalizing of `<Grow<..> as Step>::Output`.
struct Grow<T>(T);

impl<T: Step> Step for Grow<T> {
    type Output = <T as Step>::Output;
}

// `Wrap`'s field is a projection, which the walk normalizes with the arguments that a holder
// gives `Wrap`.
struct Wrap<T: Step> {
    output: <T as Step>::Output,
}

type Grow8<T> = Grow<Grow<Grow<Grow<Grow<Grow<Grow<Grow<T>>>>>>>>;
type Grow64<T> = Grow8<Grow8<Grow8<Grow8<Grow8<Grow8<Grow8<Grow8<T>>>>>>>>;

// The constant that the depth-cap line below names.
const LEVELS_MAX: u32 = 8;

// Not reported: 64 steps normalize.
struct Shallow {
    wrap: Wrap<Grow64<u8>>,
}

// Reported: the crate compiles, but normalizing the field of `Wrap` with 130 `Grow`s overflows
// the default recursion limit of 128, so the walk cannot finish and the depth-cap line does not
// exempt it. `Deep` does not hold itself: the case records what the lint does, not a policy.
/// Nesting depth capped by `LEVELS_MAX`.
struct Deep {
    wrap: Wrap<Grow64<Grow64<Grow<Grow<u8>>>>>,
}

fn main() {}
