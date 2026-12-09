//! Reading the types that a function's signature writes, for `callbacks-last` in
//! [`super::rust_source`]: the type aliases that a file declares, by name, and what makes a
//! parameter a callback. `kernel-shape` reads its outputs' aliases by path instead, through
//! [`super::tokens::Aliases`].
//!
//! The rule reads one file at a time, so an alias declared in another file, or imported, is not
//! resolved. Every walk through wrappers and aliases is a loop with an upper bound, so an alias
//! that names itself, directly or through others, ends the walk.

use std::collections::BTreeMap;

use proc_macro2::Ident;
use syn::Type;
use syn::visit::{self, Visit};

/// The traits that make a parameter a callback, by the last segment of their path.
const CALLBACK_TRAITS: [&str; 3] = ["Fn", "FnMut", "FnOnce"];

/// The types that hold a callback for a parameter, by the last segment of their path: a
/// parameter of type `Option<fn()>` or `Arc<dyn Fn()>` is a callback.
const CALLBACK_WRAPPER_TYPES: [&str; 4] = ["Arc", "Box", "Option", "Rc"];

/// Upper bound on the wrappers (`&`, `(..)` and [`CALLBACK_WRAPPER_TYPES`]) peeled off a
/// parameter's type, and the type aliases read through, to find a callback, so the walk is
/// bounded.
const CALLBACK_WRAPPERS_MAX: u32 = 8;

/// True if `bounds` hold a callback trait: `Fn`, `FnMut` or `FnOnce`.
fn has_callback_bound<'a>(bounds: impl IntoIterator<Item = &'a syn::TypeParamBound>) -> bool {
    bounds.into_iter().any(|bound| {
        let syn::TypeParamBound::Trait(traits) = bound else {
            return false;
        };
        let last = traits.path.segments.last();
        last.is_some_and(|segment| CALLBACK_TRAITS.iter().any(|name| segment.ident == name))
    })
}

/// The names that a callback trait bounds in `generics`, a function's, an `impl` block's or a
/// trait's: its type parameters bounded inline, and any single-name type that its `where`
/// clause bounds, such as an `impl` block's parameter in a method's `where` clause.
pub(super) fn callback_generics(generics: &syn::Generics) -> Vec<Ident> {
    let mut found = Vec::new();
    for parameter in generics.type_params() {
        if has_callback_bound(&parameter.bounds) {
            found.push(parameter.ident.clone());
        }
    }
    let predicates = generics.where_clause.iter().flat_map(|clause| &clause.predicates);
    for predicate in predicates {
        if let syn::WherePredicate::Type(typed) = predicate
            && let Type::Path(bounded) = &typed.bounded_ty
            && let Some(ident) = bounded.path.get_ident()
            && has_callback_bound(&typed.bounds)
        {
            found.push(ident.clone());
        }
    }
    found
}

/// True if `written` is a callback: a function pointer, an `impl` or `dyn` callback trait, or a
/// generic parameter among `generics`, behind references, parentheses and
/// [`CALLBACK_WRAPPER_TYPES`], and through the file's type `aliases`, fewer than
/// [`CALLBACK_WRAPPERS_MAX`] wrappers and aliases in all: each takes one of its steps, and the
/// callback's own test the last.
pub(super) fn is_callback(
    written: &Type,
    generics: &[Ident],
    aliases: &BTreeMap<String, &Type>,
) -> bool {
    let mut current = written;
    for _ in 0..CALLBACK_WRAPPERS_MAX {
        if let Some(inner) = unwrapped(current) {
            current = inner;
        } else if is_callback_type(current, generics) {
            return true;
        } else if let Some(named) = aliased(current, aliases) {
            current = named;
        } else {
            return false;
        }
    }
    false
}

/// The type that `written` wraps, if it is a reference, a parenthesized type or one of
/// [`CALLBACK_WRAPPER_TYPES`] with a type argument.
fn unwrapped(written: &Type) -> Option<&Type> {
    if let Type::Reference(reference) = written {
        Some(&reference.elem)
    } else if let Type::Paren(inner) = written {
        Some(&inner.elem)
    } else if let Type::Path(path) = written {
        let last = path.path.segments.last();
        let segment = last.filter(|segment| {
            CALLBACK_WRAPPER_TYPES.iter().any(|wrapper| segment.ident == wrapper)
        })?;
        let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
            return None;
        };
        arguments.args.iter().find_map(|argument| {
            if let syn::GenericArgument::Type(inner) = argument { Some(inner) } else { None }
        })
    } else {
        None
    }
}

/// True if `written`, unwrapped, is a callback: a function pointer, an `impl` or `dyn` callback
/// trait, or one of the generic parameters `generics`.
fn is_callback_type(written: &Type, generics: &[Ident]) -> bool {
    if let Type::ImplTrait(implemented) = written {
        has_callback_bound(&implemented.bounds)
    } else if let Type::TraitObject(object) = written {
        has_callback_bound(&object.bounds)
    } else if let Type::Path(path) = written {
        path.path.get_ident().is_some_and(|ident| generics.contains(ident))
    } else {
        matches!(written, Type::FnPtr(_))
    }
}

/// The type that `named` stands for if it is one of the file's type `aliases`, named by one
/// path segment, generic arguments or not: `States` or `Row<5>`.
pub(super) fn aliased<'a>(named: &Type, aliases: &BTreeMap<String, &'a Type>) -> Option<&'a Type> {
    let Type::Path(path) = named else {
        return None;
    };
    let [segment] = path.path.segments.iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let is_plain = path.qself.is_none() && path.path.leading_colon.is_none();
    if !is_plain {
        return None;
    }
    aliases.get(&segment.ident.to_string()).copied()
}

/// The type aliases that `file` declares, at any depth outside function bodies, by name, each
/// with the type it stands for. A later alias of a name replaces an earlier one.
pub(super) fn file_aliases(file: &syn::File) -> BTreeMap<String, &Type> {
    let mut finder = AliasFinder::default();
    finder.visit_file(file);
    finder.aliases
}

/// Collects the type aliases of a file, at any depth outside function bodies, by name.
#[derive(Default)]
struct AliasFinder<'ast> {
    /// The aliases found, by name, each with the type it stands for.
    aliases: BTreeMap<String, &'ast Type>,
}

impl<'ast> Visit<'ast> for AliasFinder<'ast> {
    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        let name = node.ident.to_string();
        let _: Option<&Type> = self.aliases.insert(name, &node.ty);
        visit::visit_item_type(self, node);
    }

    fn visit_block(&mut self, _block: &'ast syn::Block) {
        // An alias inside a body is local to it; the rules read the types of signatures.
    }
}
