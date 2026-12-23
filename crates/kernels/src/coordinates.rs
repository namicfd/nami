//! Coordinates: face areas, cell volumes and geometric source terms (ADR-0035, ADR-0037).
//!
//! The update in area/volume form is `ū_i ← ū_i − (Δt/V_i) Δ(A F)_i + Δt S_geom`, where
//! `Δ(A F)_i = A_{i+½} F_{i+½} − A_{i−½} F_{i−½}`, with one sweep per direction for the flux
//! terms (`crate::update`). That form is the default of [`Coordinates::flux_change`]. It uses
//! only the ratios of a cell's face areas to its volume, so a coordinate system gives areas and
//! volumes per unit of a cross-section across the sweep that is the same for every cell along
//! it: for a sweep along x, divided by `Δy Δz`. Neighbours along the sweep then see the same
//! area for the face they share, and the update stays conservative.
//!
//! Cartesian coordinates override `flux_change` and write the 1D form
//! `(Δt/Δx) (F_{i+½} − F_{i−½})` literally, per direction, as ADR-0042 (point 4) and
//! `docs/ARCHITECTURE.md` (§ 4(b), § 7.4) ask, so that a 1D problem embedded in 3D gives exactly
//! the bits of the 1D problem. With Cartesian's areas and volumes per unit cross-section, 1 and
//! `Δx`, the default form gives the same bits, since `1 × F` is exact. Only the physical
//! `A = Δy Δz` and `V = Δx Δy Δz` would round differently.
//!
//! The geometric source term `S_geom` is the coordinates' part of the source phase
//! (`docs/ARCHITECTURE.md`, § 4(c)): it acts on the conserved variables of an equation system,
//! so it is generic over the system. Cartesian coordinates have none.

use base::index::CellIndex;
use base::rows::RowPosition;

use crate::system::{Direction, EquationSystem};

/// The geometry of a block that the update reads: face areas, cell volumes and the geometric
/// source term.
///
/// Areas and volumes are given per unit of a cross-section across `direction` that does not
/// change along it (see the module doc), so only their ratios have a meaning. Both are positive
/// and finite.
pub trait Coordinates {
    /// The area of the face normal to `direction` on the low side of `cell`, per unit of the
    /// cross-section across `direction`.
    ///
    /// `cell` may lie one past the block's last cell along `direction`: that is the face at the
    /// block's high end.
    fn face_area(&self, direction: Direction, cell: CellPosition) -> f64;

    /// The volume of `cell`, per unit of the cross-section across `direction`.
    fn cell_volume(&self, direction: Direction, cell: CellPosition) -> f64;

    /// The change that the fluxes at the two faces of `cell` normal to `direction` make to its
    /// average over the time step, which the update subtracts:
    /// `(Δt/V_i) (A_{i+½} F_{i+½} − A_{i−½} F_{i−½})`, from [`Coordinates::face_area`] and
    /// [`Coordinates::cell_volume`].
    ///
    /// Called once per cell in the update's loop, so its checks are `debug_assert!` (ADR-0043),
    /// and are also folded without a branch into the flag it returns with the change,
    /// [`CheckedChange::checks_pass`], which the update asserts once per row in every build
    /// (ADR-20261215-1518). Coordinates whose update has a form of its own write it here:
    /// Cartesian's is `(Δt/Δxₐ) (F_{i+½} − F_{i−½})` (ADR-0042, point 4).
    fn flux_change(
        &self,
        direction: Direction,
        cell: CellPosition,
        fluxes: CellFluxes,
    ) -> CheckedChange {
        let area_low = self.face_area(direction, cell);
        let area_high = self.face_area(direction, cell.next(direction));
        let time_step_over_volume = fluxes.time_step / self.cell_volume(direction, cell);
        debug_assert!(area_low > 0.0, "a face area must be positive: {cell:?}");
        debug_assert!(area_low.is_finite(), "a face area must be finite: {cell:?}");
        debug_assert!(area_high > 0.0, "a face area must be positive: {cell:?}");
        debug_assert!(area_high.is_finite(), "a face area must be finite: {cell:?}");
        debug_assert!(time_step_over_volume > 0.0, "Δt/V must be positive: {cell:?}");
        debug_assert!(time_step_over_volume.is_finite(), "Δt/V must be finite: {cell:?}");
        change_by_areas([area_low, area_high], time_step_over_volume, fluxes)
    }

    /// The geometric source term `S_geom` of the system `E` in `cell`, for the state `primitive`
    /// there in the global frame: the rate that the update adds as `Δt S_geom`. `None` where the
    /// coordinates have no such term.
    ///
    /// The signature is provisional: only Cartesian coordinates implement it so far, and the
    /// cylindrical and spherical sources (M6, ADR-0035) will likely need the momentum components
    /// and the face fluxes as well.
    fn geometric_source<E: EquationSystem>(
        &self,
        cell: CellPosition,
        primitive: E::Primitive,
        parameters: &E::Parameters,
    ) -> Option<E::Conserved>;
}

/// The change that the fluxes make to one cell's average, and whether the coordinates' checks
/// held in that cell.
///
/// The flag is computed without a branch, so the update's loop over a row can still vectorise.
/// The update folds the flags of a row's cells with `&` and asserts the result once per row, in
/// every build (ADR-20261215-1518).
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
pub struct CheckedChange {
    /// The change that the update subtracts from the cell's average.
    pub change: f64,
    /// True when the coordinates' checks held in the cell. For the default
    /// [`Coordinates::flux_change`]: both face areas and Δt/V positive and finite; for
    /// Cartesian's: Δt/Δx positive and finite.
    pub checks_pass: bool,
}

/// True when every value of `values` is positive and finite: the flag of the checks of
/// [`Coordinates::flux_change`]. It uses `&` on `bool`s, not `&&`, so it has no branch
/// (ADR-20261215-1518). NaN fails both checks.
fn all_positive_and_finite<const N: usize>(values: [f64; N]) -> bool {
    const { assert!(N > 0, "the flag checks at least one value") };
    let mut checks_pass = true;
    for value in values {
        checks_pass &= (value > 0.0) & value.is_finite();
    }
    checks_pass
}

/// The change of the default [`Coordinates::flux_change`], from the areas of the cell's low and
/// high faces, `[A_{i−½}, A_{i+½}]`, and Δt/V, with the flag of its checks: that each of the
/// three is positive and finite.
///
/// It has no `debug_assert!` on those values, so that a test can see the flag false;
/// `flux_change` asserts them first, per cell, in checked builds (ADR-20261215-1518).
fn change_by_areas(
    [area_low, area_high]: [f64; 2],
    time_step_over_volume: f64,
    fluxes: CellFluxes,
) -> CheckedChange {
    debug_assert!(fluxes.flux_low.is_finite(), "the update asserts the fluxes finite first");
    debug_assert!(fluxes.flux_high.is_finite(), "the update asserts the fluxes finite first");
    let change =
        time_step_over_volume * (area_high * fluxes.flux_high - area_low * fluxes.flux_low);
    // #[gamma::skip(collection.reverse_array, reason = "every value is checked, in any order")]
    let checks_pass = all_positive_and_finite([area_low, area_high, time_step_over_volume]);
    CheckedChange { change, checks_pass }
}

/// The change of Cartesian's [`Coordinates::flux_change`], `(Δt/Δxₐ) (F_{i+½} − F_{i−½})`, from
/// Δt/Δxₐ, with the flag of its check: that Δt/Δxₐ is positive and finite.
///
/// It has no `debug_assert!` on Δt/Δxₐ, so that a test can see the flag false; `flux_change`
/// asserts it first, per cell, in checked builds (ADR-20261215-1518).
fn change_by_length(time_step_over_length: f64, fluxes: CellFluxes) -> CheckedChange {
    debug_assert!(fluxes.flux_low.is_finite(), "the update asserts the fluxes finite first");
    debug_assert!(fluxes.flux_high.is_finite(), "the update asserts the fluxes finite first");
    let change = time_step_over_length * (fluxes.flux_high - fluxes.flux_low);
    CheckedChange { change, checks_pass: all_positive_and_finite([time_step_over_length]) }
}

/// The fluxes at a cell's two faces normal to a sweep, and the time step they act over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellFluxes {
    /// The flux at the face on the side of lower i, j or k.
    pub flux_low: f64,
    /// The flux at the face on the side of higher i, j or k.
    pub flux_high: f64,
    /// The time step `Δt`: positive and finite.
    pub time_step: f64,
}

/// The position of a cell in a block, ghost cells included (`base::rows`): its row, and its
/// place along the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPosition {
    /// The row: the position along y (j) and along z (k).
    pub row: RowPosition,
    /// The position along x (i), within the row.
    pub along_x: CellIndex,
}

impl CellPosition {
    /// The position of the next cell along `direction`: the cell whose low face is this cell's
    /// high face.
    #[must_use]
    pub fn next(self, direction: Direction) -> Self {
        let step = |position: CellIndex| {
            debug_assert!(position.value() < u32::MAX, "the next position fits in u32 (ADR-0002)");
            CellIndex::new(position.value() + 1)
        };
        match direction {
            Direction::AlongX => Self { along_x: step(self.along_x), ..self },
            Direction::AlongY => {
                let row = RowPosition { along_y: step(self.row.along_y), ..self.row };
                Self { row, ..self }
            }
            Direction::AlongZ => {
                let row = RowPosition { along_z: step(self.row.along_z), ..self.row };
                Self { row, ..self }
            }
        }
    }
}

/// Cartesian coordinates on a uniform block: areas of exactly 1, volumes of exactly the spacing,
/// and no geometric source term.
///
/// Its flux change is written per direction as `(Δt/Δxₐ) (F_{i+½} − F_{i−½})`, the 1D form, as
/// ADR-0042 (point 4) and `docs/ARCHITECTURE.md` (§ 4(b), § 7.4) ask, not as areas over a
/// volume. Its areas and volumes are those that give the same form: 1, and the spacing.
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
    fn face_area(&self, _direction: Direction, _cell: CellPosition) -> f64 {
        1.0
    }

    /// The spacing along `direction`, positive and finite since [`Cartesian::new`].
    fn cell_volume(&self, direction: Direction, _cell: CellPosition) -> f64 {
        let [length_normal, _, _] = direction.to_face_frame(self.spacing);
        length_normal
    }

    /// `(Δt/Δxₐ) (F_{i+½} − F_{i−½})`, with `Δxₐ` the spacing along `direction`.
    fn flux_change(
        &self,
        direction: Direction,
        _cell: CellPosition,
        fluxes: CellFluxes,
    ) -> CheckedChange {
        let [length_normal, _, _] = direction.to_face_frame(self.spacing);
        let time_step_over_length = fluxes.time_step / length_normal;
        debug_assert!(time_step_over_length > 0.0, "Δt/Δx must be positive: {direction:?}");
        debug_assert!(time_step_over_length.is_finite(), "Δt/Δx must be finite: {direction:?}");
        change_by_length(time_step_over_length, fluxes)
    }

    /// None: Cartesian coordinates add no geometric source term.
    fn geometric_source<E: EquationSystem>(
        &self,
        _cell: CellPosition,
        _primitive: E::Primitive,
        _parameters: &E::Parameters,
    ) -> Option<E::Conserved> {
        None
    }
}

#[cfg(test)]
mod tests {
    use base::index::CellIndex;
    use base::rows::RowPosition;

    use super::{
        Cartesian, CellFluxes, CellPosition, Coordinates, all_positive_and_finite, change_by_areas,
        change_by_length,
    };
    use crate::advection::{Advection, AdvectionParameters, Scalar};
    use crate::system::{Direction, EquationSystem};

    fn position([along_x, along_y, along_z]: [u32; 3]) -> CellPosition {
        let row =
            RowPosition { along_y: CellIndex::new(along_y), along_z: CellIndex::new(along_z) };
        CellPosition { row, along_x: CellIndex::new(along_x) }
    }

    // Goal: Cartesian areas are exactly 1 and volumes exactly the spacing along the sweep, in
    // every cell: per unit cross-section, the constants of a uniform block, with which the
    // default `flux_change` gives the same bits as Cartesian's 1D form. Method:
    // spacings that differ per axis and are not powers of two, so that a direction mixed up
    // with another, or an area computed as `Δy Δz`, gives other bits; and cells spread over the
    // block.
    #[test]
    fn cartesian_areas_and_volumes_are_constant() {
        let coordinates = Cartesian::new([0.1, 0.3, 0.7]);
        let expected = [
            (Direction::AlongX, 0.1_f64),
            (Direction::AlongY, 0.3_f64),
            (Direction::AlongZ, 0.7_f64),
        ];
        let cells =
            [position([0, 0, 0]), position([5, 1, 0]), position([2, 7, 3]), position([9, 9, 9])];
        for (direction, length) in expected {
            for cell in cells {
                let area = coordinates.face_area(direction, cell);
                let volume = coordinates.cell_volume(direction, cell);
                assert_eq!(area.to_bits(), 1.0_f64.to_bits(), "area along {direction:?}");
                assert_eq!(volume.to_bits(), length.to_bits(), "volume along {direction:?}");
            }
        }
    }

    /// Coordinates that keep the default `flux_change`, with Cartesian's areas and volumes.
    struct DefaultForm(Cartesian);

    impl Coordinates for DefaultForm {
        fn face_area(&self, direction: Direction, cell: CellPosition) -> f64 {
            self.0.face_area(direction, cell)
        }

        fn cell_volume(&self, direction: Direction, cell: CellPosition) -> f64 {
            self.0.cell_volume(direction, cell)
        }

        fn geometric_source<E: EquationSystem>(
            &self,
            cell: CellPosition,
            primitive: E::Primitive,
            parameters: &E::Parameters,
        ) -> Option<E::Conserved> {
            self.0.geometric_source::<E>(cell, primitive, parameters)
        }
    }

    // Goal: the flag that the update asserts once per row in every build (ADR-20261215-1518) is
    // false for each value that the `debug_assert!`s of `flux_change` reject: zero, negative,
    // NaN and infinite, in each place of the values checked. It comes from
    // `all_positive_and_finite`, which `flux_change` calls after its `debug_assert!`s, since
    // those fire first in a checked build.
    #[test]
    fn the_flag_is_false_for_each_failed_check() {
        let wrong = [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0];
        for value in wrong {
            assert!(!all_positive_and_finite([value]), "one value: {value}");
            let places = [[value, 0.5, 2.0], [1.0, value, 2.0], [1.0, 0.5, value]];
            for values in places {
                assert!(!all_positive_and_finite(values), "{value} in {values:?}");
            }
        }
    }

    // Goal: the positive space of the flag. Positive finite values give true, the extremes
    // included, and so do both `flux_change`s on good values, which return the change of the
    // 1D form bit for bit: Cartesian's own and the default.
    #[test]
    fn the_flag_is_true_for_good_values() {
        assert!(all_positive_and_finite([f64::MIN_POSITIVE, 1.0, f64::MAX]), "the extremes");
        assert!(all_positive_and_finite([5.0e-324]), "the smallest subnormal");
        let cartesian = Cartesian::new([0.1, 0.3, 0.7]);
        let fluxes = CellFluxes { flux_low: 0.25, flux_high: 1.5, time_step: 0.05 };
        let expected = (0.05_f64 / 0.3) * (1.5 - 0.25);
        let cell = position([2, 3, 4]);
        let own = cartesian.flux_change(Direction::AlongY, cell, fluxes);
        let default = DefaultForm(cartesian).flux_change(Direction::AlongY, cell, fluxes);
        for (change, form) in [(own, "Cartesian's"), (default, "the default")] {
            assert!(change.checks_pass, "{form} flag on good values");
            assert_eq!(change.change.to_bits(), expected.to_bits(), "{form} change");
        }
    }

    // Goal: the flags that both `flux_change`s return are false for a bad value in each place
    // that they check, and true with the expected change otherwise: the default's two face
    // areas and Δt/V, and Cartesian's Δt/Δx. They come from `change_by_areas` and
    // `change_by_length`, which each `flux_change` calls after its `debug_assert!`s, since
    // those fire first in a checked build. A flag that leaves out a value, or is always true,
    // fails here.
    #[test]
    fn each_checked_value_reaches_the_flag() {
        let fluxes = CellFluxes { flux_low: 0.25, flux_high: 1.5, time_step: 0.05 };
        let wrong = [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
        for value in wrong {
            let cases = [([value, 2.0], 0.5), ([1.0, value], 0.5), ([1.0, 2.0], value)];
            for (areas, time_step_over_volume) in cases {
                let change = change_by_areas(areas, time_step_over_volume, fluxes);
                let case = format!("areas {areas:?}, Δt/V {time_step_over_volume}");
                assert!(!change.checks_pass, "the default's flag must be false: {case}");
            }
            let change = change_by_length(value, fluxes);
            assert!(!change.checks_pass, "Cartesian's flag must be false: Δt/Δx {value}");
        }
        let areas = change_by_areas([1.0, 2.0], 0.5, fluxes);
        assert!(areas.checks_pass, "the default's flag on good values");
        let expected_areas = 0.5_f64 * (2.0 * 1.5 - 1.0 * 0.25);
        assert_eq!(areas.change.to_bits(), expected_areas.to_bits(), "the default's change");
        let length = change_by_length(0.5, fluxes);
        assert!(length.checks_pass, "Cartesian's flag on good values");
        let expected_length = 0.5_f64 * (1.5 - 0.25);
        assert_eq!(length.change.to_bits(), expected_length.to_bits(), "Cartesian's change");
    }

    // Goal: Cartesian coordinates add no geometric source term.
    #[test]
    fn cartesian_has_no_geometric_source() {
        let coordinates = Cartesian::new([0.1, 0.3, 0.7]);
        let parameters = AdvectionParameters { velocity: [1.0, 0.0, 0.0] };
        let source = coordinates.geometric_source::<Advection>(
            position([1, 2, 3]),
            Scalar { value: 2.5 },
            &parameters,
        );
        assert!(source.is_none(), "Cartesian has no geometric source: {source:?}");
    }

    // Goal: `next` steps one cell along the asked direction and leaves the other positions.
    #[test]
    fn positions_step_along_their_direction() {
        let cell = position([4, 5, 6]);
        assert_eq!(cell.next(Direction::AlongX), position([5, 5, 6]));
        assert_eq!(cell.next(Direction::AlongY), position([4, 6, 6]));
        assert_eq!(cell.next(Direction::AlongZ), position([4, 5, 7]));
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
