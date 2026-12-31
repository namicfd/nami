//! Source terms (ADR-0037, point 2): what a cell gains besides its fluxes.
//!
//! A [`SourceTerm`] gives the source of one cell from the states at the cell's two faces normal to
//! a sweep, the same reconstructed states that the Riemann solver reads there. A source that must
//! balance a flux difference, as that of a sloping bed does for water at rest, can then be built
//! from the same terms as the fluxes and balance them bit for bit.
//!
//! **Units and sign.** The source S stands on the right-hand side, in units of a flux difference:
//! the cell's average changes by `(Δt/Δx) (S − (F_{i+½} − F_{i−½}))`, with S the integral of the
//! source density over the cell's length along the sweep. The coordinates multiply both by the
//! same factor ([`crate::coordinates::Coordinates::source_change`]), and
//! [`crate::update::add_source_row`] adds the source to a row.
//!
//! **When it runs.** The solver evaluates the source in every stage, from the state that the
//! stage's fluxes read, and adds it after the flux update (ADR-0038, phase 5).
//!
//! **Checks.** A source is computed once per cell in a loop over a row, so it returns a flag of its
//! checks, [`CheckedSource::checks_pass`], as a Riemann solver does (`crate::riemann`). The loop
//! asserts the flags once per row, in every build (ADR-20261215-1518). That the source is finite is
//! not in the flag: `crate::update::SourceRow` asserts it once per row, in every build.

use crate::system::{EquationSystem, Zero};

/// The primitive states on the two sides of a face, in the face frame.
#[derive(Clone, Copy, Debug)]
pub struct FaceSides<Primitive> {
    /// The state on the side the normal points away from: that of lower i, j or k.
    pub left: Primitive,
    /// The state on the side the normal points to: that of higher i, j or k.
    pub right: Primitive,
}

/// The states at the two faces of a cell normal to a sweep.
///
/// The cell itself lies on the right of its low face and on the left of its high face, so
/// `low.right` and `high.left` are the cell's own reconstructed states, and `low.left` and
/// `high.right` are its neighbours'.
#[derive(Clone, Copy, Debug)]
pub struct CellFaces<Primitive> {
    /// The states at the face on the side of lower i, j or k.
    pub low: FaceSides<Primitive>,
    /// The states at the face on the side of higher i, j or k.
    pub high: FaceSides<Primitive>,
}

/// The source of one cell and whether the source term's checks held there.
///
/// The flag is computed without a branch. The caller folds the flags of a row's cells with `&` and
/// asserts the result once per row, in every build (ADR-20261215-1518).
#[derive(Clone, Copy, Debug)]
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
pub struct CheckedSource<Conserved> {
    /// The source of each conserved variable, in units of a flux difference, with the sign of the
    /// right-hand side.
    pub source: Conserved,
    /// True when the source term's checks held in the cell. Whether the source is finite is not in
    /// it: the update asserts that once per row (`crate::update::SourceRow`).
    pub checks_pass: bool,
}

/// A source term of the equation system `E`.
///
/// It is for a source that balances a flux difference, as that of a bed's slope does: one whose
/// integral over the cell follows from the states at the cell's faces and the system's parameters,
/// which is all that it sees. It acts once per sweep.
///
/// It does not fit a source that is given as a density, such as friction or a constant gravity.
/// That needs the cell's own state, its length, its position or the time, which the trait does not
/// pass. It also acts once per cell, so with two active axes this trait would add it twice. It gets
/// a trait of its own with the first plan that has one (ADR-20261225-0807, point 7).
pub trait SourceTerm<E: EquationSystem> {
    /// Whether there is a source. The solver allocates a pool for the source, evaluates it and adds
    /// it only where this is true; it is false for [`NoSource`] alone.
    const PRESENT: bool;

    /// The source of a cell from the states at its two faces normal to a sweep, in units of a flux
    /// difference, with the flag of its checks. The states, the parameters and the source returned
    /// are in the face frame. The caller moves the source back into the global frame, which changes
    /// no bit of its values ([`crate::system::FaceFrame`]).
    fn source(
        faces: CellFaces<E::Primitive>,
        parameters: &E::Parameters,
    ) -> CheckedSource<E::Conserved>;
}

/// No source term: the solver recognises it by [`SourceTerm::PRESENT`] and skips it.
#[derive(Clone, Copy, Debug)]
pub struct NoSource;

impl<E: EquationSystem> SourceTerm<E> for NoSource {
    const PRESENT: bool = false;

    /// Zero. The solver does not call it.
    fn source(_: CellFaces<E::Primitive>, _: &E::Parameters) -> CheckedSource<E::Conserved> {
        CheckedSource { source: E::Conserved::ZERO, checks_pass: true }
    }
}

#[cfg(test)]
mod tests {
    use super::{CellFaces, FaceSides, NoSource, SourceTerm};
    use crate::advection::{Advection, AdvectionParameters, Scalar};

    // Goal: `NoSource` says that it is no source, and its source is zero with a flag that holds, so
    // that a caller that did not skip it would change no value.
    #[test]
    fn no_source_is_absent_and_zero() {
        const { assert!(!<NoSource as SourceTerm<Advection>>::PRESENT, "there is no source") };
        let sides = |left, right| FaceSides {
            left: Scalar { value: left },
            right: Scalar { value: right },
        };
        let faces = CellFaces { low: sides(1.0, 2.0), high: sides(3.0, 4.0) };
        let parameters = AdvectionParameters { velocity: [1.0, 0.0, 0.0] };
        let found = <NoSource as SourceTerm<Advection>>::source(faces, &parameters);
        assert_eq!(found.source.value.to_bits(), 0.0_f64.to_bits(), "a source of zero");
        assert!(found.checks_pass, "nothing to check");
    }
}
