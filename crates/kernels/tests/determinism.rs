//! Determinism probe (ADR-0005): the kernels' results on fixed inputs, bit for bit.
//!
//! Every build of the kernels must give exactly these bits: cargo and Bazel, in the dev, release
//! and release-checked profiles. A failure means that two builds disagree on a result, so a
//! compiler flag, a crate feature or a dependency differs between them; find that difference
//! instead of updating a golden. The goldens were taken from `cargo test` in the dev profile.
//! A deliberate change to a kernel's results updates them, and its PR is `changes-results`.
//! The conservation assertion in `advection_matches_golden` is different: it compares two
//! totals from the same build, so its failure means that the updates changed the total, not
//! that two builds differ (the test's comment says what to do).
//!
//! Run the tests with `--nocapture` to print every result as hex bits.

use base::index::CellIndex;
use base::rows::RowPosition;
use kernels::coordinates::{Cartesian, CellPosition};
use kernels::math::sqrt;
use kernels::reduce::{sum_compensated, sum_fixed};
use kernels::update::{FaceFluxes, Sweep, update_row};

/// The cells of the probe, one row: 125 chunks of `sum_fixed`'s 8 lanes and a remainder of 3.
type Cells = [f64; 1003];

/// Golden bits of `sum_fixed` over [`inputs`].
const SUM_FIXED: u64 = 0x40E7_8207_A453_DED6;
/// Golden bits of `sum_compensated` over [`inputs`].
const SUM_COMPENSATED: u64 = 0x40E7_8207_A453_DED7;
/// Golden checksum of `sqrt` of each input's magnitude.
const SQRT: u64 = 0x4C6B_E7BF_C272_5635;
/// Golden checksum of the polynomial evaluated with `mul_add`.
const FUSED: u64 = 0x31D3_9C76_398C_D921;
/// Golden checksum of the same polynomial evaluated with a separate multiply and add.
const UNFUSED: u64 = 0x6CB0_E716_0F09_66A8;
/// Golden checksum of the state after [`STEPS`] steps of periodic upwind advection.
const ADVECTED: u64 = 0xE966_AEE3_C2DA_5EEB;
/// Golden bits of the advected state's compensated total.
const ADVECTED_TOTAL: u64 = 0x40E7_8207_A453_DED7;

/// Time steps of the advection probe.
const STEPS: u32 = 100;
/// The Courant number of the advection probe: inexact in binary, so every step rounds.
const COURANT: f64 = 0.3;

/// The fixed inputs: alternating signs and magnitudes from 0.17 to about 480, none exact.
fn inputs() -> Cells {
    let mut values = [0.0_f64; 1003];
    let mut index = 0.0_f64;
    let mut sign = 1.0_f64;
    for value in &mut values {
        *value = sign * (index + 0.5) / 3.0 + (index * index) / 7.0e3;
        index += 1.0;
        sign = -sign;
    }
    assert_eq!(index.to_bits(), 1003.0_f64.to_bits(), "every value was written");
    assert!(values.iter().all(|value| value.is_finite()), "the inputs must be finite");
    values
}

/// A checksum of the bits of `values`, with FNV-1a's offset basis and prime but over whole
/// 64-bit words, not bytes. Unequal checksums mean unequal bits; equal ones do not prove equal
/// bits. Known blind spot: bit k of the checksum depends only on bits 0 to k of the values, so
/// differences confined to the values' high bits (the sign and the top of the exponent) reach
/// only the checksum's high bits and cancel far more often than a collision would. The sign
/// bit is the extreme case: an even number of sign flips always leaves the checksum unchanged.
fn checksum(values: &[f64]) -> u64 {
    assert!(!values.is_empty(), "a checksum needs values");
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    for value in values {
        hash = (hash ^ value.to_bits()).wrapping_mul(0x0100_0000_01B3);
    }
    assert_ne!(hash, 0, "a zero checksum is indistinguishable from a missing golden");
    hash
}

/// A result's bits and the golden bits it must equal, named at the call site.
#[derive(Clone, Copy)]
struct Bits {
    /// The bits this build computed.
    computed: u64,
    /// The bits recorded in the golden constant.
    golden: u64,
}

/// Prints `name`'s computed bits as hex and asserts them against the golden.
fn check(name: &str, result: Bits) {
    let Bits { computed: bits, golden } = result;
    assert!(!name.is_empty(), "every result has a name");
    println!("{name} = {bits:#018x}");
    assert_eq!(bits, golden, "{name}: {bits:#018x}, golden {golden:#018x}: the build changed it");
}

/// Advects `state` with periodic upwind fluxes at unit velocity for [`STEPS`] steps, as one row
/// along x of unit spacing, so that each step's `Δt/Δx` is [`COURANT`] exactly.
fn advect(mut state: Cells) -> Cells {
    let coordinates = Cartesian::new([1.0; 3]);
    let row = RowPosition { along_y: CellIndex::new(0), along_z: CellIndex::new(0) };
    let sweep =
        Sweep { time_step: COURANT, cell_first: CellPosition { row, along_x: CellIndex::new(0) } };
    let mut flux = [0.0_f64; 1004];
    for _ in 0..STEPS {
        let (inflow, faces) = flux.split_first_mut().expect("the flux has faces");
        *inflow = *state.last().expect("the row has cells");
        for (face, &cell) in faces.iter_mut().zip(&state) {
            *face = cell;
        }
        update_row(&coordinates, sweep, FaceFluxes::along_row(&flux), &mut state);
    }
    assert!(state.iter().all(|value| value.is_finite()), "the advected state must be finite");
    state
}

// Goal: both reductions give the same bits in every build.
#[test]
fn reductions_match_goldens() {
    let values = inputs();
    check("sum_fixed", Bits { computed: sum_fixed(&values).to_bits(), golden: SUM_FIXED });
    check(
        "sum_compensated",
        Bits { computed: sum_compensated(&values).to_bits(), golden: SUM_COMPENSATED },
    );
}

// Goal: libm's square root, behind kernels::math, gives the same bits in every build.
#[test]
fn sqrt_matches_golden() {
    let mut roots = inputs();
    for root in &mut roots {
        *root = sqrt(root.abs());
    }
    check("sqrt", Bits { computed: checksum(&roots), golden: SQRT });
}

// Goal: an explicit mul_add is fused in every build, and a separate multiply and add never
// is: the two evaluations differ, and each gives the same bits in every build.
#[test]
fn mul_add_is_fused_only_where_written() {
    let mut fused = inputs();
    let mut unfused = inputs();
    for value in &mut fused {
        let scaled = *value / 300.0;
        *value = scaled.mul_add(scaled.mul_add(scaled.mul_add(0.1, -0.7), 1.3), -0.9);
    }
    for value in &mut unfused {
        let scaled = *value / 300.0;
        *value = ((scaled * 0.1 - 0.7) * scaled + 1.3) * scaled - 0.9;
    }
    assert_ne!(checksum(&fused), checksum(&unfused), "rounding must tell fused from unfused");
    check("fused", Bits { computed: checksum(&fused), golden: FUSED });
    check("unfused", Bits { computed: checksum(&unfused), golden: UNFUSED });
}

// Goal: a hundred conservative updates keep the inputs' compensated total bit for bit, and
// give the same state and the same total in every build. The flux differences telescope, so
// the total is conserved exactly in exact arithmetic and up to rounding in floating point;
// its bits equal the inputs' for these inputs, `COURANT` and `STEPS`, `update_row`'s
// operation order and `advect`'s flux construction. A mismatch is never fixed with a tolerance
// or by editing this assertion alone: find what changed the total.
#[test]
fn advection_matches_golden() {
    let state = advect(inputs());
    let advected_total_bits = sum_compensated(&state).to_bits();
    let inputs_total_bits = sum_compensated(&inputs()).to_bits();
    assert_eq!(
        advected_total_bits, inputs_total_bits,
        "advected_total: {advected_total_bits:#018x}, the inputs' total \
         {inputs_total_bits:#018x}: the updates changed the compensated total"
    );
    check("advected", Bits { computed: checksum(&state), golden: ADVECTED });
    check("advected_total", Bits { computed: advected_total_bits, golden: ADVECTED_TOTAL });
}
