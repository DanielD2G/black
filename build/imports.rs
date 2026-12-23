// Compile the literal *patterns* of the dispatchers into a side-effect-free
// export query. Do not count strings in bodies, tests, logging, or wildcard
// fallbacks. A guarded entry can still reject particular arguments at runtime.
use quote::quote;
use std::{env, fs, path::PathBuf};
use syn::{Expr, Pat, visit::Visit};

fn exact(p: &Pat) -> bool {
    match p {
        Pat::Lit(l) => matches!(l.lit, syn::Lit::Str(_)),
        Pat::Or(o) => o.cases.iter().all(exact),
        Pat::Tuple(t) => t.elems.len() == 2 && t.elems.iter().all(exact),
        Pat::Paren(p) => exact(&p.pat),
        Pat::Ident(p) => p.subpat.as_ref().is_some_and(|(_, p)| exact(p)),
        _ => false,
    }
}

struct Patterns<'a> {
    arg: &'a str,
    dlls: &'a [&'a str],
    arms: Vec<String>,
    stops: Vec<String>,
}

impl Patterns<'_> {
    fn add(&mut self, p: &Pat, attrs: &[syn::Attribute]) {
        if !exact(p) {
            return;
        }
        let dlls = self.dlls;
        let pat = if dlls.is_empty() {
            quote!(#p)
        } else {
            quote!((#(#dlls)|*, #p))
        };
        self.arms.push(quote!(#(#attrs)* #pat => true,).to_string());
    }

    fn vm(&mut self, p: &Pat) {
        if let Pat::TupleStruct(s) = p
            && s.path.is_ident("Some")
            && let Some(p) = s.elems.first()
        {
            self.add(p, &[]);
        }
    }
}

impl<'ast> Visit<'ast> for Patterns<'_> {
    fn visit_expr_match(&mut self, m: &'ast syn::ExprMatch) {
        let selected = match &*m.expr {
            Expr::Tuple(t) => {
                self.arg == "(dll , function)"
                    && t.elems.len() == 2
                    && t.elems
                        .iter()
                        .zip(["dll", "function"])
                        .all(|(e, s)| matches!(e, Expr::Path(p) if p.path.is_ident(s)))
            }
            Expr::Path(p) => p.path.is_ident(self.arg),
            _ => false,
        };
        if selected {
            for arm in &m.arms {
                if let (Pat::Tuple(t), Expr::Match(nested)) = (&arm.pat, &*arm.body)
                    && let [dll, Pat::Ident(op)] = t.elems.iter().collect::<Vec<_>>()[..]
                    && matches!(&*nested.expr, Expr::Path(p) if p.path.is_ident(&op.ident))
                {
                    for sub in &nested.arms {
                        let name = &sub.pat;
                        if exact(name) {
                            self.arms.push(quote!((#dll, #name) => true,).to_string());
                        }
                    }
                } else {
                    self.add(&arm.pat, &arm.attrs);
                    if arm.guard.is_none() && exact(&arm.pat) && stops_unconditionally(&arm.body) {
                        self.stops.push(self.arms.last().unwrap().clone());
                    }
                }
            }
        }
        syn::visit::visit_expr_match(self, m);
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        if matches!(e.op, syn::BinOp::Eq(_))
            && matches!(&*e.left,Expr::Path(p) if p.path.is_ident(self.arg))
            && let Expr::Lit(l) = &*e.right
        {
            self.add(&Pat::Lit(l.clone()), &[]);
        }
        syn::visit::visit_expr_binary(self, e);
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        if self.arg == "parts" && matches!(&*e.expr, Expr::Path(p) if p.path.is_ident("parts")) {
            self.vm(&e.pat);
        }
        syn::visit::visit_expr_let(self, e);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if m.path.is_ident("matches") {
            let args = m.parse_body_with(|i: syn::parse::ParseStream| {
                let e = i.parse::<Expr>()?;
                i.parse::<syn::Token![,]>()?;
                let pat = Pat::parse_multi(i)?;
                Ok((e, pat))
            });
            if let Ok((Expr::Path(p), pat)) = args
                && p.path.is_ident(self.arg)
            {
                if self.arg == "parts" {
                    self.vm(&pat);
                } else {
                    self.add(&pat, &[]);
                }
            }
        }
    }
}

fn stops_unconditionally(expr: &Expr) -> bool {
    match expr {
        Expr::Block(b) => {
            matches!(&b.block.stmts[..], [syn::Stmt::Expr(e,_)] if stops_unconditionally(e))
        }
        Expr::Return(r) => r.expr.as_deref().is_some_and(stops_unconditionally),
        Expr::Call(c) => matches!(&*c.func,Expr::Path(p) if p.path.is_ident("Err")),
        _ => false,
    }
}

pub fn generate() {
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut arms = String::new();
    let mut stops = String::new();
    for (path, method, arg, dlls) in [
        ("win", "call", "(dll , function)", &[][..]),
        ("win/network", "network", "(dll , function)", &[]),
        ("win/optional", "optional_sdk", "(dll , function)", &[]),
        ("vm", "dispatch_locked", "parts", &[]),
        ("win/windows", "api", "op", &["user32.dll"]),
        ("win/windows", "window", "op", &["user32.dll"]),
        ("win/windows/messages", "messages", "op", &["user32.dll"]),
        ("win/windows/display", "display", "op", &["user32.dll"]),
        ("win/windows/gdi", "gdi_call", "op", &["user32.dll"]),
        ("win/windows/ime", "imm", "op", &["imm32.dll"]),
        ("win/xinput/hid", "hid_api", "op", &["hid.dll"]),
        ("win/xinput/hid/usages", "parse", "op", &["hid.dll"]),
        (
            "win/winrt",
            "winrt_call",
            "op",
            &["kernel32.dll", "kernelbase.dll", "combase.dll"],
        ),
        (
            "win/winrt",
            "app_policy",
            "name",
            &["kernel32.dll", "kernelbase.dll"],
        ),
    ] {
        let path = format!("src/{path}.rs");
        println!("cargo:rerun-if-changed={path}");
        let file = syn::parse_file(&fs::read_to_string(&path).unwrap()).unwrap();
        let mut rules = Patterns {
            arg,
            dlls,
            arms: vec![],
            stops: vec![],
        };
        for item in &file.items {
            match item {
                syn::Item::Impl(i) => {
                    for m in &i.items {
                        if let syn::ImplItem::Fn(f) = m
                            && f.sig.ident == method
                        {
                            rules.visit_block(&f.block);
                        }
                    }
                }
                syn::Item::Fn(f) if f.sig.ident == method => rules.visit_block(&f.block),
                _ => (),
            }
        }
        assert!(
            !rules.arms.is_empty(),
            "no dispatch patterns in {path}::{method}"
        );
        stops.push_str(&rules.stops.join("\n"));
        if method == "optional_sdk" {
            // The native SDK dispatch is a fallback for a mounted DLL.
            let sdk = rules.arms.join("\n");
            fs::write(
                output.join("sdk.rs"),
                format!("match (dll, op) {{ {sdk} _ => false }}"),
            )
            .unwrap();
        }
        arms.push_str(&rules.arms.join("\n"));
    }
    fs::write(
        output.join("stubs.rs"),
        format!("match (dll, op) {{ {stops} _ => false }}"),
    )
    .unwrap();
    fs::write(
        output.join("exports.rs"),
        format!("match (dll, op) {{ {arms} _ => false }}"),
    )
    .unwrap();
}
