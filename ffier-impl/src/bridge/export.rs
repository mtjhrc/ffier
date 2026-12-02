//! Emit bridges for exported types, free functions, and trait implementations.

use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};

use crate::meta::{
    HasPrefix, MetaExportable, MetaFreeFunction, MetaImplementable, MetaReceiver, MetaTraitImpl,
    camel_to_snake,
};

use super::function::Bridge;
use super::params::borrow_from_handle;

pub(super) fn generate_exportable_bridge(meta: MetaExportable, bridge: &Bridge) -> TokenStream2 {
    let lib_crate = bridge.lib_crate;
    let struct_path = &meta.struct_path;
    let struct_name = &meta.struct_name.to_string();
    let fn_pfx = meta.fn_pfx();

    let struct_lower = camel_to_snake(struct_name);

    let mut ffi_fns = Vec::new();

    // Method FFI functions
    for m in &meta.methods {
        let ffi_name_str = format!("{}{}", fn_pfx, m.ffi_name());
        let method_name = &m.name;

        let has_receiver = m.receiver != MetaReceiver::None;
        let is_mut = m.receiver == MetaReceiver::Mut;
        let is_by_value = m.receiver == MetaReceiver::Value;
        let replaces_self = m.returns_self() && is_by_value;

        let bf = match bridge.method(m, &meta.prefix, &ffi_name_str) {
            Ok(bf) => bf,
            Err(err) => return err,
        };

        // Self access via borrow/consume (instance methods only).
        //
        // A replacement method receives a pointer to the caller's handle
        // so it can write the replacement back through the same slot.
        let obj_binding = if has_receiver {
            let type_assert = quote! {
                let __actual = unsafe { __ffier_handle_tag(#ffi_name_str, handle) };
                let __expected = <#struct_path as ffier::FfiHandle<#lib_crate::__FfierLocalToken>>::TYPE_TAG;
                if __actual != __expected {
                    __ffier_dispatch_panic(
                        #ffi_name_str,
                        <#struct_path as ffier::FfiHandle<#lib_crate::__FfierLocalToken>>::C_HANDLE_NAME,
                        "",
                        __actual,
                    );
                }
            };
            let deref_slot = if replaces_self {
                quote! {
                    let __handle_slot = handle as *mut *mut core::ffi::c_void;
                    if __handle_slot.is_null() {
                        __ffier_null_handle_panic(#ffi_name_str);
                    }
                    let handle = unsafe { *__handle_slot };
                }
            } else {
                quote! {}
            };
            let cast = if is_by_value {
                quote! {
                    ffier::ffier_handle_consume::<#struct_path>(handle, __expected)
                }
            } else if is_mut {
                quote! {
                    ffier::ffier_handle_borrow_mut::<#struct_path>(handle, __expected)
                }
            } else {
                quote! {
                    ffier::ffier_handle_borrow::<#struct_path>(handle, __expected)
                }
            };
            quote! { #deref_slot #type_assert let obj = unsafe { #cast }; }
        } else {
            quote! {}
        };

        let args = bf.args();
        let call = if has_receiver {
            quote! { obj.#method_name(#(#args),*) }
        } else {
            quote! { <#struct_path>::#method_name(#(#args),*) }
        };
        // A returned Self replacing a by-value receiver is written back.
        let body = bf.returning(call, replaces_self.then_some(struct_path));
        ffi_fns.push(bf.emit(obj_binding, body));
    }

    // destroy function
    let destroy_name = format_ident!("{fn_pfx}{struct_lower}_destroy");
    let destroy_str = destroy_name.to_string();

    ffi_fns.push(quote! {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn #destroy_name(handle: *mut core::ffi::c_void) {
            if !handle.is_null() {
                let __actual = unsafe { ffier::handle_type_tag(handle) };
                let __expected = <#struct_path as ffier::FfiHandle<#lib_crate::__FfierLocalToken>>::TYPE_TAG;
                if __actual != __expected {
                    __ffier_dispatch_panic(
                        #destroy_str,
                        <#struct_path as ffier::FfiHandle<#lib_crate::__FfierLocalToken>>::C_HANDLE_NAME,
                        "",
                        __actual,
                    );
                }
                unsafe { ffier::ffier_handle_drop::<#struct_path>(handle) };
            }
        }
    });

    quote! {
        #(#ffi_fns)*
    }
}

pub(super) fn generate_free_fn_bridge(meta: MetaFreeFunction, bridge: &Bridge) -> TokenStream2 {
    let fn_path = &meta.fn_path;
    let ffi_name = format!("{}{}", meta.fn_pfx(), meta.ffi_name);

    meta.methods
        .iter()
        .map(|m| {
            let bf = match bridge.method(m, &meta.prefix, &ffi_name) {
                Ok(bf) => bf,
                Err(err) => return err,
            };
            let args = bf.args();
            bf.emit(
                quote! {},
                bf.returning(quote! { #fn_path(#(#args),*) }, None),
            )
        })
        .collect()
}

pub(super) fn generate_implementable_bridge(
    _meta: MetaImplementable,
    _lib_crate: &TokenStream2,
) -> TokenStream2 {
    // No per-type bridge functions needed for exported traits.
    // The vtable ABI is defined by the vtable struct layout, not by generated bridge code.
    quote! {}
}

pub(super) fn generate_trait_impl_bridge(meta: MetaTraitImpl, bridge: &Bridge) -> TokenStream2 {
    let struct_path = &meta.struct_path;
    let trait_path = &meta.trait_path;
    let fn_pfx = meta.fn_pfx();
    let struct_name_str = meta.struct_name.to_string();
    let struct_snake = camel_to_snake(&struct_name_str);
    let trait_name_str = meta.trait_name.to_string();
    let trait_snake = camel_to_snake(&trait_name_str);

    // When struct and trait have the same snake_case name (e.g. Error for Error),
    // the per-impl bridge functions would collide with the trait dispatch functions.
    // Skip generating bridge functions — dispatch already handles this case.
    if struct_snake == trait_snake {
        return quote! {};
    }

    let mut bridge_fns = Vec::new();

    for m in &meta.methods {
        let method_name = &m.name;
        let ffi_name = format!("{fn_pfx}{struct_snake}_{method_name}");
        let bf = match bridge.method(m, &meta.prefix, &ffi_name) {
            Ok(bf) => bf,
            Err(err) => return err,
        };
        let args = bf.args();
        let borrow = borrow_from_handle(&quote! { #struct_path }, m.is_mut(), bridge.lib_crate);
        let call =
            quote! { { #borrow <#struct_path as #trait_path>::#method_name(obj, #(#args),*) } };
        bridge_fns.push(bf.emit(quote! {}, bf.returning(call, None)));
    }

    quote! {
        #(#bridge_fns)*
    }
}
