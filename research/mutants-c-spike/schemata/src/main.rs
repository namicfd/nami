//! Throwaway spike: rewrite one Rust source file into a mutant schema.
//!
//! Input: the source file and a TSV of cargo-mutants' mutants for it
//! (`id \t genre \t line \t col(1-based) \t replacement`). Every mutant whose span this tool
//! recognises is compiled in behind `crate::__spike::m(id)` / `crate::__spike::sel(&[ids])`;
//! the others are reported as skipped and must run the old way.
use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::Span;
use quote::{ToTokens, quote};
use syn::spanned::Spanned;
use syn::visit_mut::{self, VisitMut};

#[derive(Clone)]
struct Mutant {
    id: u32,
    replacement: String,
}

type Key = (String, usize, usize);

struct Rewriter {
    by_key: BTreeMap<Key, Vec<Mutant>>,
    placed: BTreeSet<u32>,
    skipped: BTreeMap<u32, String>,
    in_const: usize,
}

fn key(genre: &str, span: Span) -> Key {
    let start = span.start();
    (genre.to_string(), start.line, start.column + 1)
}

impl Rewriter {
    fn take(&mut self, genre: &str, span: Span) -> Vec<Mutant> {
        self.by_key.remove(&key(genre, span)).unwrap_or_default()
    }

    fn skip(&mut self, ms: &[Mutant], why: &str) {
        for m in ms {
            self.skipped.insert(m.id, why.to_string());
        }
    }

    fn fn_key(&mut self, block: &syn::Block) -> Vec<Mutant> {
        match block.stmts.first() {
            Some(first) => self.take("FnValue", first.span()),
            None => Vec::new(),
        }
    }

    fn fn_body(&mut self, block: &mut syn::Block, ms: Vec<Mutant>) {
        if ms.is_empty() {
            return;
        }
        if self.in_const > 0 {
            self.skip(&ms, "const");
            return;
        }
        let mut guards = Vec::new();
        for m in &ms {
            let Ok(repl) = syn::parse_str::<syn::Expr>(&m.replacement) else {
                self.skip(std::slice::from_ref(m), "parse");
                continue;
            };
            let id = m.id;
            guards.push(syn::parse_quote! {
                if crate::__spike::m(#id) { return #repl; }
            });
            self.placed.insert(id);
        }
        let mut stmts: Vec<syn::Stmt> = guards;
        stmts.append(&mut block.stmts);
        block.stmts = stmts;
    }
}

fn contains_let(e: &syn::Expr) -> bool {
    e.to_token_stream().into_iter().any(|t| t.to_string() == "let")
}

impl VisitMut for Rewriter {
    fn visit_item_const_mut(&mut self, i: &mut syn::ItemConst) {
        self.in_const += 1;
        visit_mut::visit_item_const_mut(self, i);
        self.in_const -= 1;
    }

    fn visit_item_static_mut(&mut self, i: &mut syn::ItemStatic) {
        self.in_const += 1;
        visit_mut::visit_item_static_mut(self, i);
        self.in_const -= 1;
    }

    fn visit_item_fn_mut(&mut self, i: &mut syn::ItemFn) {
        let c = i.sig.constness.is_some();
        self.in_const += usize::from(c);
        let ms = self.fn_key(&i.block);
        visit_mut::visit_item_fn_mut(self, i);
        self.fn_body(&mut i.block, ms);
        self.in_const -= usize::from(c);
    }

    fn visit_impl_item_fn_mut(&mut self, i: &mut syn::ImplItemFn) {
        let c = i.sig.constness.is_some();
        self.in_const += usize::from(c);
        let ms = self.fn_key(&i.block);
        visit_mut::visit_impl_item_fn_mut(self, i);
        self.fn_body(&mut i.block, ms);
        self.in_const -= usize::from(c);
    }

    fn visit_trait_item_fn_mut(&mut self, i: &mut syn::TraitItemFn) {
        let ms = match &i.default {
            Some(b) => self.fn_key(b),
            None => Vec::new(),
        };
        visit_mut::visit_trait_item_fn_mut(self, i);
        if let Some(b) = &mut i.default {
            self.fn_body(b, ms);
        }
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        let gms = match &arm.guard {
            Some((_, g)) => self.take("MatchArmGuard", g.span()),
            None => Vec::new(),
        };
        let ams = self.take("MatchArm", arm.span());
        visit_mut::visit_arm_mut(self, arm);
        if let Some((_, g)) = &mut arm.guard {
            let ms = gms;
            if !ms.is_empty() {
                if self.in_const > 0 || contains_let(g) {
                    self.skip(&ms, "const-or-let");
                } else {
                    let ids: Vec<u32> = ms.iter().map(|m| m.id).collect();
                    let arms = ms.iter().map(|m| {
                        let id = m.id;
                        let r: syn::Expr = syn::parse_str(&m.replacement).expect("guard repl");
                        quote! { #id => #r, }
                    });
                    let orig = g.clone();
                    **g = syn::parse_quote! {
                        (match crate::__spike::sel(&[#(#ids),*]) { #(#arms)* _ => (#orig) })
                    };
                    self.placed.extend(ids);
                }
            }
        }
        let ms = ams;
        if ms.is_empty() {
            return;
        }
        if self.in_const > 0 || ms.len() != 1 {
            self.skip(&ms, "const-or-multi");
            return;
        }
        let id = ms[0].id;
        let new_guard: syn::Expr = match &arm.guard {
            Some((_, g)) if contains_let(g) => {
                self.skip(&ms, "let-guard");
                return;
            }
            Some((_, g)) => syn::parse_quote! { !crate::__spike::m(#id) && (#g) },
            None => syn::parse_quote! { !crate::__spike::m(#id) },
        };
        arm.guard = Some((Default::default(), Box::new(new_guard)));
        self.placed.insert(id);
    }

    fn visit_expr_mut(&mut self, e: &mut syn::Expr) {
        visit_mut::visit_expr_mut(self, e);
        match e {
            syn::Expr::Binary(b) => {
                let ms = self.take("BinaryOperator", b.op.span());
                if ms.is_empty() {
                    return;
                }
                if self.in_const > 0 || contains_let(&b.left) || contains_let(&b.right) {
                    self.skip(&ms, "const-or-let");
                    return;
                }
                let (l, r, op) = (&b.left, &b.right, &b.op);
                let ids: Vec<u32> = ms.iter().map(|m| m.id).collect();
                let mut arms = Vec::new();
                for m in &ms {
                    let Ok(newop) = syn::parse_str::<syn::BinOp>(&m.replacement) else {
                        self.skip(std::slice::from_ref(m), "op-parse");
                        continue;
                    };
                    let id = m.id;
                    arms.push(quote! { #id => { (#l) #newop (#r) } });
                    self.placed.insert(id);
                }
                *e = syn::parse_quote! {
                    match crate::__spike::sel(&[#(#ids),*]) { #(#arms)* _ => { (#l) #op (#r) } }
                };
            }
            syn::Expr::Unary(u) => {
                let ms = self.take("UnaryOperator", u.op.span());
                if ms.is_empty() {
                    return;
                }
                if self.in_const > 0 || ms.len() != 1 || !ms[0].replacement.is_empty() {
                    self.skip(&ms, "const-or-shape");
                    return;
                }
                let id = ms[0].id;
                let (inner, op) = (&u.expr, &u.op);
                *e = syn::parse_quote! {
                    match crate::__spike::sel(&[#id]) { #id => (#inner), _ => #op (#inner) }
                };
                self.placed.insert(id);
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[1]).expect("read source");
    let tsv = std::fs::read_to_string(&args[2]).expect("read tsv");
    let mut by_key: BTreeMap<Key, Vec<Mutant>> = BTreeMap::new();
    let mut all = BTreeSet::new();
    for line in tsv.lines() {
        let f: Vec<&str> = line.splitn(5, '\t').collect();
        let id: u32 = f[0].parse().expect("id");
        all.insert(id);
        let k = (f[1].to_string(), f[2].parse().expect("line"), f[3].parse().expect("col"));
        by_key.entry(k).or_default().push(Mutant { id, replacement: f[4].to_string() });
    }
    let mut file = syn::parse_file(&src).expect("parse file");
    let mut rw =
        Rewriter { by_key, placed: BTreeSet::new(), skipped: BTreeMap::new(), in_const: 0 };
    rw.visit_file_mut(&mut file);
    for ms in rw.by_key.values() {
        for m in ms {
            rw.skipped.insert(m.id, "no-match".to_string());
        }
    }
    std::fs::write(&args[3], file.into_token_stream().to_string()).expect("write out");
    let mut report = String::new();
    for id in all {
        let status = if rw.placed.contains(&id) {
            "placed".to_string()
        } else {
            format!("skip:{}", rw.skipped.get(&id).map_or("?", String::as_str))
        };
        report.push_str(&format!("{id}\t{status}\n"));
    }
    std::fs::write(&args[4], report).expect("write report");
}
