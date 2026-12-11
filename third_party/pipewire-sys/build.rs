// Copyright The pipewire-rs Contributors.
// SPDX-License-Identifier: MIT
// osmium: the functions are called through symbols looked up at run time (see OSMIUM.md), nothing is linked.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=wrapper.h");
    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap());

    let mut builder = bindgen::Builder::default()
        .header("wrapper.h")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .size_t_is_usize(true)
        .allowlist_function("pw_.*")
        .allowlist_type("pw_.*")
        .allowlist_var("pw_.*")
        .allowlist_var("PW_.*")
        .blocklist_function("spa_.*")
        .blocklist_type("spa_.*")
        .blocklist_item("spa_.*")
        .raw_line("use spa_sys::*;")
        // Some definitions are missing from the generated bindings without this
        .clang_macro_fallback()
        .clang_macro_fallback_build_dir(&out_path);
    let flags = Command::new("pkg-config").args(["--cflags-only-I", "libpipewire-0.3"]).output().expect("pkg-config (libpipewire-0.3's headers)");
    assert!(flags.status.success(), "pkg-config can't find libpipewire-0.3: {}", String::from_utf8_lossy(&flags.stderr));
    for f in String::from_utf8(flags.stdout).unwrap().split_whitespace() { builder = builder.clang_arg(f) }

    let file: syn::File = syn::parse_str(&builder.generate().expect("Unable to generate bindings").to_string()).expect("bindings parse");
    let mut items = Vec::new();
    for item in file.items {
        let syn::Item::ForeignMod(m) = item else { items.push(quote::quote!(#item)); continue };
        for f in m.items {
            // shortcut: libpipewire's exported variables are left out (nothing osmium uses reads them); add a lookup if one is needed
            let syn::ForeignItem::Fn(f) = f else { continue };
            let (attrs, sig) = (&f.attrs, &f.sig);
            let name = &sig.ident;
            let cname = syn::LitCStr::new(&std::ffi::CString::new(name.to_string()).unwrap(), name.span());
            let ret = &sig.output;
            let (args, tys): (Vec<_>, Vec<_>) = sig.inputs.iter().enumerate().map(|(i, a)| {
                let syn::FnArg::Typed(t) = a else { unreachable!() };
                (quote::format_ident!("a{i}"), &t.ty)
            }).unzip();
            let dots = sig.variadic.as_ref().map(|_| quote::quote!(, ...));
            items.push(quote::quote! {
                #(#attrs)*
                pub unsafe extern "C" fn #name(#(#args: #tys),*) #ret {
                    static P: crate::dl::Sym = crate::dl::Sym::new();
                    let f: unsafe extern "C" fn(#(#tys),* #dots) #ret = core::mem::transmute(P.get(#cname));
                    f(#(#args),*)
                }
            });
        }
    }
    std::fs::write(out_path.join("bindings.rs"), quote::quote!(#(#items)*).to_string()).expect("Couldn't write bindings!");
}
