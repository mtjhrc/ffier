//! Check that the compiler resolves the types named by the schema.

use std::collections::HashMap;

use ffier_schema::{C_VOID_CONST_PTR, C_VOID_PTR, PATH_TYPE, RefKind};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use crate::meta::{
    MetaBitflags, MetaEnum, MetaError, MetaErrorField, MetaErrorVariantData, MetaExportable,
    MetaMethod, MetaParamKind, MetaReturn, MetaValueField, MetaValueStruct, peek_meta_tag,
};
use crate::types::PRIMITIVES;

use super::CTypeResolver;

pub(in crate::bridge) struct TypeChecks {
    declarations: HashMap<String, TokenStream>,
    resolver: CTypeResolver,
}

impl TypeChecks {
    pub(in crate::bridge) fn new(
        items: &[TokenStream],
        prefix: &str,
        primitives_prefix: Option<&str>,
    ) -> syn::Result<Self> {
        let mut declarations = HashMap::new();
        for item in items {
            let (name, bridge_type) = match peek_meta_tag(item).as_str() {
                "exported_impl" => {
                    let meta: MetaExportable = syn::parse2(item.clone())?;
                    (meta.struct_name, meta.struct_path)
                }
                "exported_error" => {
                    let meta: MetaError = syn::parse2(item.clone())?;
                    (meta.name, meta.path)
                }
                "exported_enum" => {
                    let meta: MetaEnum = syn::parse2(item.clone())?;
                    (meta.name, meta.bridge_type)
                }
                "exported_bitflags" => {
                    let meta: MetaBitflags = syn::parse2(item.clone())?;
                    (meta.name, meta.bridge_type)
                }
                "exported_value" => {
                    let meta: MetaValueStruct = syn::parse2(item.clone())?;
                    (meta.name, meta.bridge_type)
                }
                _ => continue,
            };
            declarations.insert(name.to_string(), bridge_type);
        }
        Ok(Self {
            declarations,
            resolver: CTypeResolver::new(prefix, primitives_prefix),
        })
    }

    fn declared_type(&self, name: &str) -> Option<TokenStream> {
        Some(match name {
            "str" => quote! { ::core::primitive::str },
            "[u8]" => quote! { [::core::primitive::u8] },
            PATH_TYPE => quote! { ::std::path::Path },
            C_VOID_PTR => quote! { *mut ::core::ffi::c_void },
            C_VOID_CONST_PTR => quote! { *const ::core::ffi::c_void },
            "RawFd" => quote! { ::std::os::fd::RawFd },
            "BorrowedFd" => quote! { ::std::os::fd::BorrowedFd<'static> },
            "OwnedFd" => quote! { ::std::os::fd::OwnedFd },
            "RawHandle" => quote! { ::std::os::windows::io::RawHandle },
            "BorrowedHandle" => quote! { ::std::os::windows::io::BorrowedHandle<'static> },
            "OwnedHandle" => quote! { ::std::os::windows::io::OwnedHandle },
            "FfierResult" => quote! { ::ffier::FfierResult },
            // Registered for the generators only: no Rust type has these names,
            // so a signature naming one is a local alias the schema would
            // silently map to an opaque pointer.
            name @ ("FfierObject" | "FfierVtableHandle") => {
                let msg = format!(
                    "ffier: `{name}` is a reserved ffier name and cannot be used as a type"
                );
                quote! { compile_error!(#msg) }
            }
            name if PRIMITIVES.contains(&name) => {
                let ident = format_ident!("{name}");
                quote! { ::core::primitive::#ident }
            }
            name => self.declarations.get(name)?.clone(),
        })
    }

    fn assert_type(
        &self,
        rust_type: &syn::Type,
        actual: &impl quote::ToTokens,
    ) -> Option<TokenStream> {
        let tr = self.resolver.type_ref_from_syn(rust_type).ok()?;
        let base = self.declared_type(&tr.type_name)?;
        // An array field (`[T; N]`) is checked as a whole; the borrow of a
        // `&[T; N]` parameter is not part of its element pair.
        let base = match tr.array_len {
            Some(len) => {
                let len = proc_macro2::Literal::usize_unsuffixed(len);
                quote! { [#base; #len] }
            }
            None => base,
        };
        let expected = match tr.ref_kind {
            RefKind::None => base,
            RefKind::Shared => quote! { &'static #base },
            RefKind::Mut => quote! { &'static mut #base },
        };
        let expected = if tr.owned {
            quote! { ::std::boxed::Box<#expected> }
        } else {
            expected
        };
        let expected = if tr.optional {
            quote! { ::core::option::Option<#expected> }
        } else {
            expected
        };
        Some(crate::c_abi::assert_same_type(actual, &expected))
    }

    pub(in crate::bridge) fn method(&self, method: &MetaMethod) -> Option<TokenStream> {
        let params = method.params.iter().filter_map(|param| match &param.kind {
            MetaParamKind::Regular(tp)
            | MetaParamKind::ValueSlice(tp)
            | MetaParamKind::FixedArray { pair: tp, .. } => Some(tp),
            _ => None,
        });
        let ret = match &method.ret {
            MetaReturn::Value(tp) | MetaReturn::Result { ok: Some(tp), .. } => Some(tp),
            _ => None,
        };
        // The status a `Result` returns is packed from the registered error the
        // schema names, so the returned error must be that type.
        let err = match &method.ret {
            MetaReturn::Result {
                err_ident,
                err_type,
                ..
            }
            | MetaReturn::ResultNeverOk {
                err_ident,
                err_type,
            } => self
                .declared_type(err_ident)
                .map(|expected| crate::c_abi::assert_same_type(err_type, &expected)),
            _ => None,
        };
        let assertions: TokenStream = params
            .chain(ret)
            .filter(|tp| tp.foreign_crate.is_none())
            .filter_map(|tp| self.assert_type(&tp.rust_type, &tp.bridge_type))
            .chain(err)
            .collect();
        let cfg = method.cfg_attr();
        (!assertions.is_empty()).then(|| quote! { #cfg const _: () = { #assertions }; })
    }

    /// Every marshalled error payload field: the client reads each one as the
    /// type the schema names, so it must be the type the getter writes.
    pub(in crate::bridge) fn error(&self, error: &MetaError) -> Option<TokenStream> {
        let assertions: TokenStream = error
            .variants
            .iter()
            .filter_map(|variant| match &variant.data {
                MetaErrorVariantData::Tuple(fields) => Some(fields),
                MetaErrorVariantData::Fieldless => None,
            })
            .flatten()
            .filter_map(|field| match field {
                MetaErrorField::Typed {
                    rust_type,
                    bridge_type,
                } => self.assert_type(rust_type, bridge_type),
                MetaErrorField::Opaque => None,
            })
            .collect();
        (!assertions.is_empty()).then(|| quote! { const _: () = { #assertions }; })
    }

    pub(in crate::bridge) fn field(&self, field: &MetaValueField) -> Option<TokenStream> {
        self.assert_type(&field.rust_type, &field.bridge_type)
            .map(|assertion| quote! { const _: () = { #assertion }; })
    }
}
