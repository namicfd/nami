//! Coordinates: the face areas and cell volumes of the conservative update (ADR-0035, ADR-0037).
//!
//! The update in area/volume form is `ū ← ū − (Δt/V) (A_high F_high − A_low F_low)`, one sweep
//! per direction (`crate::update`). Only the ratio of an area to a volume enters it, so a
//! coordinate system gives both per unit of the cell's cross-section across the sweep: for a
//! sweep along x, divided by `Δy Δz`. Cartesian coordinates then have an area of exactly 1 and a
//! volume of exactly `Δx`, and the update rounds exactly as `(Δt/Δx) (F_high − F_low)`, the 1D
//! form. With `A = Δy Δz` and `V = Δx Δy Δz` it would not: `A/V` rounds differently from `1/Δx`,
//! and a 1D problem embedded in 3D would no longer give the 1D bits (ADR-0042, point 4;
//! `docs/ARCHITECTURE.md`, § 4(b)).
//!
//! Cartesian coordinates have no geometric source term, so this trait has no method for one. The
//! form of such a term depends on the equation system (ADR-0037).

use crate::system::Direction;

/// The geometry that the conservative update reads: face areas and cell volumes.
///
/// Both are given per unit of the cell's cross-section across `direction` (see the module doc),
/// so only their ratio has a meaning. Every face normal to a direction has the same area and
/// every cell the same volume, as on a uniform Cartesian block, so the methods take the
/// direction alone. Both are positive and finite.
pub trait Coordinates {
    /// The area of a face normal to `direction`, per unit of the cross-section across it.
    fn face_area(&self, direction: Direction) -> f64;

    /// The volume of a cell, per unit of its cross-section across `direction`: its length along
    /// `direction`.
    fn cell_volume(&self, direction: Direction) -> f64;
}

/// Cartesian coordinates on a uniform block: areas of exactly 1, volumes of exactly the spacing.
///
/// The area is the constant 1, so `1 × F` folds away and rounds as `F` even where it does not;
/// the volume is the spacing along the sweep, a constant of the block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cartesian {
    /// The cell's lengths along x, y and z, in the global frame `[Δx, Δy, Δz]`: positive and
    /// finite.
    spacing: [f64; 3],
}

impl Cartesian {
    /// Coordinates with the cell lengths `spacing`, `[Δx, Δy, Δz]`, each asserted positive and
    /// finite.
    #[must_use]
    pub fn new(spacing: [f64; 3]) -> Self {
        let positive = spacing.iter().all(|length| *length > 0.0);
        assert!(positive, "a cell length must be positive: {spacing:?}");
        let finite = spacing.iter().all(|length| length.is_finite());
        assert!(finite, "a cell length must be finite: {spacing:?}");
        Self { spacing }
    }
}

impl Coordinates for Cartesian {
    /// Exactly 1: a face normal to `direction` covers the whole cross-section across it.
    fn face_area(&self, _direction: Direction) -> f64 {
        1.0
    }

    /// The spacing along `direction`, positive and finite since [`Cartesian::new`].
    fn cell_volume(&self, direction: Direction) -> f64 {
        let [length_normal, _, _] = direction.to_face_frame(self.spacing);
        length_normal
    }
}

#[cfg(test)]
mod tests {
    use super::{Cartesian, Coordinates};
    use crate::system::Direction;

    // Goal: Cartesian areas are exactly 1 and volumes exactly the spacing along the sweep, the
    // constants that make the update the 1D form. Method: spacings that differ per axis and are
    // not powers of two, so that a direction mixed up with another, or an area computed as
    // `Δy Δz`, gives other bits.
    #[test]
    fn cartesian_areas_and_volumes_are_constant() {
        let coordinates = Cartesian::new([0.1, 0.3, 0.7]);
        let expected = [
            (Direction::AlongX, 0.1_f64),
            (Direction::AlongY, 0.3_f64),
            (Direction::AlongZ, 0.7_f64),
        ];
        for (direction, length) in expected {
            let area = coordinates.face_area(direction);
            let volume = coordinates.cell_volume(direction);
            assert_eq!(area.to_bits(), 1.0_f64.to_bits(), "area along {direction:?}");
            assert_eq!(volume.to_bits(), length.to_bits(), "volume along {direction:?}");
        }
    }

    // Goal: a cell of zero length, which would divide the update by zero, is refused when the
    // coordinates are made.
    #[test]
    #[should_panic(expected = "a cell length must be positive")]
    fn zero_spacing_is_rejected() {
        let coordinates = Cartesian::new([0.1, 0.0, 0.7]);
        unreachable!("Cartesian::new must panic, not return {coordinates:?}");
    }

    // Goal: a NaN spacing is refused too: it fails the positivity comparison.
    #[test]
    #[should_panic(expected = "a cell length must be positive")]
    fn nan_spacing_is_rejected() {
        let coordinates = Cartesian::new([0.1, 0.3, f64::NAN]);
        unreachable!("Cartesian::new must panic, not return {coordinates:?}");
    }

    // Goal: an infinite spacing, which would make every update a no-op, is refused.
    #[test]
    #[should_panic(expected = "a cell length must be finite")]
    fn infinite_spacing_is_rejected() {
        let coordinates = Cartesian::new([f64::INFINITY, 0.3, 0.7]);
        unreachable!("Cartesian::new must panic, not return {coordinates:?}");
    }
}
