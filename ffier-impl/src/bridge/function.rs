//! The `extern "C"` function bridging one method.

use std::collections::HashSet;

use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};

use crate::meta::MetaMethod;

use super::dispatch::{ErrorMap, TraitMap, wrap_concrete_dispatch};
use super::params::{ConvertedParams, convert_params};
use super::returns::wrap_return;
use super::signature::{CExternSignature, c_signature_for_method};

/// What a library's bridge functions are generated against.
pub(super) struct Bridge<'a> {
    pub(super) trait_map: &'a TraitMap,
    pub(super) error_map: &'a ErrorMap,
    pub(super) handle_types: &'a HashSet<String>,
    pub(super) value_types: &'a HashSet<String>,
    pub(super) lib_crate: &'a TokenStream2,
}

impl<'a> Bridge<'a> {
    /// Start the bridge function `name` for `method`: its C signature and its
    /// arguments converted from C, or the compile error converting them gave.
    pub(super) fn method(
        &'a self,
        method: &'a MetaMethod,
        prefix: &str,
        name: &str,
    ) -> Result<BridgeFn<'a>, TokenStream2> {
        let sig = c_signature_for_method(
            method,
            prefix,
            self.handle_types,
            self.value_types,
            self.lib_crate,
        );
        let params = convert_params(
            &method.params,
            &sig,
            name,
            self.trait_map,
            self.handle_types,
            self.lib_crate,
        )?;
        Ok(BridgeFn {
            bridge: self,
            method,
            name: name.to_string(),
            sig,
            params,
        })
    }
}

pub(super) struct BridgeFn<'a> {
    bridge: &'a Bridge<'a>,
    method: &'a MetaMethod,
    name: String,
    pub(super) sig: CExternSignature,
    params: ConvertedParams,
}

impl BridgeFn<'_> {
    /// The arguments converted from C, in the method's parameter order.
    pub(super) fn args(&self) -> &[TokenStream2] {
        &self.params.converted_args
    }

    /// Run `call` with each concretely dispatched `impl Trait` argument
    /// resolved to its type, and return its result converted for C.
    pub(super) fn returning(
        &self,
        call: TokenStream2,
        replaced_self: Option<&TokenStream2>,
    ) -> TokenStream2 {
        let bridge = self.bridge;
        let call = wrap_concrete_dispatch(
            call,
            &self.params.concrete_dispatch_params,
            &self.name,
            bridge.lib_crate,
        );
        wrap_return(
            call,
            &self.method.ret,
            &self.method.rust_ret,
            bridge.handle_types,
            bridge.value_types,
            bridge.error_map,
            replaced_self,
            bridge.lib_crate,
        )
    }

    /// The `extern "C"` function: `head`, the argument conversions, then `body`.
    pub(super) fn emit(&self, head: TokenStream2, body: TokenStream2) -> TokenStream2 {
        let cfg_attr = self.method.cfg_attr();
        let name = format_ident!("{}", self.name);
        let names = self.sig.params.iter().map(|p| &p.name);
        let types = self.sig.params.iter().map(|p| &p.c_type);
        let ret = &self.sig.ret;
        let vtable_pre_bindings = &self.params.vtable_pre_bindings;
        let pre_bindings = &self.params.pre_bindings;
        quote! {
            #cfg_attr
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #name(#(#names: #types),*) #ret {
                #head
                #(#vtable_pre_bindings)*
                #(#pre_bindings)*
                #body
            }
        }
    }
}
