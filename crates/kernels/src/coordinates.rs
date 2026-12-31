//! Coordinates: face areas and cell volumes (ADR-0035, ADR-0037).
//!
//! The update in area/volume form is `ū_i ← ū_i − (Δt/V_i) Δ(A F)_i`, where
//! `Δ(A F)_i = A_{i+½} F_{i+½} − A_{i−½} F_{i−½}`, with one sweep per direction
//! (`crate::update`). That form is the default of [`Coordinates::flux_change`]. It uses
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
//! Nothing here gives a geometric source term, which curvilinear coordinates need and Cartesian
//! ones do not: M6 designs its interface (ADR-20261225-0807, point 8).

use base::index::CellIndex;
use base::rows::RowPosition;

use crate::system::Direction;

/// The geometry of a block that the update reads: face areas and cell volumes.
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

    /// The change that a source term (`crate::source`) makes to the average of `cell` over the time
    /// step, which the update adds: `(Δt/V_i) S`, with S in units of the flux difference
    /// `A_{i+½} F_{i+½} − A_{i−½} F_{i−½}` that [`Coordinates::flux_change`] multiplies by the
    /// same factor.
    ///
    /// Both forms of `flux_change` have the factor `Δt/V_i`, since Cartesian's volume is `Δxₐ`, so
    /// a source that equals a cell's flux difference changes the cell by the same bits as those
    /// fluxes do in Cartesian coordinates. Coordinates that write their flux change with another
    /// factor write this one with it too.
    ///
    /// Its checks are as `flux_change`'s: `debug_assert!` per cell, and folded into
    /// [`CheckedChange::checks_pass`], which the update asserts once per row in every build
    /// (ADR-20261215-1518).
    fn source_change(
        &self,
        direction: Direction,
        cell: CellPosition,
        source: CellSource,
    ) -> CheckedChange {
        let time_step_over_volume = source.time_step / self.cell_volume(direction, cell);
        debug_assert!(time_step_over_volume > 0.0, "Δt/V must be positive: {cell:?}");
        debug_assert!(time_step_over_volume.is_finite(), "Δt/V must be finite: {cell:?}");
        change_by_volume(time_step_over_volume, source)
    }
}

/// The change that the fluxes or a source make to one cell's average, and whether the coordinates'
/// checks held in that cell.
///
/// The flag is computed without a branch, so the update's loop over a row can still vectorise.
/// The update folds the flags of a row's cells with `&` and asserts the result once per row, in
/// every build (ADR-20261215-1518).
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "the flag must be asserted for the row (ADR-20261215-1518)"]
pub struct CheckedChange {
    /// The change to the cell's average: the update subtracts that of the fluxes and adds that of
    /// a source.
    pub change: f64,
    /// True when the coordinates' checks held in the cell. For the default
    /// [`Coordinates::flux_change`]: both face areas and Δt/V positive and finite; for
    /// Cartesian's: Δt/Δx positive and finite; for [`Coordinates::source_change`]: Δt/V positive
    /// and finite.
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

/// The change of the default [`Coordinates::source_change`], `(Δt/V) S`, from Δt/V, with the flag
/// of its check: that Δt/V is positive and finite.
///
/// It has no `debug_assert!` on Δt/V, so that a test can see the flag false; `source_change`
/// asserts it first, per cell, in checked builds (ADR-20261215-1518).
fn change_by_volume(time_step_over_volume: f64, source: CellSource) -> CheckedChange {
    debug_assert!(source.source.is_finite(), "the update asserts the source finite first");
    debug_assert!(source.time_step.is_finite(), "the update asserts the time step finite first");
    let change = time_step_over_volume * source.source;
    CheckedChange { change, checks_pass: all_positive_and_finite([time_step_over_volume]) }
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

/// The source of one variable in a cell, and the time step it acts over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSource {
    /// The source S in units of a flux difference, with the sign of the right-hand side.
    pub source: f64,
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

/// Cartesian coordinates on a uniform block: areas of exactly 1 and volumes of exactly the
/// spacing.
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
}

#[cfg(test)]
mod tests {
    use base::index::CellIndex;
    use base::rows::RowPosition;

    use super::{
        Cartesian, CellFluxes, CellPosition, CellSource, Coordinates, all_positive_and_finite,
        change_by_areas, change_by_length, change_by_volume,
    };
    use crate::system::Direction;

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
    }

    // Goal: a source changes a cell by `(Δt/V) S`, with the volume along the sweep. In Cartesian
    // coordinates that has the bits of the change of fluxes whose difference is S, so that a source
    // that equals the flux difference balances it exactly. Method: Δt/V = 0.25, 0.5 and 2 with
    // S = 3, by hand; then inexact spacings, where Δt S / Δx and S / (Δx/Δt) round differently
    // from (Δt/Δx) S for some direction, which the test asserts.
    #[test]
    fn a_source_changes_a_cell_by_the_factor_of_the_flux_difference() {
        let cell = position([5, 1, 0]);
        let exact = Cartesian::new([2.0, 1.0, 0.25]);
        let source = CellSource { source: 3.0, time_step: 0.5 };
        for (direction, expected) in Direction::ALL.into_iter().zip([0.75_f64, 1.5, 6.0]) {
            let found = exact.source_change(direction, cell, source);
            assert_eq!(found.change.to_bits(), expected.to_bits(), "(Δt/Δx) S, {direction:?}");
            assert!(found.checks_pass, "Δt/Δx is positive and finite, {direction:?}");
        }
        let spacing = [0.1, 0.3, 0.7];
        let inexact = Cartesian::new(spacing);
        let (difference, time_step) = (0.37, 0.045);
        let mut others_differ = [false; 2];
        for (direction, length) in Direction::ALL.into_iter().zip(spacing) {
            let balancing = CellSource { source: difference, time_step };
            let fluxes = CellFluxes { flux_low: 0.0, flux_high: difference, time_step };
            let by_source = inexact.source_change(direction, cell, balancing);
            let by_fluxes = inexact.flux_change(direction, cell, fluxes);
            assert_eq!(by_source.change.to_bits(), by_fluxes.change.to_bits(), "{direction:?}");
            let others: [f64; 2] =
                [time_step * difference / length, difference / (length / time_step)];
            for (differs, other) in others_differ.iter_mut().zip(others) {
                *differs |= other.to_bits() != by_source.change.to_bits();
            }
        }
        assert_eq!(others_differ, [true; 2], "the data tell the orders of operations apart");
    }

    // Goal: the flag of a source's change is false for a factor Δt/V that is zero, negative, NaN or
    // infinite, and true for a positive finite one. It comes from `change_by_volume`, which
    // `source_change` calls after its `debug_assert!`s.
    #[test]
    fn the_source_change_flag_checks_the_factor() {
        let source = CellSource { source: 3.0, time_step: 0.5 };
        for wrong in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(!change_by_volume(wrong, source).checks_pass, "Δt/V = {wrong}");
        }
        let right = change_by_volume(0.5, source);
        assert!(right.checks_pass, "Δt/V = 0.5");
        assert_eq!(right.change.to_bits(), 1.5_f64.to_bits(), "0.5 × 3");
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

    /// Coordinates that implement only what the trait asks for: the face on the low side of a cell
    /// at position p along the sweep has area p + 1, and a cell has volume 2, 4 or 8 for a sweep
    /// along x, y or z.
    struct AreasAndVolumes;

    impl Coordinates for AreasAndVolumes {
        fn face_area(&self, direction: Direction, cell: CellPosition) -> f64 {
            let positions = [cell.along_x, cell.row.along_y, cell.row.along_z];
            let [along_normal, _, _] = direction.to_face_frame(positions);
            f64::from(along_normal.value()) + 1.0
        }

        fn cell_volume(&self, direction: Direction, _cell: CellPosition) -> f64 {
            let [volume, _, _] = direction.to_face_frame([2.0, 4.0, 8.0]);
            volume
        }
    }

    // Goal: face areas and cell volumes are all that coordinates have to give: the default
    // `flux_change` and `source_change` follow from them. Method: the cell at (1, 2, 3), whose
    // areas differ from face to face and from axis to axis, with fluxes 1 and 5, a source of 3 and
    // Δt = ½, by hand. All values are small integers over powers of two, so they are exact:
    // - x: areas 2 and 3, Δt/V = ¼: ¼ (3 · 5 − 2 · 1) = 3.25, and ¼ · 3 = 0.75;
    // - y: areas 3 and 4, Δt/V = ⅛: ⅛ (4 · 5 − 3 · 1) = 2.125, and ⅛ · 3 = 0.375;
    // - z: areas 4 and 5, Δt/V = 1/16: (5 · 5 − 4 · 1)/16 = 1.3125, and 3/16 = 0.1875.
    #[test]
    fn coordinates_need_only_areas_and_volumes() {
        let cell = position([1, 2, 3]);
        let fluxes = CellFluxes { flux_low: 1.0, flux_high: 5.0, time_step: 0.5 };
        let source = CellSource { source: 3.0, time_step: 0.5 };
        let expected = [(3.25_f64, 0.75_f64), (2.125, 0.375), (1.3125, 0.1875)];
        for (direction, (by_fluxes, by_source)) in Direction::ALL.into_iter().zip(expected) {
            let from_fluxes = AreasAndVolumes.flux_change(direction, cell, fluxes);
            assert_eq!(from_fluxes.change.to_bits(), by_fluxes.to_bits(), "fluxes, {direction:?}");
            assert!(from_fluxes.checks_pass, "the areas and Δt/V are good, {direction:?}");
            let from_source = AreasAndVolumes.source_change(direction, cell, source);
            assert_eq!(from_source.change.to_bits(), by_source.to_bits(), "source, {direction:?}");
            assert!(from_source.checks_pass, "Δt/V is good, {direction:?}");
        }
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
