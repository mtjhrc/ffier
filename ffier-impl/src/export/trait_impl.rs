//! Export concrete trait implementation methods.

use std::sync::atomic::Ordering;

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{ImplItem, ItemImpl, Type};

use super::ExportCfg;
use crate::{
    MACRO_COUNTER,
    alias::AliasContext,
    attrs::{parse_ffier_method_attrs, strip_ffier_attrs},
    cfg::{combine_cfg_predicates, extract_cfg_predicates},
    meta::camel_to_snake,
    signature::{
        MethodInfo, MethodMetaKind, ParamInfo, emit_method_meta, parse_method_sig,
        validate_callback_generics,
    },
    types::replace_self_projections,
};

pub(super) fn trait_impl_inner(input: ItemImpl, export_cfg: &ExportCfg) -> TokenStream {
    // Build the output impl block with #[ffier(skip)] attributes stripped.
    let mut clean_impl = input.clone();
    for item in &mut clean_impl.items {
        if let ImplItem::Fn(method) = item {
            strip_ffier_attrs(&mut method.attrs);
        }
    }

    // Extract trait path and name
    let Some((_, trait_path, _)) = &input.trait_ else {
        return syn::Error::new_spanned(&input, "trait_impl requires a trait impl block")
            .to_compile_error()
            .into();
    };
    let trait_last_seg = trait_path
        .segments
        .last()
        .expect("trait path must have segments");
    let trait_name = trait_last_seg.ident.clone();
    let trait_snake = camel_to_snake(&trait_name.to_string());

    // Extract lifetime arguments from the trait path (e.g. 'static from AttachDevice<'static>,
    // or 'a from AttachDevice<'a>). These may differ from the impl's declared generics.
    let trait_lt_args: Vec<String> = match &trait_last_seg.arguments {
        syn::PathArguments::AngleBracketed(ab) => ab
            .args
            .iter()
            .filter_map(|arg| {
                if let syn::GenericArgument::Lifetime(lt) = arg {
                    Some(lt.ident.to_string())
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };

    // Extract struct type
    let Type::Path(ref struct_type_path) = *input.self_ty else {
        return syn::Error::new_spanned(&input.self_ty, "expected a named struct type")
            .to_compile_error()
            .into();
    };
    let struct_last_seg = struct_type_path
        .path
        .segments
        .last()
        .expect("expected struct name");
    let struct_ident = &struct_last_seg.ident;
    let struct_name = struct_ident.to_string();
    let struct_snake = camel_to_snake(&struct_name);

    // Extract lifetime arguments from the struct type (e.g. 'a from View<'a>).
    // Structs without lifetime params (e.g. Widget) will produce an empty list.
    let struct_lt_args: Vec<String> = match &struct_last_seg.arguments {
        syn::PathArguments::AngleBracketed(ab) => ab
            .args
            .iter()
            .filter_map(|arg| {
                if let syn::GenericArgument::Lifetime(lt) = arg {
                    Some(lt.ident.to_string())
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };

    let helper_mod_name = format_ident!("_ffier_impl_{trait_snake}_for_{struct_snake}");
    let mut ctx = AliasContext::new(helper_mod_name.clone());

    // An exported method returns the bound type itself, not `Self::X`.
    let mut associated_types: Vec<(syn::Ident, Type)> = Vec::new();
    let mut associated_meta = Vec::new();
    for item in &input.items {
        let ImplItem::Type(ty) = item else {
            continue;
        };
        let cfg = match extract_cfg_predicates(&ty.attrs) {
            Ok(predicates) => combine_cfg_predicates(&predicates),
            Err(e) => return e.to_compile_error().into(),
        };
        let name = &ty.ident;
        // Matching bindings by name would pick a cfg'd-out alternative.
        if associated_types.iter().any(|(bound, _)| bound == name) {
            return syn::Error::new_spanned(
                name,
                format!(
                    "ffier: `{name}` is bound twice; ffier does not support alternative \
                     bindings under #[cfg]"
                ),
            )
            .to_compile_error()
            .into();
        }
        // `Self` would be resolved at the registration site, not in this impl.
        let bound_ty = match crate::types::unwrap_invisible_group(&ty.ty) {
            Type::Path(path) if path.qself.is_none() && path.path.is_ident("Self") => {
                (*input.self_ty).clone()
            }
            _ => ty.ty.clone(),
        };
        associated_meta.push(quote! { (#name, (#bound_ty), (#cfg)) });
        associated_types.push((name.clone(), bound_ty));
    }

    // Extract methods, skipping any marked with #[ffier(skip)].
    let methods: Vec<MethodInfo> = {
        let mut ms = Vec::new();
        for item in &input.items {
            let ImplItem::Fn(method) = item else { continue };
            let mattrs = match parse_ffier_method_attrs(&method.attrs) {
                Ok(a) => a,
                Err(e) => return e.to_compile_error().into(),
            };
            if mattrs.skip {
                continue;
            }
            // Trait dispatch calls a raw-handle method, override included; an
            // impl has no per-type export for it.
            if mattrs.raw_handle {
                return syn::Error::new_spanned(
                    &method.sig.ident,
                    "ffier: an exported impl cannot export a raw_handle method; trait \
                     dispatch already calls this override, so mark it #[ffier(skip)]",
                )
                .to_compile_error()
                .into();
            }
            let mut sig = method.sig.clone();
            if let syn::ReturnType::Type(_, ret) = &mut sig.output {
                replace_self_projections(ret, &associated_types);
            }
            // trait_impl methods are concrete overrides, not defaults
            match parse_method_sig(
                &sig,
                &method.attrs,
                &mut ctx,
                None,
                false,
                false,
                mattrs.foreign_return.as_ref(),
                mattrs.foreign_return_c_name.as_deref(),
                mattrs.returns_self,
            ) {
                Ok(Some(mut m)) => {
                    m.ffi_name = format!("{}_{}", struct_snake, method.sig.ident);
                    ms.push(m);
                }
                Ok(None) => {}
                Err(e) => return e.to_compile_error().into(),
            }
        }
        ms
    };

    let local_type_aliases = ctx.local_type_aliases();

    let method_meta = emit_method_meta(&methods, MethodMetaKind::Impl);
    if let Err(error) = validate_callback_generics(
        &input.generics,
        methods
            .iter()
            .any(|method| method.params.iter().any(ParamInfo::is_impl_trait)),
    ) {
        return error.to_compile_error().into();
    }

    let lifetime_idents: Vec<_> = input
        .generics
        .lifetimes()
        .map(|lt| format_ident!("{}", lt.lifetime.ident))
        .collect();

    let counter = MACRO_COUNTER.fetch_add(1, Ordering::SeqCst);
    let internal_macro_name =
        format_ident!("__ffier_internal_{trait_snake}_for_{struct_snake}_{counter}");
    let meta_alias_name = format_ident!("__ffier_meta_{trait_name}_for_{struct_ident}");
    let struct_path_tokens = quote! { $crate::#struct_ident };

    let cfg_pred_tokens = export_cfg.meta_tokens();
    let cfg_attr = export_cfg.cfg_attr();

    let output = quote! {
        #cfg_attr
        #clean_impl

        #cfg_attr
        #[doc(hidden)]
        pub mod #helper_mod_name {
            #(#local_type_aliases)*
        }

        #[doc(hidden)]
        #[macro_export]
        macro_rules! #internal_macro_name {
            // library_definition! passes the trait path explicitly to
            // avoid bare-name collisions at the library crate root.
            ($prefix:literal, ($($tpath:tt)*), $callback:path $(, $($rest:tt)*)?) => {
                $callback! { {
                    @exported_trait_impl,
                    trait_name = #trait_name,
                    struct_name = #struct_ident,
                    struct_path = (#struct_path_tokens),
                    trait_path = ($($tpath)*),
                    prefix = $prefix,
                    lifetimes = (#(#lifetime_idents),*),
                    trait_lifetime_args = [#(#trait_lt_args),*],
                    struct_lifetime_args = [#(#struct_lt_args),*],
                    associated_types = [#(#associated_meta),*],
                    methods = [#(#method_meta),*],
                    #cfg_pred_tokens
                } $(, $($rest)*)? }
            };
        }

        #[doc(hidden)]
        pub use #internal_macro_name as #meta_alias_name;
    };

    output.into()
}
