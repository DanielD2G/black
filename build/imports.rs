// Collect the literal *patterns* of the dispatchers into a side-effect-free
// table of exports. Do not count strings in bodies, tests, logging, or wildcard
// fallbacks. A guarded entry can still reject particular arguments at runtime.
use quote::{ToTokens, quote};
use std::collections::{BTreeMap, BTreeSet};
use std::{env, fs, path::Path, path::PathBuf};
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

/// The texts of a pattern of texts.
fn texts(p: &Pat) -> Vec<String> {
    match p {
        Pat::Lit(l) => match &l.lit {
            syn::Lit::Str(s) => vec![s.value()],
            _ => vec![],
        },
        Pat::Or(o) => o.cases.iter().flat_map(texts).collect(),
        Pat::Paren(p) => texts(&p.pat),
        Pat::Ident(p) => p.subpat.as_ref().map_or(vec![], |(_, p)| texts(p)),
        _ => vec![],
    }
}

/// The library, the function and the attribute that says in which builds it is there.
type Name = (String, String, String);

struct Patterns<'a> {
    arg: &'a str,
    dlls: &'a [&'a str],
    arms: Vec<String>,
    stops: Vec<String>,
    modules: BTreeSet<String>,
    names: BTreeSet<Name>,
}

impl Patterns<'_> {
    fn module(&mut self, p: &Pat, attrs: &[syn::Attribute]) {
        match p {
            Pat::Tuple(t) if exact(&t.elems[0]) => {
                let dll = &t.elems[0];
                self.modules
                    .insert(quote!(#(#attrs)* #dll => true,).to_string());
            }
            Pat::Or(o) => {
                for p in &o.cases {
                    self.module(p, attrs);
                }
            }
            _ => (),
        }
    }

    fn add(&mut self, p: &Pat, attrs: &[syn::Attribute]) {
        if !exact(p) {
            return;
        }
        let dlls = self.dlls;
        let pat = if dlls.is_empty() {
            self.module(p, attrs);
            quote!(#p)
        } else {
            quote!((#(#dlls)|*, #p))
        };
        self.arms.push(quote!(#(#attrs)* #pat => true,).to_string());
        self.name(p, attrs);
    }

    fn name(&mut self, p: &Pat, attrs: &[syn::Attribute]) {
        let (dlls, functions) = match p {
            Pat::Or(o) => return o.cases.iter().for_each(|p| self.name(p, attrs)),
            Pat::Paren(p) => return self.name(&p.pat, attrs),
            Pat::Ident(p) if p.subpat.is_some() => {
                return self.name(&p.subpat.as_ref().unwrap().1, attrs);
            }
            Pat::Tuple(t) => (texts(&t.elems[0]), texts(&t.elems[1])),
            _ => (
                self.dlls.iter().map(|s| (*s).to_owned()).collect(),
                texts(p),
            ),
        };
        let cfg: String = attrs
            .iter()
            .filter(|a| a.path().is_ident("cfg"))
            .map(|a| a.to_token_stream().to_string())
            .collect();
        for dll in dlls {
            for function in &functions {
                self.names
                    .insert((dll.clone(), function.clone(), cfg.clone()));
            }
        }
    }
}

/// `&[("library", &["function", ...]), ...]`, both in order.
fn table(names: &BTreeSet<Name>) -> String {
    let mut found: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for (dll, function, cfg) in names {
        let builds = found.entry((dll, function)).or_default();
        // One that is always there comes first.
        if builds.first().is_none_or(|first| !first.is_empty()) {
            builds.push(cfg);
        }
    }
    let mut text = String::from("&[");
    let mut last = None;
    for ((dll, function), builds) in found {
        if last != Some(dll) {
            text.push_str(if last.is_some() { "]), " } else { "" });
            text.push_str(&format!("({dll:?}, &["));
            last = Some(dll);
        }
        for cfg in builds {
            text.push_str(&format!("{cfg} {function:?}, "));
        }
    }
    text.push_str("])]");
    text
}

/// Texts of the sources of a library that could name a function. Some are
/// known to no pattern of a dispatcher, and only the library says which.
fn words(path: &Path, found: &mut BTreeSet<String>) {
    println!("cargo:rerun-if-changed={}", path.display());
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            words(&entry.unwrap().path(), found);
        }
        return;
    }
    let text = fs::read_to_string(path).unwrap();
    for (at, _) in text.match_indices('"') {
        let rest = &text[at + 1..];
        let word = |c: char| c.is_ascii_alphanumeric() || "_?@#$".contains(c);
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        if (2..128).contains(&end) && rest[end..].starts_with('"') {
            found.insert(rest[..end].to_owned());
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
                    self.module(&arm.pat, &arm.attrs);
                    for sub in &nested.arms {
                        let name = &sub.pat;
                        if exact(name) {
                            self.arms.push(quote!((#dll, #name) => true,).to_string());
                            for dll in texts(dll) {
                                for name in texts(name) {
                                    self.names.insert((dll.clone(), name, String::new()));
                                }
                            }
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
                self.add(&pat, &[]);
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
    let mut modules = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut stops = String::new();
    for (path, method, arg, dlls) in [
        ("win", "call", "(dll , function)", &[][..]),
        ("win/network", "network", "(dll , function)", &[]),
        ("win/optional", "optional_sdk", "(dll , function)", &[]),
        ("vm/imports/kind", "exported", "(dll , function)", &[]),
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
            modules: BTreeSet::new(),
            names: BTreeSet::new(),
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
        modules.extend(rules.modules);
        modules.extend(dlls.iter().map(|dll| quote!(#dll => true,).to_string()));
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
        names.extend(rules.names);
    }
    let modules = modules.into_iter().collect::<String>();
    fs::write(
        output.join("modules.rs"),
        format!("match dll {{ {modules} _ => false }}"),
    )
    .unwrap();
    let mut others = BTreeSet::new();
    for name in [
        "baselib_loader.rs",
        "ctype.rs",
        "d3d9.rs",
        "d3d9",
        "ddraw.rs",
        "ddraw",
        "dll.rs",
        "dshow.rs",
        "dshow",
        "dsound.rs",
        "dsound",
        "heap/crt.rs",
        "imports.rs",
        "mf.rs",
        "mf",
        "steam_flat.rs",
        "steam_stats.rs",
        "sync/interlocked.rs",
        "vkguest.rs",
        "vkguest",
        "wgl.rs",
        "wgl",
        "winhttp.rs",
        "winhttp",
        "xaudio.rs",
        "xaudio",
        "xinput.rs",
        "xinput",
    ] {
        words(&Path::new("src/win").join(name), &mut others);
    }
    let others: Vec<_> = others.into_iter().collect();
    fs::write(output.join("words.rs"), format!("&{others:?}")).unwrap();
    fs::write(
        output.join("stubs.rs"),
        format!("match (dll, op) {{ {stops} _ => false }}"),
    )
    .unwrap();
    fs::write(output.join("names.rs"), table(&names)).unwrap();
}
