//! The reductions of a run: the outputs of kind `cast`, and of the kinds that its problem adds
//! (ADR-20261222-2149).
//!
//! [`AnyReduction`] composes the two statically. A run holds one per output of such a kind, so the
//! kind is chosen once for each variable of a block, and nothing in a loop over cells is
//! dispatched at run time (ADR-0037). A problem that adds no kind has [`NoOwn`].

use ndf::blocks::BlockNumber;
use ndf::index::VariableNumber;

use crate::cast::Cast;
use crate::config::KIND_CAST;
use crate::output::{FieldOutput, Fields, Request, Slot};

/// The kinds of output of a problem that adds none: no value of the type exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoOwn {}

/// One output of kind `cast` or of a kind in `Own`, the problem's own.
#[derive(Clone, Debug)]
pub enum AnyReduction<Own> {
    /// A cast.
    Cast(Cast),
    /// An output of one of the problem's kinds.
    Own(Own),
}

impl FieldOutput for NoOwn {
    /// Panics: the problem's schema declares the request's kind, and the problem hands over no
    /// type that writes it, which is a programmer error.
    fn init(request: Request<'_>) -> Result<(Self, Fields), String> {
        assert_ne!(request.kind.name(), KIND_CAST, "a cast is nami's own kind");
        panic!(
            "the problem's schema declares the output kind `{}`, so its `own_outputs` hands over \
             the type that writes it",
            request.kind.name()
        );
    }

    fn fill<Gather>(&mut self, _slot: Slot<'_>, _gather: &Gather) -> Result<(), String>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
    {
        match *self {}
    }
}

impl<Own: FieldOutput> FieldOutput for AnyReduction<Own> {
    /// Makes a cast, or the problem's output of any other kind.
    fn init(request: Request<'_>) -> Result<(Self, Fields), String> {
        let kind = request.kind.name();
        assert_eq!(request.reduction().declaration.name, kind, "the output is a reduction");
        assert!(!request.output.is_empty(), "an output has a name");
        if kind == KIND_CAST {
            Cast::init(request).map(|(cast, fields)| (Self::Cast(cast), fields))
        } else {
            Own::init(request).map(|(own, fields)| (Self::Own(own), fields))
        }
    }

    /// Has the output's kind fill the slot.
    fn fill<Gather>(&mut self, slot: Slot<'_>, gather: &Gather) -> Result<(), String>
    where
        Gather: Fn(BlockNumber, VariableNumber, &mut [f64]),
    {
        assert!(slot.values.count().value() > 0, "a variable has values to fill");
        match self {
            Self::Cast(cast) => cast.fill(slot, gather),
            Self::Own(own) => own.fill(slot, gather),
        }
    }
}
