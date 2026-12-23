// expect: redundant_lifetimes
// A lifetime parameter bound to outlive `'static`, so it can only be `'static`.

/// Returns `text`.
pub fn same<'text>(text: &'text str) -> &'text str
where
    'text: 'static,
{
    text
}
