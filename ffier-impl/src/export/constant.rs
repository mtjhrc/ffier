//! Export `const` items with literal values.

use std::sync::atomic::Ordering;

use proc_macro::TokenStream;
use quote::{format_ident, quote};

use super::ExportCfg;
use ffier_schema::ConstValue;

use crate::{MACRO_COUNTER, attrs::extract_doc_comments, meta::const_value};

/// Handle `#[ffier::export]` on a `const` item.
///
/// The value is read from the literal initializer, so no bridge code is
/// needed: generators emit it as a C `#define` and a Rust `pub const`.
pub(super) fn exportable_const(input: syn::ItemConst, export_cfg: &ExportCfg) -> TokenStream {
    let value = match const_value(&input.ty, &input.expr) {
        Ok(value) => value,
        Err(error) => return error.to_compile_error().into(),
    };
    // The name is a C macro and a Rust item. An UPPER_SNAKE_CASE name cannot
    // be captured by a lowercase parameter pattern in the generated client,
    // and is always valid in the identifiers generated from it.
    let name_str = input.ident.to_string();
    if !name_str
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        || !name_str.bytes().any(|b| b.is_ascii_uppercase())
    {
        return syn::Error::new_spanned(
            &input.ident,
            "ffier: exported constant names must be UPPER_SNAKE_CASE (ASCII letters, digits, `_`)",
        )
        .to_compile_error()
        .into();
    }
    let name = &input.ident;
    let ty = &input.ty;
    let expr = &input.expr;
    let doc = extract_doc_comments(&input.attrs);
    let counter = MACRO_COUNTER.fetch_add(1, Ordering::SeqCst);
    let internal_macro_name = format_ident!("__ffier_internal_const_{name}_{counter}");
    let meta_alias_name = format_ident!("__ffier_meta_{name}");
    let cfg_pred_tokens = export_cfg.meta_tokens();
    let cfg_attr = export_cfg.cfg_attr();

    // The literal was parsed on the host, where `usize`/`isize` may be wider
    // than on the target. Compare the target's value with the schema's.
    let width_check = match &value {
        ConstValue::Uint { rust_type, value } if rust_type == "usize" => {
            Some(quote! { #name as u64 == #value })
        }
        ConstValue::Int { rust_type, value } if rust_type == "isize" => {
            Some(quote! { #name as i64 == #value })
        }
        _ => None,
    }
    .map(|condition| {
        quote! {
            #cfg_attr
            const _: () = ::core::assert!(
                #condition,
                "ffier: exported constant does not fit `usize`/`isize` on this target",
            );
        }
    });

    let output = quote! {
        #cfg_attr
        #input

        #width_check

        #[doc(hidden)]
        #[macro_export]
        macro_rules! #internal_macro_name {
            // A constant has no helper modules to forward on `#[ffier::reexport]`.
            (@reexport_helpers ($($parent:tt)*)) => {};
            ($prefix:literal, $type_tag:expr, $callback:path $(, $($rest:tt)*)?) => {
                $callback! { {
                    @exported_const,
                    name = #name,
                    prefix = $prefix,
                    doc = [#(#doc),*],
                    rust_type = (#ty),
                    value = (#expr),
                    #cfg_pred_tokens
                } $(, $($rest)*)? }
            };
        }

        #[doc(hidden)]
        pub use #internal_macro_name as #meta_alias_name;
    };

    output.into()
}
