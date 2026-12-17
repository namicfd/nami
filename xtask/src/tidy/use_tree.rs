//! The names that a `use` tree brings in, for the readers of type aliases in
//! [`super::tokens`] and `callbacks-last-imported` in [`super::naming`].

/// Each name that the `use` tree `tree` brings in, by name or rename, or `None` for a glob,
/// with the path that it names as written: of the item, or of the module for a glob.
pub(super) fn use_names(tree: &syn::UseTree) -> Vec<(Option<String>, Vec<String>)> {
    let mut found = Vec::new();
    let mut pending = vec![(Vec::new(), tree)];
    // Each tree pushed is a part of the item's tree, which has fewer parts than tokens.
    for _ in 0..super::tokens::TOKEN_GROUPS_MAX {
        let Some((prefix, part)) = pending.pop() else {
            break;
        };
        let (local, target) = match part {
            syn::UseTree::Path(step) => {
                let inner = [prefix, vec![step.ident.to_string()]].concat();
                pending.push((inner, &*step.tree));
                continue;
            }
            syn::UseTree::Group(group) => {
                pending.extend(group.items.iter().map(|item| (prefix.clone(), item)));
                continue;
            }
            syn::UseTree::Name(name) if name.ident == "self" => (prefix.last().cloned(), prefix),
            syn::UseTree::Name(name) => {
                let named = name.ident.to_string();
                (Some(named.clone()), [prefix, vec![named]].concat())
            }
            syn::UseTree::Rename(renamed) => {
                let target = [prefix, vec![renamed.ident.to_string()]].concat();
                (Some(renamed.rename.to_string()), target)
            }
            syn::UseTree::Glob(_) => (None, prefix),
        };
        found.push((local, target));
    }
    assert!(pending.is_empty(), "every part of a `use` item is read");
    found
}
