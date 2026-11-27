//! Export fixed-layout value structs.

use std::sync::atomic::Ordering;

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{ItemStruct, Type};

use super::ExportCfg;
use crate::{
    MACRO_COUNTER, alias::AliasContext, attrs::has_copy_derive, library::value_meta_alias,
    meta::camel_to_snake, reexport::reexport_helpers, types::is_option,
};

/// Export a `#[repr(C)]` struct as a fixed-layout value type.
///
/// Value structs cross the ABI inline or by typed pointer. The Rust
/// definition *is* the C layout, so no wire struct or layout check is
/// generated: the only requirements are `#[repr(C)]`, `Copy`, and field types
/// that already have a stable C representation (scalars, exported enums,
/// exported bitflags, other value structs).
pub(super) fn exportable_value_struct(input: ItemStruct, export_cfg: &ExportCfg) -> TokenStream {
    let name = &input.ident;
    if !matches!(input.vis, syn::Visibility::Public(_)) {
        return syn::Error::new_spanned(&input.vis, "ffier value structs must be public")
            .to_compile_error()
            .into();
    }
    // Lifetime parameters are a borrow contract on the caller, not a wire
    // representation: C sees the same `#[repr(C)]` bytes for every `'a`. Type
    // and const parameters stay rejected, since the layout would differ per
    // instantiation and the schema has no way to name them.
    let lifetime_only =
        input.generics.where_clause.is_none()
            && input.generics.params.iter().all(
                |param| matches!(param, syn::GenericParam::Lifetime(lt) if lt.bounds.is_empty()),
            );
    if !lifetime_only {
        return syn::Error::new_spanned(
            &input.generics,
            "ffier value structs support only lifetime parameters; type parameters and \
             const generics have no single C layout",
        )
        .to_compile_error()
        .into();
    }
    let lifetimes: Vec<syn::Ident> = input
        .generics
        .lifetimes()
        .map(|lt| lt.lifetime.ident.clone())
        .collect();

    let mut has_repr_c = false;
    for attr in &input.attrs {
        if !attr.path().is_ident("repr") {
            continue;
        }
        let result = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("C") {
                has_repr_c = true;
                Ok(())
            } else {
                Err(meta.error(
                    "ffier value structs support only #[repr(C)]; packed, aligned, and \
                     integer reprs are not supported",
                ))
            }
        });
        if let Err(error) = result {
            return error.to_compile_error().into();
        }
    }
    if !has_repr_c {
        return syn::Error::new_spanned(name, "ffier value structs require #[repr(C)]")
            .to_compile_error()
            .into();
    }

    // `Copy` keeps the by-value ABI free of drop glue and lets generated code
    // treat the struct as plain bytes on both sides of the boundary.
    if !has_copy_derive(&input.attrs) {
        return syn::Error::new_spanned(
            name,
            "ffier value structs must derive `Copy` (add `#[derive(Clone, Copy)]`)",
        )
        .to_compile_error()
        .into();
    }

    let syn::Fields::Named(fields) = &input.fields else {
        return syn::Error::new_spanned(&input.fields, "ffier value structs require named fields")
            .to_compile_error()
            .into();
    };
    if fields.named.is_empty() {
        return syn::Error::new_spanned(
            &input.fields,
            "ffier value structs cannot be empty; C does not allow empty structs",
        )
        .to_compile_error()
        .into();
    }

    let value_snake = camel_to_snake(&name.to_string());
    let helper_mod_name = format_ident!("_ffier_value_{value_snake}");
    let mut ctx = AliasContext::new(helper_mod_name.clone());
    let mut field_meta = Vec::new();
    let mut field_types = Vec::new();
    for field in &fields.named {
        if let Some(attr) = field
            .attrs
            .iter()
            .find(|attr| attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
        {
            return syn::Error::new_spanned(
                attr,
                "field-level cfg on ffier value structs is not supported; \
                 gate the whole struct with ffier::export(cfg = \"...\")",
            )
            .to_compile_error()
            .into();
        }
        if !matches!(field.vis, syn::Visibility::Public(_)) {
            return syn::Error::new_spanned(field, "ffier value-struct fields must be public")
                .to_compile_error()
                .into();
        }
        let field_name = field.ident.as_ref().expect("named field");
        if field_name.to_string().starts_with("r#") {
            return syn::Error::new_spanned(
                field_name,
                "ffier value-struct fields cannot use raw identifiers; C has no `r#`",
            )
            .to_compile_error()
            .into();
        }
        let field_ty = &field.ty;
        if let Type::Path(tp) = field_ty
            && is_option(tp)
        {
            return syn::Error::new_spanned(
                field_ty,
                "ffier value-struct fields cannot be Option; use a sentinel scalar value",
            )
            .to_compile_error()
            .into();
        }
        if let Some(error) = crate::types::array_len_error(field_ty) {
            return error.to_compile_error().into();
        }
        // An array field keeps its shape and only aliases its element, so the
        // helper module never sees `super::[T; N]`, which is not a path.
        let bridge_type = ctx.bridge_tokens(field_ty);
        field_meta.push(quote! {
            { name = #field_name, bridge_type = (#bridge_type), rust_type = (#field_ty), }
        });
        field_types.push(bridge_type);
    }

    // Resolve the struct at its definition site without requiring a root
    // re-export. A lifetime parameter is part of the type, so the alias declares
    // one formal per lifetime.
    let lts: Vec<syn::Lifetime> = lifetimes
        .iter()
        .map(|lt| syn::Lifetime::new(&format!("'{lt}"), lt.span()))
        .collect();
    let named: syn::Type = if lifetimes.is_empty() {
        syn::parse_quote!(#name)
    } else {
        syn::parse_quote!(#name<#(#lts),*>)
    };
    let value_type = ctx.alias_tokens_with(&named, &lts);
    // The schema metadata names the type outside any impl, where only the
    // erased `'static` instantiation exists.
    let bridge_type = ctx.alias_tokens(&named);
    let local_type_aliases = ctx.local_type_aliases();
    let counter = MACRO_COUNTER.fetch_add(1, Ordering::SeqCst);
    let internal_macro_name = format_ident!("__ffier_internal_value_{value_snake}_{counter}");
    let meta_alias_name = value_meta_alias(&syn::parse_quote!(#name));
    let cfg_attr = export_cfg.cfg_attr();
    let cfg_pred_tokens = export_cfg.meta_tokens();

    let (reexport_helpers, reexport_bundle) = reexport_helpers(&[&helper_mod_name], &cfg_attr);

    // The impls are generic over the struct's own lifetimes, so `FfiType` is
    // implemented for every `S<'a>` rather than a single chosen instantiation.
    let impl_generics: proc_macro2::TokenStream = if lifetimes.is_empty() {
        quote! {}
    } else {
        quote! { <#(#lts),*> }
    };
    // A value struct's Rust definition *is* its C layout, which is exactly what
    // `FfiTransparent` declares, so it may be a field, an array element, or a
    // slice element.
    let transparent = crate::ffi_traits::ffi_transparent_impl(
        &impl_generics,
        &quote! { #value_type },
        &field_types,
    );
    let conversions = [
        crate::ffi_traits::local_conversions(
            &impl_generics,
            &quote! { #value_type },
            &quote! { #value_type },
            quote! { self },
            quote! { repr },
        ),
        crate::ffi_traits::local_conversions(
            &impl_generics,
            &quote! { &#value_type },
            &quote! { *const #value_type },
            quote! { self },
            quote! { unsafe { &*repr } },
        ),
        crate::ffi_traits::local_conversions(
            &impl_generics,
            &quote! { &mut #value_type },
            &quote! { *mut #value_type },
            quote! { self },
            quote! { unsafe { &mut *repr } },
        ),
        // Optional borrowed values are nullable pointers. The null check is
        // explicit rather than relying on the null pointer optimization;
        // both compile to the same code.
        crate::ffi_traits::local_conversions(
            &impl_generics,
            &quote! { Option<&#value_type> },
            &quote! { *const #value_type },
            quote! { self.map_or(core::ptr::null(), |value| value) },
            quote! { if repr.is_null() { None } else { Some(unsafe { &*repr }) } },
        ),
        crate::ffi_traits::local_conversions(
            &impl_generics,
            &quote! { Option<&mut #value_type> },
            &quote! { *mut #value_type },
            quote! { self.map_or(core::ptr::null_mut(), |value| value) },
            quote! { if repr.is_null() { None } else { Some(unsafe { &mut *repr }) } },
        ),
    ];

    quote! {
        #reexport_bundle

        #cfg_attr
        #input

        #cfg_attr
        #[doc(hidden)]
        pub mod #helper_mod_name {
            #(#local_type_aliases)*
        }

        // Field `rust_type` tokens are schema data, not paths resolved at the
        // call site, so they are only ever read by the metadata callback.
        #[doc(hidden)]
        #[macro_export]
        #[allow(clippy::crate_in_macro_def)]
        macro_rules! #internal_macro_name {
            #reexport_helpers
            (@on_library_export, $__type_tag:expr, [$($__handle:ident),*], [$($__value:ident),*]) => {
                // The Rust definition is the C layout: value structs are
                // `#[repr(C)]` and all field types already have a C
                // representation, so no conversion is needed.
                #transparent
                #(#conversions)*
            };
            ($prefix:literal, $__type_tag:expr, $callback:path $(, $($rest:tt)*)?) => {
                $callback! { {
                    @exported_value,
                    name = #name,
                    bridge_type = (#bridge_type),
                    prefix = $prefix,
                    lifetimes = [#(#lifetimes),*],
                    fields = [#(#field_meta),*],
                    #cfg_pred_tokens
                } $(, $($rest)*)? }
            };
        }

        #[doc(hidden)]
        pub use #internal_macro_name as #meta_alias_name;
    }
    .into()
}
