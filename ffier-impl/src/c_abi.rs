//! The C ABI parameter and return list of a method, shared by the bridge's
//! exported functions and the vtable caller's function pointers.

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use crate::meta::{
    ArrayAccess, MetaMethod, MetaParamKind, MetaReturn, MetaTypePair, erase_lifetimes,
};
use crate::return_shape::{ResultConv, ReturnShape, classify_return};
use crate::types::unwrap_invisible_group;

/// A single parameter of a C signature.
pub(crate) struct CParam {
    pub(crate) name: syn::Ident,
    pub(crate) c_type: TokenStream,
}

/// A method's C parameters (excluding the leading receiver or user-data
/// pointer, which the caller adds) and return type.
pub(crate) struct CSignature {
    /// Parameters, then return out-params, in declaration order.
    pub(crate) params: Vec<CParam>,
    /// Return type tokens including `->`, empty for void.
    pub(crate) ret: TokenStream,
}

/// The token whose conversion impls cover `tp`: the foreign library's for a
/// foreign type, `local_token` otherwise.
pub(crate) fn token_for(tp: &MetaTypePair, local_token: &TokenStream) -> TokenStream {
    match &tp.foreign_crate {
        Some(foreign_crate) => crate::ffi_traits::token_of(foreign_crate),
        None => local_token.clone(),
    }
}

/// A borrowed foreign wrapper, resolved in the bridge's scope.
pub(crate) fn foreign_reference(tp: &MetaTypePair) -> Option<syn::TypeReference> {
    tp.foreign_crate.as_ref()?;
    let ty = syn::parse2(tp.bridge_type.clone()).ok()?;
    match unwrap_invisible_group(&ty) {
        syn::Type::Reference(reference) => Some(reference.clone()),
        _ => None,
    }
}

/// Require exact type identity, including invariance in any embedded lifetimes.
pub(crate) fn assert_same_type(actual: &TokenStream, expected: &TokenStream) -> TokenStream {
    quote! {
        let _: ::core::marker::PhantomData<fn(#expected) -> #expected> =
            ::core::marker::PhantomData::<fn(#actual) -> #actual>;
    }
}

/// Check the foreign wrappers that generated bindings will use for this method.
pub(crate) fn assert_foreign_method(
    m: &MetaMethod,
    local_token: &TokenStream,
) -> Option<TokenStream> {
    let ret = match &m.ret {
        MetaReturn::Value(tp) | MetaReturn::Result { ok: Some(tp), .. } => Some(tp),
        _ => None,
    };
    let checks: Vec<_> = m
        .params
        .iter()
        .filter_map(|param| match &param.kind {
            MetaParamKind::Regular(tp) => Some(tp),
            _ => None,
        })
        .chain(ret)
        .filter_map(|tp| assert_foreign_type(tp, local_token))
        .collect();
    if checks.is_empty() {
        return None;
    }
    let cfg = m.cfg_attr();
    Some(quote! {
        #cfg
        const _: () = { #(#checks)* };
    })
}

fn assert_foreign_type(tp: &MetaTypePair, local_token: &TokenStream) -> Option<TokenStream> {
    let foreign_crate = tp.foreign_crate.as_ref()?;
    let c_name = tp.foreign_c_name.as_ref()?;
    let tok = token_for(tp, local_token);
    let target = match foreign_reference(tp) {
        Some(reference) => {
            let elem = reference.elem;
            quote! { #elem }
        }
        None => tp.bridge_type.clone(),
    };
    let identity = foreign_wrapper_type(tp, foreign_crate).map(|ty| assert_same_type(&target, &ty));
    let msg = format!("foreign c_name mismatch for `{target}`: expected \"{c_name}\"");
    Some(quote! {{
        fn require_client_handle<T: ffier::ClientHandle<#tok> +
            ffier::FfiType<#tok, CRepr = *mut core::ffi::c_void>>() {}
        let _: fn() = require_client_handle::<#target>;
        assert!(ffier::const_str_eq(<#target as ffier::FfiHandle<#tok>>::C_HANDLE_NAME, #c_name), #msg);
        #identity
    }})
}

/// The schema names the wrapper by its last path segment in the annotated crate.
fn foreign_wrapper_type(tp: &MetaTypePair, foreign_crate: &TokenStream) -> Option<TokenStream> {
    let ty = erase_lifetimes(&syn::parse2(tp.rust_type.clone()).ok()?);
    let ty = match unwrap_invisible_group(&ty) {
        syn::Type::Reference(reference) => unwrap_invisible_group(&reference.elem),
        ty => ty,
    };
    let syn::Type::Path(ty) = ty else {
        return None;
    };
    let segment = ty.path.segments.last()?;
    Some(quote! { #foreign_crate::#segment })
}

/// `<T as FfiType<Tok>>::CRepr` for a bridge type.
pub(crate) fn c_repr(ty: &TokenStream, tok: &TokenStream) -> TokenStream {
    quote! { <#ty as ffier::FfiType<#tok>>::CRepr }
}

/// Compute a method's C parameters and return.
///
/// `local_token` names this library's token as seen from where the
/// signature is emitted. The return follows [`classify_return`].
pub(crate) fn c_signature(
    method: &MetaMethod,
    handle_types: &HashSet<String>,
    value_types: &HashSet<String>,
    local_token: &TokenStream,
) -> CSignature {
    let mut params = Vec::new();
    let mut push = |name: syn::Ident, c_type: TokenStream| params.push(CParam { name, c_type });

    for p in &method.params {
        match &p.kind {
            MetaParamKind::Regular(tp) => {
                let repr = c_repr(&tp.bridge_type, &token_for(tp, local_token));
                let ty = if foreign_reference(tp).is_some_and(|r| r.mutability.is_some()) {
                    quote! { *mut #repr }
                } else {
                    repr
                };
                push(p.name.clone(), ty);
            }
            MetaParamKind::ImplTrait { .. } => {
                push(p.name.clone(), quote! { *mut core::ffi::c_void })
            }
            MetaParamKind::StrSlice => {
                push(p.name.clone(), quote! { *const ffier::FfierBytes });
                push(format_ident!("{}_len", p.name), quote! { usize });
            }
            MetaParamKind::ValueSlice(tp) => {
                let elem = c_repr(&tp.bridge_type, &token_for(tp, local_token));
                push(p.name.clone(), quote! { *const #elem });
                push(format_ident!("{}_len", p.name), quote! { usize });
            }
            // The C declaration is `T name[N]`, but the ABI is a plain
            // element pointer: that is exactly what the array declarator decays
            // to, so the extern signature names the pointer.
            MetaParamKind::FixedArray {
                pair: tp, access, ..
            } => {
                let elem = c_repr(&tp.bridge_type, &token_for(tp, local_token));
                let ptr = match access {
                    ArrayAccess::Mut => quote! { *mut #elem },
                    ArrayAccess::Owned | ArrayAccess::Shared => quote! { *const #elem },
                };
                push(p.name.clone(), ptr);
            }
        }
    }

    let out_param = |name: &str| format_ident!("{name}");
    let err_out = quote! { *mut *mut core::ffi::c_void };
    let ret = match classify_return(&method.ret, &method.rust_ret, handle_types, value_types) {
        ReturnShape::Void | ReturnShape::Never => quote! {},
        ReturnShape::ResultNeverOk { .. } => {
            push(out_param("err_out"), err_out);
            quote! { -> ffier::FfierResult }
        }
        ReturnShape::OptionalValue { inner, .. } => {
            let repr = c_repr(&inner, local_token);
            push(out_param("result"), quote! { *mut #repr });
            quote! { -> bool }
        }
        ReturnShape::Value { tp, .. } => {
            let repr = c_repr(&tp.bridge_type, &token_for(tp, local_token));
            quote! { -> #repr }
        }
        ReturnShape::Result { ok, conv, .. } => match conv {
            ResultConv::OptionalValueOutParam { inner } => {
                let repr = c_repr(&inner, local_token);
                push(out_param("result_is_some"), quote! { *mut bool });
                push(out_param("result"), quote! { *mut #repr });
                push(out_param("err_out"), err_out);
                quote! { -> ffier::FfierResult }
            }
            // The handle is the return value, NULL on error.
            ResultConv::OwnedHandleOrNull => {
                push(out_param("err_out"), err_out);
                quote! { -> *mut core::ffi::c_void }
            }
            ResultConv::OutParam => {
                // A returned Self that replaces the receiver has no ok here:
                // it is written back through the handle param.
                if let Some(tp) = ok {
                    let repr = c_repr(&tp.bridge_type, &token_for(tp, local_token));
                    push(out_param("result"), quote! { *mut #repr });
                }
                push(out_param("err_out"), err_out);
                quote! { -> ffier::FfierResult }
            }
        },
    };

    CSignature { params, ret }
}
