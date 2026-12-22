use proc_macro::TokenStream;
use quote::quote;
use std::collections::{BTreeMap, HashSet};
use syn::parse::ParseStream;
use syn::{parse_macro_input, Attribute, Item, ItemMod, LitInt, Path, Token};

#[proc_macro_attribute]
pub fn syscall_api(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let module = parse_macro_input!(item as ItemMod);
    match expand(module) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Marker attribute recognized and stripped by `#[syscall_api]`.
#[proc_macro_attribute]
pub fn syscall(_attr: TokenStream, _item: TokenStream) -> TokenStream {
    syn::Error::new(
        proc_macro2::Span::call_site(),
        "#[syscall] must be used inside a #[syscall_api] module",
    )
    .to_compile_error()
    .into()
}

struct Entry {
    name: syn::Ident,
    number: u16,
    handler: syn::Ident,
}

fn parse_syscall_attr(attr: &Attribute) -> syn::Result<(syn::Ident, u16)> {
    attr.parse_args_with(|input: ParseStream| {
        let path: Path = input.parse()?;
        input.parse::<Token![,]>()?;
        let number: LitInt = input.parse()?;
        if !input.is_empty() {
            return Err(input.error("expected `#[syscall(Name, Num)]`"));
        }
        let name = path
            .segments
            .last()
            .map(|segment| segment.ident.clone())
            .ok_or_else(|| input.error("missing syscall name"))?;
        let number = number.base10_parse::<u16>()?;
        Ok((name, number))
    })
}

fn expand(mut module: ItemMod) -> syn::Result<proc_macro2::TokenStream> {
    let Some((_brace, items)) = module.content.as_mut() else {
        return Err(syn::Error::new_spanned(
            &module,
            "#[syscall_api] requires an inline module",
        ));
    };

    let mut entries = Vec::new();
    let mut names = HashSet::new();
    let mut numbers = BTreeMap::new();

    for item in items.iter_mut() {
        let Item::Fn(func) = item else {
            continue;
        };

        let mut found = None;
        let mut attrs = Vec::with_capacity(func.attrs.len());
        for attr in func.attrs.drain(..) {
            if attr.path().is_ident("syscall") {
                if found.is_some() {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "duplicate #[syscall] attribute",
                    ));
                }
                let (name, number) = parse_syscall_attr(&attr)?;
                if !names.insert(name.to_string()) {
                    return Err(syn::Error::new_spanned(
                        &name,
                        format!("duplicate syscall name `{name}`"),
                    ));
                }
                if let Some(previous) = numbers.insert(number, name.clone()) {
                    return Err(syn::Error::new_spanned(
                        &name,
                        format!("duplicate syscall number {number} (already used by `{previous}`)"),
                    ));
                }
                found = Some((name, number));
            } else {
                attrs.push(attr);
            }
        }
        func.attrs = attrs;

        if let Some((name, number)) = found {
            entries.push(Entry {
                name,
                number,
                handler: func.sig.ident.clone(),
            });
        }
    }

    let enum_def = if entries.is_empty() {
        quote! {
            #[allow(dead_code)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub enum Syscall {}
        }
    } else {
        let variants = entries.iter().map(|entry| {
            let name = &entry.name;
            let number = entry.number;
            quote! { #name = #number }
        });
        quote! {
            #[repr(u16)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub enum Syscall {
                #(#variants),*
            }
        }
    };

    let arms = entries.iter().map(|entry| {
        let number = entry.number;
        let handler = &entry.handler;
        quote! { #number => Some(#handler(args)), }
    });

    let dispatch = quote! {
        #[allow(dead_code)]
        pub fn dispatch(
            num: u16,
            args: &crate::syscall::SyscallArgs,
        ) -> Option<crate::syscall::SyscallResult> {
            let _ = args;
            match num {
                #(#arms)*
                _ => None,
            }
        }
    };

    items.push(syn::parse2(enum_def)?);
    items.push(syn::parse2(dispatch)?);

    Ok(quote! { #module })
}
