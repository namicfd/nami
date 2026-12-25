//! What the lints ask the compiler's trait solver: normalizing a type, and resolving a method.
//!
//! The compiler's own entry points, `TyCtxt::try_normalize_erasing_regions` and
//! `Instance::try_resolve`, assume a program whose types stay within the recursion limit. On a type
//! nested deeper, normalizing emits the error E0275 and ends the compilation, or emits the lint
//! `recursion_depth_exceeding_limit`, and resolving finds no impl, as for a type that is still
//! too generic to name one. The search of `nami_recursion` instantiates functions with ever larger
//! types that the program itself never names, so it meets such types in a crate that compiles. The
//! functions here emit nothing, and tell a type nested too deep from one that is too generic.

use rustc_infer::infer::{DefineOpaqueTypes, InferCtxt, InferOk, TyCtxtInferExt};
use rustc_infer::traits::{Obligation, ObligationCause, ScrubbedTraitError};
use rustc_middle::traits::specialization_graph::{LeafDef, Node};
use rustc_middle::ty::{
    GenericArgsRef, Instance, ParamEnv, TraitRef, TyCtxt, TypeFoldable, TypeVisitableExt,
    TypingEnv, Unnormalized, set_aliases_to_non_rigid,
};
use rustc_span::DUMMY_SP;
use rustc_span::def_id::DefId;
use rustc_trait_selection::solve;
use rustc_trait_selection::traits::ObligationCtxt;

/// A value that does not normalize: it names an associated type that no impl or bound gives, or
/// normalizing it nests deeper than the compiler's recursion limit.
#[derive(Debug)]
pub struct Unnormalizable;

/// What a function resolves to.
pub enum Resolution<'tcx> {
    /// This instance.
    Known(Instance<'tcx>),
    /// Nothing yet: the arguments are too generic to name an impl.
    Generic,
    /// Not known: showing that the arguments implement the trait nests deeper than the compiler's
    /// recursion limit, and the headers of the trait's impls do not single out one impl.
    TooDeep,
}

/// `value` with its regions erased and every associated type and `impl Trait` in it replaced by
/// the type it stands for in `typing_env`, where one is known.
///
/// Type checking marks an `impl Trait` that it may not look through as rigid, and the solver leaves
/// a rigid type alone, also in an environment that reveals it. So the marks are cleared first.
pub fn normalize<'tcx, T>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    value: Unnormalized<'tcx, T>,
) -> Result<T, Unnormalizable>
where
    T: TypeFoldable<TyCtxt<'tcx>>,
{
    let erased = tcx.erase_and_anonymize_regions(value.skip_normalization());
    if !erased.has_aliases() {
        return Ok(erased);
    }
    let (infcx, param_env) = quiet_context(tcx, typing_env);
    let cause = ObligationCause::dummy();
    let unmarked = set_aliases_to_non_rigid(tcx, erased);
    let normalized = solve::deeply_normalize::<_, ScrubbedTraitError<'tcx>>(
        infcx.at(&cause, param_env),
        unmarked,
    )
    .map_err(|_| Unnormalizable)?;
    let resolved =
        tcx.erase_and_anonymize_regions(infcx.deeply_resolve_ignoring_regions(normalized));
    if resolved.has_infer() { Err(Unnormalizable) } else { Ok(resolved) }
}

/// What `declared`, a function or a method of a trait, resolves to for `args`, which are
/// normalized in `typing_env`.
pub fn resolve<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    declared: DefId,
    args: GenericArgsRef<'tcx>,
) -> Resolution<'tcx> {
    if let Some(of_trait) = tcx.trait_of_assoc(declared) {
        let bound = TraitRef::from_assoc(tcx, of_trait, args);
        if nests_too_deep(tcx, typing_env, bound) {
            return resolve_by_header(tcx, typing_env, declared, args)
                .map_or(Resolution::TooDeep, Resolution::Known);
        }
    }
    match Instance::try_resolve(tcx, typing_env, declared, args) {
        Ok(Some(instance)) => Resolution::Known(instance),
        Ok(None) | Err(_) => Resolution::Generic,
    }
}

/// An inference context for `typing_env` that reports an overflow to its caller alone.
fn quiet_context<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
) -> (InferCtxt<'tcx>, ParamEnv<'tcx>) {
    tcx.infer_ctxt()
        .ignoring_regions()
        .enable_next_solver_overflow_fcw(false)
        .build_with_typing_env(typing_env)
}

/// Whether deciding if `bound` holds nests deeper than the compiler's recursion limit. The solver
/// calls a bound ambiguous where an inference variable is open or where it overflowed, and a
/// bound of a lint has no inference variable.
fn nests_too_deep<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    bound: TraitRef<'tcx>,
) -> bool {
    assert!(!bound.has_infer(), "a bound without inference variables: {bound}");
    let (infcx, param_env) = quiet_context(tcx, typing_env);
    let obligations = ObligationCtxt::new(&infcx);
    obligations.register_obligation(Obligation::new(
        tcx,
        ObligationCause::dummy(),
        param_env,
        bound,
    ));
    obligations
        .evaluate_obligations_error_on_ambiguity()
        .into_iter()
        .any(|error| matches!(error, ScrubbedTraitError::Ambiguity))
}

/// The method that `declared`, a method of a trait, resolves to for `args`, read from the headers
/// of the trait's impls alone: that of the only impl whose header matches. Type checking proved
/// the bounds of the impl for the types that the program names, and a larger type of the search
/// is taken to meet them too. `None` if no impl or more than one matches, if whether one matches
/// depends on an associated type, or if a more specialized impl may take over.
fn resolve_by_header<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    declared: DefId,
    args: GenericArgsRef<'tcx>,
) -> Option<Instance<'tcx>> {
    let of_trait = tcx.trait_of_assoc(declared).expect("only a trait's method has impls");
    let bound = TraitRef::from_assoc(tcx, of_trait, args);
    let mut impls = Vec::new();
    tcx.for_each_relevant_impl(of_trait, bound.self_ty(), |candidate| impls.push(candidate));
    let (infcx, param_env) = quiet_context(tcx, typing_env);
    let cause = ObligationCause::dummy();
    let mut matching = None;
    for candidate in impls {
        let fresh = infcx.fresh_args_for_item(DUMMY_SP, candidate);
        let header = tcx.impl_trait_ref(candidate).instantiate(tcx, fresh).skip_normalization();
        let unified = infcx.at(&cause, param_env).eq(DefineOpaqueTypes::Yes, header, bound);
        let Ok(InferOk { obligations, .. }) = unified else {
            continue;
        };
        if matching.is_some() || !obligations.is_empty() {
            return None;
        }
        matching = Some((candidate, infcx.deeply_resolve_ignoring_regions(fresh)));
    }
    let (implementation, impl_args) = matching?;
    let ancestors = tcx.trait_def(of_trait).ancestors(tcx, implementation).ok()?;
    let leaf = ancestors.leaf_def(tcx, declared).filter(LeafDef::is_final)?;
    let resolved = match leaf.defining_node {
        Node::Trait(_) => args,
        Node::Impl(defining) if defining == implementation => {
            args.rebase_onto(tcx, of_trait, tcx.erase_and_anonymize_regions(impl_args))
        }
        Node::Impl(_) => return None,
    };
    (!resolved.has_infer()).then(|| Instance::new_raw(leaf.item.def_id, resolved))
}
