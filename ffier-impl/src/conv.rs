//! How each native value crosses the C ABI, defined once for both
//! directions.
//!
//! The bridge (C calls an exported function) lifts params and lowers the
//! return; the vtable caller (Rust calls a C callback) lowers args and lifts
//! the return. Both use the same token conversions for values. Parameter
//! conversion also handles slices and borrows scoped to the call.
//!
//! `impl Trait` params are not values here: the bridge dispatches them
//! (`bridge/params.rs`), and the vtable caller does not support them.

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use crate::c_abi::{foreign_reference, token_for};
use crate::meta::{ArrayAccess, MetaParam, MetaParamKind, MetaTypePair};
use crate::return_shape::is_borrowed_handle;

/// Lift a value through the conversion impl selected by `tok`.
pub(crate) fn lift_value(tok: &TokenStream, value: &TokenStream) -> TokenStream {
    quote! { unsafe { ffier::FromC::<#tok>::from_c(#value) } }
}

/// Lower a value through the conversion impl selected by `tok`.
pub(crate) fn lower_value(tok: &TokenStream, value: &TokenStream) -> TokenStream {
    quote! { ffier::IntoC::<#tok>::into_c(#value) }
}

/// Bindings to emit before the call, and the converted expressions.
#[derive(Default)]
pub(crate) struct Converted {
    pub(crate) pre: Vec<TokenStream>,
    /// One expression per C value (a slice lowers to pointer and length).
    pub(crate) exprs: Vec<TokenStream>,
}

/// A single parameter converted by type: everything except slices and
/// callbacks.
///
/// The Rust type is never spelled: it is inferred where the value is used.
struct Leaf {
    /// The token whose impls convert the value.
    tok: TokenStream,
    kind: LeafKind,
}

enum LeafKind {
    /// Converted by its `IntoC`/`FromC` impls.
    Token,
    /// `&Handle` / `&mut Handle` of one of this library's handles.
    NativeRef,
    /// A reference to another library's client wrapper.
    ForeignRef { target: TokenStream, mutable: bool },
}

impl Leaf {
    /// Classify a type pair. `local_token` names this library's token where
    /// the conversion is emitted.
    fn of(tp: &MetaTypePair, handle_types: &HashSet<String>, local_token: &TokenStream) -> Self {
        let tok = token_for(tp, local_token);
        let kind = if let Some(reference) = foreign_reference(tp) {
            let target = reference.elem;
            LeafKind::ForeignRef {
                target: quote! { #target },
                mutable: reference.mutability.is_some(),
            }
        } else if syn::parse2::<syn::Type>(tp.rust_type.clone())
            .ok()
            .is_some_and(|ty| is_borrowed_handle(&ty, handle_types))
        {
            LeafKind::NativeRef
        } else {
            LeafKind::Token
        };
        Self { tok, kind }
    }

    /// Convert a C value received from C into Rust. `name` seeds the names
    /// of any bindings.
    ///
    /// Like [`lower`](Self::lower), the Rust type is inferred from where the
    /// value is used: bridge types erase lifetimes to `'static`, which an
    /// invariant handle cannot shorten to the caller's lifetime.
    fn lift(&self, raw: &TokenStream, name: &syn::Ident) -> Converted {
        let tok = &self.tok;
        match &self.kind {
            LeafKind::Token | LeafKind::NativeRef => Converted {
                pre: Vec::new(),
                exprs: vec![lift_value(tok, raw)],
            },
            // A foreign handle is lent for the call: wrap it in its client
            // wrapper without taking ownership. The `&mut` slot aborts after
            // the call if the callee replaced the wrapper.
            LeafKind::ForeignRef {
                target,
                mutable: true,
            } => {
                let binding = format_ident!("__{name}_foreign");
                Converted {
                    pre: vec![quote! {
                        let mut #binding =
                            ffier::FfierForeignMutSlot::<#tok, #target>::new(#raw);
                    }],
                    exprs: vec![quote! { #binding.get() }],
                }
            }
            LeafKind::ForeignRef {
                target,
                mutable: false,
            } => {
                let binding = format_ident!("__{name}_foreign");
                Converted {
                    pre: vec![quote! {
                        let #binding = core::mem::ManuallyDrop::new(
                            <#target as ffier::ClientHandle<#tok>>::from_raw(#raw));
                    }],
                    exprs: vec![quote! { &*#binding }],
                }
            }
        }
    }

    /// Convert a Rust value into its C value to hand to C.
    ///
    /// The value's type is inferred rather than spelled: bridge types erase
    /// lifetimes to `'static`, which a borrowed argument does not satisfy.
    fn lower(&self, value: &TokenStream) -> TokenStream {
        let tok = &self.tok;
        match &self.kind {
            LeafKind::Token => lower_value(tok, value),
            LeafKind::NativeRef => quote! {
                compile_error!("ffier: vtable callbacks cannot take a borrowed handle argument yet")
            },
            // The client wrapper holds the foreign handle pointer.
            LeafKind::ForeignRef { target, .. } => quote! {
                <#target as ffier::ClientHandle<#tok>>::as_handle(#value)
            },
        }
    }
}

/// Lift a parameter received from C. `len` names the length param of a
/// slice. `impl Trait` params pass through for the caller to dispatch.
pub(crate) fn lift_param(
    p: &MetaParam,
    len: Option<&syn::Ident>,
    handle_types: &HashSet<String>,
    local_token: &TokenStream,
) -> Converted {
    let id = &p.name;
    let lift_slice = || {
        let len = len.expect("slice param has a length param");
        quote! {
            if #len == 0 {
                &[]
            } else {
                unsafe { core::slice::from_raw_parts(#id, #len) }
            }
        }
    };
    match &p.kind {
        MetaParamKind::Regular(tp) => {
            Leaf::of(tp, handle_types, local_token).lift(&quote! { #id }, id)
        }
        MetaParamKind::StrSlice => {
            let slice = lift_slice();
            let binding = format_ident!("__{id}_vec");
            Converted {
                pre: vec![quote! {
                    let #binding: Vec<&str> = {
                        let __slice = #slice;
                        __slice.iter().map(|b| unsafe {
                            core::str::from_utf8_unchecked(
                                core::slice::from_raw_parts(b.data, b.len))
                        }).collect()
                    };
                }],
                exprs: vec![quote! { &#binding }],
            }
        }
        // `&[T]` of a value: the C array *is* the slice, when each element's
        // Rust bytes are its C bytes. `FfiTransparent` is what establishes
        // that, so an element whose C representation differs only in type (an
        // enum over `u32`) is reinterpreted, and a type whose layout differs (a
        // handle behind a pointer) fails to compile.
        MetaParamKind::ValueSlice(tp) => {
            let tok = token_for(tp, local_token);
            let elem = &tp.bridge_type;
            let slice = lift_slice();
            let binding = format_ident!("__{id}_slice");
            let c_slice = format_ident!("__{id}_c_slice");
            Converted {
                pre: vec![quote! {
                    let #c_slice = #slice;
                    let #binding: &[#elem] = unsafe { ffier::ffier_slice_rust::<#tok, #elem>(#c_slice) };
                }],
                exprs: vec![quote! { #binding }],
            }
        }
        // An array arrives as an element pointer. A borrowed one is
        // reconstituted in place at the compile-time length; an owned one is
        // read and converted element by element before anything else runs, so
        // the callee owns every element whatever the call returns.
        MetaParamKind::FixedArray {
            pair: tp,
            access,
            len,
            // The borrow's lifetime is only needed by the schema, which records
            // it for the client. The bridge takes it from the callee's own
            // signature.
            ref_lifetime: _,
        } => {
            let tok = token_for(tp, local_token);
            let elem = &tp.bridge_type;
            // The lifetime comes from the callee's borrow, not from a fixed
            // `'static`, so an array parameter cannot outlive its caller.
            match access {
                ArrayAccess::Owned => {
                    let binding = format_ident!("__{id}_array");
                    Converted {
                        pre: vec![quote! {
                            let #binding: [#elem; #len] = unsafe {
                                ffier::ffier_array_from_c::<#tok, #elem, #len>(#id)
                            };
                        }],
                        exprs: vec![quote! { #binding }],
                    }
                }
                ArrayAccess::Shared => Converted {
                    pre: Vec::new(),
                    exprs: vec![
                        quote! { unsafe { ffier::ffier_array_ref::<#tok, #elem, #len>(#id) } },
                    ],
                },
                ArrayAccess::Mut => Converted {
                    pre: Vec::new(),
                    exprs: vec![
                        quote! { unsafe { ffier::ffier_array_ref_mut::<#tok, #elem, #len>(#id) } },
                    ],
                },
            }
        }
        MetaParamKind::ImplTrait { .. } => Converted {
            pre: Vec::new(),
            exprs: vec![quote! { #id }],
        },
    }
}

/// Lower an argument passed to C for the duration of the call.
///
/// The vtable slot's Rust type spells every lifetime `'static`. An argument
/// whose type names another lifetime (a value struct holding a
/// `BorrowedFd<'a>`, or a pointer to one) is passed with its lifetimes erased:
/// the callback only uses it during the call.
pub(crate) fn lower_arg(
    p: &MetaParam,
    handle_types: &HashSet<String>,
    local_token: &TokenStream,
) -> Converted {
    let mut converted = lower_arg_typed(p, handle_types, local_token);
    if param_names_lifetime(p) {
        for expr in &mut converted.exprs {
            *expr = quote! { unsafe { ffier::ffier_erase_lifetimes(#expr) } };
        }
    }
    converted
}

/// Whether the parameter's Rust type names a lifetime other than `'static`.
fn param_names_lifetime(p: &MetaParam) -> bool {
    let tokens = match &p.kind {
        MetaParamKind::Regular(tp)
        | MetaParamKind::ValueSlice(tp)
        | MetaParamKind::FixedArray { pair: tp, .. } => &tp.rust_type,
        _ => return false,
    };
    fn names_lifetime(tokens: &TokenStream) -> bool {
        let mut tokens = tokens.clone().into_iter().peekable();
        while let Some(token) = tokens.next() {
            match token {
                proc_macro2::TokenTree::Punct(p) if p.as_char() == '\'' => {
                    if let Some(proc_macro2::TokenTree::Ident(ident)) = tokens.peek()
                        && ident != "static"
                    {
                        return true;
                    }
                }
                proc_macro2::TokenTree::Group(group) if names_lifetime(&group.stream()) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }
    names_lifetime(tokens)
}

fn lower_arg_typed(
    p: &MetaParam,
    handle_types: &HashSet<String>,
    local_token: &TokenStream,
) -> Converted {
    let id = &p.name;
    match &p.kind {
        MetaParamKind::Regular(tp) => Converted {
            pre: Vec::new(),
            exprs: vec![Leaf::of(tp, handle_types, local_token).lower(&quote! { #id })],
        },
        MetaParamKind::StrSlice => {
            let binding = format_ident!("__{id}_ffierbytes");
            Converted {
                pre: vec![quote! {
                    let #binding: Vec<ffier::FfierBytes> = #id.iter()
                        .map(|s| unsafe { ffier::FfierBytes::from_str(s) })
                        .collect();
                }],
                exprs: vec![quote! { #binding.as_ptr() }, quote! { #binding.len() }],
            }
        }
        // `&[T]` lowers to the element pointer plus its length. The element type
        // is inferred from the argument: the bridge spells it with `'static`
        // lifetimes, which a borrowed element (`BorrowedFd<'a>`) does not meet.
        MetaParamKind::ValueSlice(tp) => {
            let tok = token_for(tp, local_token);
            Converted {
                pre: Vec::new(),
                exprs: vec![
                    quote! { ffier::ffier_slice_c::<#tok, _>(#id).as_ptr() },
                    quote! { #id.len() },
                ],
            }
        }
        // An array lowers to the element pointer the C parameter decays to. An
        // owned one is converted first and the C copy kept alive for the call.
        // As for slices, the element type is inferred from the argument.
        MetaParamKind::FixedArray {
            pair: tp,
            access,
            len,
            // The borrow's lifetime is only needed by the schema, which records
            // it for the client. The bridge takes it from the callee's own
            // signature.
            ref_lifetime: _,
        } => {
            let tok = token_for(tp, local_token);
            match access {
                ArrayAccess::Owned => {
                    let binding = format_ident!("__{id}_c");
                    Converted {
                        pre: vec![quote! {
                            let #binding = ffier::ffier_array_into_c::<#tok, _, #len>(#id);
                        }],
                        exprs: vec![quote! { #binding.as_ptr() }],
                    }
                }
                ArrayAccess::Shared => Converted {
                    pre: Vec::new(),
                    exprs: vec![quote! { ffier::ffier_array_ptr::<#tok, _, #len>(#id) }],
                },
                ArrayAccess::Mut => Converted {
                    pre: Vec::new(),
                    exprs: vec![quote! { ffier::ffier_array_ptr_mut::<#tok, _, #len>(#id) }],
                },
            }
        }
        MetaParamKind::ImplTrait { .. } => Converted {
            pre: Vec::new(),
            exprs: vec![quote! { core::ptr::null_mut() }],
        },
    }
}
