//! Shared signature analysis and method metadata emission.

use quote::{format_ident, quote};
use syn::{FnArg, Pat, ReturnType, Type, ext::IdentExt, visit_mut::VisitMut};

use crate::alias::AliasContext;
use crate::attrs::{extract_doc_comments, parse_ffier_param_attrs};
use crate::cfg::{combine_cfg_predicates, extract_cfg_predicates};
use crate::contracts::thread_safety_bound;
use crate::meta::{ArrayAccess, erase_lifetimes};
use crate::types::{
    extract_result_types, is_handle_slice, is_str_slice, is_unit_type, replace_self_type,
    slice_elem, type_ident_name, unwrap_invisible_group,
};

/// A bridge/rust type pair. Used for params and return types.
struct TypePair {
    bridge: proc_macro2::TokenStream,
    rust: proc_macro2::TokenStream,
    /// When set, the type comes from a foreign ffier library and this
    /// is the crate path whose `__FfierLocalToken` its conversions use.
    foreign_crate: Option<proc_macro2::TokenStream>,
    /// C typedef name for the foreign handle type (e.g. `"FlForeignConfig"`).
    foreign_c_name: Option<String>,
    /// `Self::X`: the associated type's name and its bound trait.
    associated: Option<(syn::Ident, syn::Ident)>,
}

impl TypePair {
    /// Metadata fields: `bridge_type = (..), rust_type = (..), [foreign_crate = (..),]
    /// [foreign_c_name = (..),]`.
    fn meta_tokens(&self) -> proc_macro2::TokenStream {
        let bt = &self.bridge;
        let rt = &self.rust;
        let fc = self
            .foreign_crate
            .as_ref()
            .map(|fc| quote! { foreign_crate = (#fc), });
        let fcn = self
            .foreign_c_name
            .as_ref()
            .map(|n| quote! { foreign_c_name = (#n), });
        let associated = self
            .associated
            .as_ref()
            .map(|(name, bound)| quote! { associated = (#name, #bound), });
        quote! { bridge_type = (#bt), rust_type = (#rt), #fc #fcn #associated }
    }
}

/// Validate a fixed-size array parameter and return its length.
///
/// The length must be a nonzero integer literal, since the C header spells it
/// out. The element must be a value: C passes the elements inline, so neither
/// a borrow per element nor a nested array has a C spelling.
fn check_array_param(array: &syn::TypeArray) -> syn::Result<usize> {
    let array_ty = Type::Array(array.clone());
    if let Some(error) = crate::types::array_len_error(&array_ty) {
        return Err(error);
    }
    // A borrow anywhere in the element (`&T`, `Option<&T>`) makes it a pointer,
    // which the array's own access cannot express.
    struct FindReference(bool);
    impl VisitMut for FindReference {
        fn visit_type_reference_mut(&mut self, _: &mut syn::TypeReference) {
            self.0 = true;
        }
    }
    let mut find = FindReference(false);
    find.visit_type_mut(&mut array.elem.as_ref().clone());
    if find.0 {
        return Err(syn::Error::new_spanned(
            &array.elem,
            "ffier: a fixed-size array of references is not supported; the elements \
             must be values, because C passes them inline",
        ));
    }
    match unwrap_invisible_group(&array.elem) {
        Type::Array(_) | Type::Slice(_) => Err(syn::Error::new_spanned(
            &array.elem,
            "ffier does not support nested fixed-size arrays; use a value struct for \
             the inner array",
        )),
        _ => Ok(crate::types::array_parts(&array_ty)
            .expect("length validated above")
            .1),
    }
}

/// Handle slices (`&[&T]` / `&[T]` of non-primitive types) were removed in 0.4.0:
/// borrowed handle-slice returns could not preserve source lifetimes.
fn handle_slice_error(ty: &Type) -> syn::Error {
    syn::Error::new_spanned(
        ty,
        "ffier does not support slices of handle or other non-primitive types \
         (`&[&T]` / `&[T]`); only `&[&str]`, `&[u8]` and primitive slices are supported",
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Receiver {
    /// Static method (no receiver).
    None,
    /// `&self`
    Ref,
    /// `&mut self`
    Mut,
    /// `self` (consuming, by value)
    Value,
}

enum ParamKind {
    /// Uniform: bridge_type resolves via `<T as FfiType>::CRepr`.
    Regular,
    /// `&[&str]` — slice of string references, expands to two C params.
    StrSlice,
    /// `&[T]` where T crosses the ABI by value (a primitive, value struct,
    /// enum, or bitflags) — expands to two C params (pointer to element array
    /// plus length).
    ValueSlice,
    /// `[T; N]`, `&[T; N]` or `&mut [T; N]` — a fixed-size array. One C
    /// param, a pointer to exactly `N` elements.
    FixedArray {
        access: ArrayAccess,
        len: usize,
        ref_lifetime: Option<syn::Ident>,
    },
    /// `impl Trait` parameter — generator resolves dispatch types from trait map.
    ImplTrait {
        trait_name: String,
        /// Dispatch mode: "auto", "concrete", or "vtable".
        /// For trait methods this defaults to "auto".
        dispatch: String,
        /// How the param is passed: "value", "ref", or "mut".
        ref_kind: String,
        /// Lifetime arguments on the trait (e.g. `["a"]` for `impl Snapshot<'a>`).
        trait_lifetime_args: Vec<String>,
        lifetime_bounds: Vec<String>,
        ref_lifetime: Option<String>,
    },
}

enum ReturnKind {
    Void,
    /// Never returns normally: `-> !` or `-> Never`.
    Never,
    /// Returns only on error: `Result<Never, E>`.
    ResultNeverOk {
        err_ident: String,
        /// The error type's bridge tokens, checked against the registered error.
        err_type: proc_macro2::TokenStream,
    },
    Value(TypePair),
    Result {
        ok: Option<TypePair>,
        err_ident: String,
        /// The error type's bridge tokens, checked against the registered error.
        err_type: proc_macro2::TokenStream,
    },
}

fn never_return(ty: &Type, ctx: &mut AliasContext) -> Option<ReturnKind> {
    // A `macro_rules!` capture of the return or of its success type arrives
    // wrapped in an invisible group.
    let ty = unwrap_invisible_group(ty);
    let result = extract_result_types(ty);
    let success = unwrap_invisible_group(result.as_ref().map_or(ty, |(ok, _)| ok));
    match success {
        Type::Never(_) => {}
        Type::Path(path)
            if path
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident.unraw() == "Never") =>
        {
            ctx.require_never(success);
        }
        _ => return None,
    }
    Some(match result {
        Some((_, err)) => ReturnKind::ResultNeverOk {
            err_ident: type_ident_name(&err),
            err_type: ctx.bridge_tokens(&err),
        },
        None => ReturnKind::Never,
    })
}

pub(crate) struct ParamInfo {
    name: syn::Ident,
    kind: ParamKind,
    /// Type pair for this param. Present for `Regular` and `ImplTrait`,
    /// `None` for `StrSlice` (which expands to two C params).
    types: Option<TypePair>,
}

pub(crate) struct MethodInfo {
    pub(crate) name: syn::Ident,
    receiver: Receiver,
    /// Explicit reference lifetime on the receiver; elided and `'_` use `None`.
    pub(crate) receiver_lifetime: Option<syn::Ident>,
    pub(crate) params: Vec<ParamInfo>,
    ret: ReturnKind,
    // --- exported-impl-specific (defaults for trait methods) ---
    /// FFI function name suffix (e.g. `"widget_new"`). Empty for trait methods.
    pub(crate) ffi_name: String,
    /// The Rust binding returns its receiver or the owned replacement.
    returns_self: bool,
    /// Method-level lifetime params.
    method_lifetimes: Vec<syn::Ident>,
    doc_lines: Vec<String>,
    /// Original Rust return type for client codegen.
    rust_ret: Option<proc_macro2::TokenStream>,
    // --- trait-specific (defaults for exported impl methods) ---
    /// Whether this method has a default impl in the trait.
    has_default: bool,
    /// Vtable slot index.
    pub(crate) index: usize,
    /// Raw handle method (receives `*const FfierHandle<Self>` instead of `&self`).
    pub(crate) raw_handle: bool,
    /// `#[cfg(...)]` predicates from the method's attributes. When present,
    /// the bridge function is gated behind this predicate and the schema
    /// records it so generators can emit conditional code.
    pub(crate) cfg_predicates: Vec<syn::Meta>,
}

impl ParamInfo {
    pub(crate) fn is_impl_trait(&self) -> bool {
        matches!(self.kind, ParamKind::ImplTrait { .. })
    }
}

struct ImplTraitInfo {
    trait_name: String,
    trait_lifetime_args: Vec<String>,
    lifetime_bounds: Vec<String>,
}

pub(crate) fn validate_callback_generics(
    generics: &syn::Generics,
    has_callbacks: bool,
) -> syn::Result<()> {
    if has_callbacks
        && (generics.lifetimes().any(|lt| !lt.bounds.is_empty()) || generics.where_clause.is_some())
    {
        return Err(syn::Error::new_spanned(
            generics,
            "ffier callback lifetime bounds on generic parameters and where clauses are unsupported",
        ));
    }
    Ok(())
}

/// Keep trait arguments and value bounds separate; never drop extra bounds.
fn extract_impl_trait_info(ty: &Type) -> syn::Result<Option<ImplTraitInfo>> {
    let Type::ImplTrait(impl_trait) = ty else {
        return Ok(None);
    };
    let mut trait_info = None;
    let mut lifetime_bounds = Vec::new();
    for bound in &impl_trait.bounds {
        match bound {
            syn::TypeParamBound::Lifetime(lt) => lifetime_bounds.push(lt.ident.to_string()),
            syn::TypeParamBound::Trait(tb)
                if trait_info.is_none()
                    && thread_safety_bound(bound).is_none()
                    && tb.lifetimes.is_none()
                    && matches!(tb.modifier, syn::TraitBoundModifier::None) =>
            {
                let seg = tb.path.segments.last().expect("trait path has a segment");
                let mut args = Vec::new();
                match &seg.arguments {
                    syn::PathArguments::None => {}
                    syn::PathArguments::AngleBracketed(arguments) => {
                        for arg in &arguments.args {
                            let syn::GenericArgument::Lifetime(lt) = arg else {
                                return Err(syn::Error::new_spanned(
                                    arg,
                                    "ffier impl Trait supports only lifetime trait arguments",
                                ));
                            };
                            args.push(lt.ident.to_string());
                        }
                    }
                    other => {
                        return Err(syn::Error::new_spanned(
                            other,
                            "ffier impl Trait does not support parenthesized trait arguments",
                        ));
                    }
                }
                trait_info = Some((seg.ident.to_string(), args));
            }
            other => {
                return Err(syn::Error::new_spanned(
                    other,
                    "ffier impl Trait supports one trait bound and lifetime bounds; declare Send/Sync on the callback trait; additional or higher-ranked trait bounds are unsupported",
                ));
            }
        }
    }
    let Some((trait_name, trait_lifetime_args)) = trait_info else {
        return Err(syn::Error::new_spanned(
            ty,
            "ffier impl Trait requires a trait bound",
        ));
    };
    Ok(Some(ImplTraitInfo {
        trait_name,
        trait_lifetime_args,
        lifetime_bounds,
    }))
}

/// Whether the signature's only where predicate is exactly `Self: Sized`.
///
/// Such a clause restricts the method to concrete implementors and therefore
/// never constrains a caller of the generated FFI function, so it carries no
/// information the schema must record.
pub(crate) fn sized_self_where(sig: &syn::Signature) -> bool {
    sig.generics.where_clause.as_ref().is_some_and(|clause| {
        clause.predicates.len() == 1
            && matches!(&clause.predicates[0], syn::WherePredicate::Type(predicate)
                if predicate.lifetimes.is_none()
                    && matches!(&predicate.bounded_ty, Type::Path(ty) if ty.path.is_ident("Self"))
                    && predicate.bounds.len() == 1
                    && matches!(&predicate.bounds[0], syn::TypeParamBound::Trait(bound)
                        if bound.lifetimes.is_none()
                            && matches!(bound.modifier, syn::TraitBoundModifier::None)
                            && bound.path.is_ident("Sized")))
    })
}

/// Validate the return type of an annotated method whose success value is
/// omitted from the C ABI. An owned value replaces the consumed receiver.
/// A borrowed value is discarded by the bridge.
fn validate_receiver_return(
    sig: &syn::Signature,
    name: &str,
    receiver: Receiver,
    self_ty: &Type,
) -> syn::Result<()> {
    let expected = match receiver {
        Receiver::Ref => "&Self",
        Receiver::Mut => "&mut Self",
        Receiver::Value => "Self",
        Receiver::None => {
            return Err(syn::Error::new_spanned(
                &sig.ident,
                format!("#[ffier(returns_self)] on `{name}` needs a receiver"),
            ));
        }
    };
    let matches_receiver = match &sig.output {
        ReturnType::Default => false,
        ReturnType::Type(_, ty) => {
            let ty = replace_self_type(ty, self_ty);
            let ok = extract_result_types(&ty).map_or(ty, |(ok, _)| ok);
            match (receiver, ok) {
                (Receiver::Value, ok) => ok == *self_ty,
                (Receiver::Ref | Receiver::Mut, Type::Reference(reference)) => {
                    reference.mutability.is_some() == (receiver == Receiver::Mut)
                        && reference.elem.as_ref() == self_ty
                }
                _ => false,
            }
        }
    };
    if !matches_receiver {
        return Err(syn::Error::new_spanned(
            &sig.ident,
            format!(
                "#[ffier(returns_self)] on `{name}` needs the return type \
                 `{expected}` (or `Result<{expected}, E>`), matching its receiver"
            ),
        ));
    }
    Ok(())
}

/// Parse a single method signature into a unified `MethodInfo`.
///
/// - `attrs`: method-level attributes (for doc comments and `#[ffier(dispatch = ...)]` on params)
/// - `self_ty`: if `Some`, `Self` in param/return types is replaced with this type
///   and a returned `Self` replacing the receiver is detected. Typically `Some` for exported struct impls, `None`
///   for trait definitions and trait impls.
/// - `has_default`: whether this method has a default impl body (trait methods only)
/// - `raw_handle`: whether this is a raw-handle method
/// - `returns_self`: the method carries `#[ffier(returns_self)]`
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_method_sig(
    sig: &syn::Signature,
    attrs: &[syn::Attribute],
    ctx: &mut AliasContext,
    self_ty: Option<&Type>,
    has_default: bool,
    raw_handle: bool,
    foreign_return: Option<&syn::Path>,
    foreign_return_c_name: Option<&str>,
    returns_self: bool,
) -> syn::Result<Option<MethodInfo>> {
    ctx.current_cfg = combine_cfg_predicates(&extract_cfg_predicates(attrs)?);
    let name = sig.ident.unraw().to_string();
    if name.starts_with('_') {
        return Err(syn::Error::new_spanned(
            &sig.ident,
            format!(
                "exported function or method name `{name}` starts with `_`, which is reserved for generated code"
            ),
        ));
    }

    // An `unsafe fn`'s contract cannot be expressed by the generated C or Rust
    // API, which would call it from safe code. A raw-handle method is the
    // exception: it receives a raw pointer, so it must be `unsafe`, and only the
    // bridge calls it, with a handle it has checked.
    match (sig.unsafety.is_some(), raw_handle) {
        (true, false) => {
            return Err(syn::Error::new_spanned(
                sig.unsafety,
                format!(
                    "ffier cannot export `unsafe fn {name}`: the generated C and Rust APIs \
                     cannot carry its safety contract"
                ),
            ));
        }
        (false, true) => {
            return Err(syn::Error::new_spanned(
                &sig.ident,
                format!(
                    "raw_handle method `{name}` must be an `unsafe fn`: it receives a raw \
                     handle pointer"
                ),
            ));
        }
        _ => {}
    }

    if returns_self && self_ty.is_none() {
        return Err(syn::Error::new_spanned(
            &sig.ident,
            format!(
                "#[ffier(returns_self)] on `{name}` is only supported on methods \
                 of an exported inherent impl"
            ),
        ));
    }
    if returns_self && foreign_return.is_some() {
        return Err(syn::Error::new_spanned(
            &sig.ident,
            "#[ffier(returns_self)] cannot be combined with foreign_return",
        ));
    }

    if let Some(FnArg::Receiver(receiver)) = sig.inputs.first()
        && receiver.colon_token.is_some()
    {
        return Err(syn::Error::new_spanned(
            receiver,
            "ffier typed self parameters are unsupported; use self, &self, or &mut self",
        ));
    }
    let receiver_lifetime = match sig.inputs.first() {
        Some(FnArg::Receiver(receiver)) => receiver
            .reference
            .as_ref()
            .and_then(|(_, lifetime)| lifetime.as_ref())
            .filter(|lifetime| lifetime.ident != "_")
            .map(|lifetime| lifetime.ident.clone()),
        _ => None,
    };

    // --- Determine receiver ---
    let receiver = if raw_handle {
        Receiver::None
    } else {
        match sig.inputs.first() {
            Some(FnArg::Receiver(r)) => {
                if r.reference.is_none() {
                    Receiver::Value
                } else if r.mutability.is_some() {
                    Receiver::Mut
                } else {
                    Receiver::Ref
                }
            }
            _ if self_ty.is_some() => Receiver::None, // static method in exported impl
            _ if self_ty.is_none() && !has_default => Receiver::None, // free function
            _ => return Ok(None),                     // trait method without receiver — skip
        }
    };

    // A trait method (no `Self` type here) is dispatched through a handle the
    // bridge only borrows, so it cannot hand the implementor over by value.
    if self_ty.is_none() && receiver == Receiver::Value {
        return Err(syn::Error::new_spanned(
            &sig.ident,
            format!(
                "ffier: exported trait method `{name}` cannot take `self` by value; \
                 take `&self` or `&mut self`, or mark it #[ffier(skip)]"
            ),
        ));
    }

    // Skip receiver or raw_handle's first param (the handle pointer)
    let skip_n = if receiver != Receiver::None || raw_handle {
        1
    } else {
        0
    };

    // --- Parse params ---
    let params: Vec<_> = sig
        .inputs
        .iter()
        .skip(skip_n)
        .filter_map(|arg| {
            let FnArg::Typed(pt) = arg else { return None };
            let Pat::Ident(pi) = &*pt.pat else {
                return None;
            };
            Some((pi, pt))
        })
        .map(|(pi, pt)| -> syn::Result<ParamInfo> {
            // Unwrap reference for impl Trait detection:
            // `&mut impl PushStr` → inner type is `impl PushStr`, ref_kind = "mut"
            let (inner_ty, impl_trait_ref_kind) = match &*pt.ty {
                Type::Reference(r) => {
                    let rk = if r.mutability.is_some() { "mut" } else { "ref" };
                    (&*r.elem, rk)
                }
                Type::Paren(p) => (&*p.elem, "value"),
                other => (other, "value"),
            };
            let inner_ty = match inner_ty {
                Type::Paren(p) => &*p.elem,
                other => other,
            };

            // Parse #[ffier(...)] attrs on the parameter
            let param_attrs = parse_ffier_param_attrs(&pt.attrs)?;
            if param_attrs.foreign_crate.is_some() && param_attrs.foreign_c_name.is_none() {
                return Err(syn::Error::new_spanned(
                    &pt.pat,
                    "#[ffier(foreign = ...)] requires c_name = \"...\" \
                     (the C typedef name for the foreign handle type)",
                ));
            }
            let foreign_crate_tokens = param_attrs.foreign_crate.as_ref().map(|p| quote! { #p });

            if let Some(info) = extract_impl_trait_info(inner_ty)? {
                let dispatch = param_attrs.dispatch.unwrap_or_else(|| "auto".to_string());
                return Ok(ParamInfo {
                    name: pi.ident.clone(),
                    kind: ParamKind::ImplTrait {
                        trait_name: info.trait_name,
                        dispatch,
                        ref_kind: impl_trait_ref_kind.to_string(),
                        trait_lifetime_args: info.trait_lifetime_args,
                        lifetime_bounds: info.lifetime_bounds,
                        ref_lifetime: match &*pt.ty {
                            Type::Reference(r) => {
                                r.lifetime.as_ref().map(|lt| lt.ident.to_string())
                            }
                            _ => None,
                        },
                    },
                    types: Some(TypePair {
                        bridge: quote! { *mut core::ffi::c_void },
                        rust: quote! { *mut core::ffi::c_void },
                        foreign_crate: None,
                        foreign_c_name: None,
                        associated: None,
                    }),
                });
            }

            // Replace Self with concrete type — lifetime-erased for bridge,
            // lifetime-preserving for rust (client codegen needs real lifetimes).
            let param_ty_bridge = match self_ty {
                Some(sty) => {
                    let static_ty = erase_lifetimes(sty);
                    replace_self_type(&pt.ty, &static_ty)
                }
                None => (*pt.ty).clone(),
            };
            let param_ty_rust = match self_ty {
                Some(sty) => replace_self_type(&pt.ty, sty),
                None => (*pt.ty).clone(),
            };

            // `&[&T]` is a slice of borrowed handles. A borrow per element
            // cannot be represented: C would receive an array of pointers whose
            // pointees it cannot own. `&[&str]` is handled above as a string
            // slice.
            //
            // `&[T]` of a named type is different: it is either a value-struct
            // slice or a handle slice, which syntax cannot tell apart. Both
            // reach the `slice_elem` branch below, and the bridge resolves the
            // element against the type registry, where a handle is rejected and
            // a value struct is accepted.
            if crate::types::is_borrowed_handle_slice(&param_ty_bridge) {
                return Err(handle_slice_error(&pt.ty));
            }

            // `[T; N]`, borrowed or owned. Either way it is one C parameter, the
            // element pointer that the C declaration `T a[N]` decays to. A
            // borrowed array is reinterpreted in place; an owned one is
            // converted element by element, so its elements move.
            let array_param = match unwrap_invisible_group(&param_ty_rust) {
                Type::Reference(reference) => match unwrap_invisible_group(&reference.elem) {
                    Type::Array(array) => {
                        let access = if reference.mutability.is_some() {
                            ArrayAccess::Mut
                        } else {
                            ArrayAccess::Shared
                        };
                        // An elided or `'_` lifetime stays `None`: the client
                        // elides it too, so the two agree.
                        let ref_lifetime = reference
                            .lifetime
                            .as_ref()
                            .filter(|lt| lt.ident != "_")
                            .map(|lt| lt.ident.clone());
                        Some((array, access, ref_lifetime))
                    }
                    _ => None,
                },
                Type::Array(array) => Some((array, ArrayAccess::Owned, None)),
                _ => None,
            };
            if let Some((array, access, ref_lifetime)) = array_param {
                let len = check_array_param(array)?;
                if param_attrs.foreign_crate.is_some() {
                    return Err(syn::Error::new_spanned(
                        &pt.pat,
                        "#[ffier(foreign = ...)] does not apply to array parameters; \
                         handles cannot be array elements",
                    ));
                }
                let elem = unwrap_invisible_group(&array.elem);
                return Ok(ParamInfo {
                    name: pi.ident.clone(),
                    kind: ParamKind::FixedArray {
                        access,
                        len,
                        ref_lifetime,
                    },
                    types: Some(TypePair {
                        bridge: ctx.bridge_tokens(elem),
                        rust: quote! { #elem },
                        foreign_crate: None,
                        foreign_c_name: None,
                        associated: None,
                    }),
                });
            }

            if (is_str_slice(&param_ty_bridge) || slice_elem(&param_ty_bridge).is_some())
                && let Type::Reference(reference) = &param_ty_rust
                && let Some(lifetime) = reference
                    .lifetime
                    .iter()
                    .chain(match &*reference.elem {
                        Type::Slice(slice) => match &*slice.elem {
                            Type::Reference(inner) => inner.lifetime.as_ref(),
                            _ => None,
                        },
                        _ => None,
                    })
                    .find(|lifetime| lifetime.ident != "_")
            {
                return Err(syn::Error::new_spanned(
                    lifetime,
                    "ffier explicit lifetimes on non-byte slice parameters are unsupported",
                ));
            }

            if is_str_slice(&param_ty_bridge) {
                return Ok(ParamInfo {
                    name: pi.ident.clone(),
                    kind: ParamKind::StrSlice,
                    types: None,
                });
            }

            if let Some(elem_ty) = slice_elem(&param_ty_bridge) {
                let elem_bridge = ctx.bridge_tokens(elem_ty);
                let elem_rust = match self_ty {
                    Some(sty) => {
                        let replaced = replace_self_type(elem_ty, sty);
                        quote! { #replaced }
                    }
                    None => {
                        quote! { #elem_ty }
                    }
                };
                return Ok(ParamInfo {
                    name: pi.ident.clone(),
                    kind: ParamKind::ValueSlice,
                    types: Some(TypePair {
                        bridge: elem_bridge,
                        rust: elem_rust,
                        foreign_crate: foreign_crate_tokens.clone(),
                        foreign_c_name: param_attrs.foreign_c_name.clone(),
                        associated: None,
                    }),
                });
            }

            let bridge = ctx.bridge_tokens(&param_ty_bridge);
            Ok(ParamInfo {
                name: pi.ident.clone(),
                kind: ParamKind::Regular,
                types: Some(TypePair {
                    bridge,
                    rust: quote! { #param_ty_rust },
                    foreign_crate: foreign_crate_tokens,
                    foreign_c_name: param_attrs.foreign_c_name,
                    associated: None,
                }),
            })
        })
        .collect::<syn::Result<Vec<_>>>()?;

    // --- Parse return type ---
    let self_ty_static = self_ty.map(erase_lifetimes);
    let foreign_return_tokens = foreign_return.map(|p| quote! { #p });
    let foreign_ret_c_name = foreign_return_c_name.map(|s| s.to_string());

    // Match the full owner type before erasing lifetimes. An owned
    // replacement cannot change the lifetime carried by the client handle.
    if returns_self && let Some(self_ty) = self_ty {
        validate_receiver_return(sig, &name, receiver, self_ty)?;
    }

    let ret = match &sig.output {
        ReturnType::Default => ReturnKind::Void,
        ReturnType::Type(_, ty) => {
            // Bridge path: Self replaced with lifetime-erased type
            let ty_bridge = match &self_ty_static {
                Some(sty) => replace_self_type(ty, sty),
                None => (**ty).clone(),
            };
            // Rust path: Self replaced with original type (lifetimes preserved)
            let ty_rust = match self_ty {
                Some(sty) => replace_self_type(ty, sty),
                None => (**ty).clone(),
            };

            // C cannot return an array, and Rust lowers a bare array as an
            // aggregate, so there is no shared spelling. Wrapping the array in a
            // value struct is the supported way to return one.
            if let Some((_, _)) = crate::types::array_parts(&ty_rust) {
                return Err(syn::Error::new_spanned(
                    ty,
                    "ffier: a fixed-size array cannot be returned; C cannot return an \
                     array. Return a value struct with the array as a field instead",
                ));
            }

            if let Some(never) = never_return(ty, ctx) {
                never
            } else if returns_self && extract_result_types(&ty_bridge).is_none() {
                // Only owned replacement writes a value back through the handle slot.
                ReturnKind::Void
            } else if is_handle_slice(&ty_bridge) {
                return Err(handle_slice_error(ty));
            } else if let Some((ok_bridge, err)) = extract_result_types(&ty_bridge) {
                let err_ident = type_ident_name(&err);
                let err_type = ctx.bridge_tokens(&err);
                let ok_rust = extract_result_types(&ty_rust).map(|(ok, _)| ok);
                let ok_pair = if is_unit_type(&ok_bridge) || returns_self {
                    None
                } else if raw_handle {
                    let erased = erase_lifetimes(&ok_bridge);
                    let rust = ok_rust.as_ref().unwrap_or(&ok_bridge);
                    Some(TypePair {
                        bridge: quote! { #erased },
                        rust: quote! { #rust },
                        foreign_crate: foreign_return_tokens.clone(),
                        foreign_c_name: foreign_ret_c_name.clone(),
                        associated: None,
                    })
                } else {
                    let bridge = ctx.bridge_tokens(&ok_bridge);
                    let rust = ok_rust.as_ref().unwrap_or(&ok_bridge);
                    Some(TypePair {
                        bridge,
                        rust: quote! { #rust },
                        foreign_crate: foreign_return_tokens.clone(),
                        foreign_c_name: foreign_ret_c_name.clone(),
                        associated: ctx.associated(&ok_bridge),
                    })
                };
                ReturnKind::Result {
                    ok: ok_pair,
                    err_ident,
                    err_type,
                }
            } else if raw_handle {
                let erased = erase_lifetimes(&ty_bridge);
                ReturnKind::Value(TypePair {
                    bridge: quote! { #erased },
                    rust: quote! { #ty_rust },
                    foreign_crate: foreign_return_tokens.clone(),
                    foreign_c_name: foreign_ret_c_name.clone(),
                    associated: None,
                })
            } else {
                let bridge = ctx.bridge_tokens(&ty_bridge);
                ReturnKind::Value(TypePair {
                    bridge,
                    rust: quote! { #ty_rust },
                    foreign_crate: foreign_return_tokens,
                    foreign_c_name: foreign_ret_c_name,
                    associated: ctx.associated(&ty_bridge),
                })
            }
        }
    };

    // The schema records lifetime names, not constraints. Reject constraints
    // rather than expose a safe client signature with weaker requirements.
    // `Self: Sized` is the one exception: it only relaxes object safety of the
    // Rust trait and imposes nothing on callers, so a client signature without
    // it is not weaker. Generated FFI functions are per-concrete-type, so the
    // bound carries no information the schema would need to represent. Every
    // other where clause constrains a caller-visible type or lifetime and
    // would silently weaken the generated client if dropped.
    let supported_where = sig.generics.where_clause.is_none() || sized_self_where(sig);
    if sig.generics.lifetimes().any(|lt| !lt.bounds.is_empty()) || !supported_where {
        return Err(syn::Error::new_spanned(
            &sig.generics,
            "ffier exported method lifetime bounds and where clauses are unsupported",
        ));
    }

    // --- Original rust_ret for client codegen ---
    let rust_ret = match &sig.output {
        ReturnType::Default => None,
        ReturnType::Type(_, ty) => {
            let replaced = match self_ty {
                Some(sty) => replace_self_type(ty, sty),
                None => (**ty).clone(),
            };
            Some(quote! { #replaced })
        }
    };

    if params.iter().any(|param| {
        matches!(&param.kind,
        ParamKind::ImplTrait { ref_kind, .. } if ref_kind != "value")
    }) && let ReturnType::Type(_, ty) = &sig.output
    {
        struct BorrowedReturn(bool);
        impl VisitMut for BorrowedReturn {
            fn visit_lifetime_mut(&mut self, _: &mut syn::Lifetime) {
                self.0 = true;
            }
            fn visit_type_reference_mut(&mut self, _: &mut syn::TypeReference) {
                self.0 = true;
            }
        }
        let mut return_type = match self_ty {
            Some(sty) => replace_self_type(ty, sty),
            None => (**ty).clone(),
        };
        let mut borrowed = BorrowedReturn(false);
        borrowed.visit_type_mut(&mut return_type);
        if borrowed.0 {
            return Err(syn::Error::new_spanned(
                &sig.output,
                "ffier borrowed callbacks with lifetime-bearing returns are unsupported; callback handles are call-scoped",
            ));
        }
    }

    Ok(Some(MethodInfo {
        name: sig.ident.clone(),
        receiver,
        receiver_lifetime,
        params,
        ret,
        ffi_name: String::new(),
        returns_self,
        method_lifetimes: sig
            .generics
            .lifetimes()
            .map(|lt| lt.lifetime.ident.clone())
            .collect(),
        doc_lines: extract_doc_comments(attrs),
        rust_ret,
        has_default,
        index: 0,
        raw_handle,
        cfg_predicates: extract_cfg_predicates(attrs)?,
    }))
}

/// Whether the method is from a trait definition or a concrete impl.
#[derive(Clone, Copy)]
pub(crate) enum MethodMetaKind {
    /// Trait definition method — carries index/has_default/raw_handle.
    Definition,
    /// Concrete method (exported struct impl or trait impl) — carries ffi_name/returns_self.
    Impl,
}

/// Emit metadata tokens for a method list.
pub(crate) fn emit_method_meta(
    methods: &[MethodInfo],
    ctx: MethodMetaKind,
) -> Vec<proc_macro2::TokenStream> {
    methods
        .iter()
        .map(|m| emit_one_method_meta(m, ctx))
        .collect()
}

fn emit_one_method_meta(m: &MethodInfo, ctx: MethodMetaKind) -> proc_macro2::TokenStream {
    let mname = &m.name;
    let doc_tokens: Vec<_> = m.doc_lines.iter().map(|d| quote! { #d }).collect();

    let receiver_ident = match m.receiver {
        Receiver::None => format_ident!("none"),
        Receiver::Ref => format_ident!("r#ref"),
        Receiver::Mut => format_ident!("r#mut"),
        Receiver::Value => format_ident!("value"),
    };
    let receiver_lifetime: Vec<_> = m.receiver_lifetime.iter().collect();

    let method_lt_idents: Vec<_> = m
        .method_lifetimes
        .iter()
        .map(|lt| format_ident!("{}", lt))
        .collect();

    let param_tokens: Vec<_> = m.params.iter().map(|p| {
        let id = &p.name;
        let kind_tokens = match &p.kind {
            ParamKind::Regular => quote! { regular },
            ParamKind::StrSlice => quote! { str_slice },
            ParamKind::ValueSlice => quote! { value_slice },
            ParamKind::FixedArray {
                access,
                len,
                ref_lifetime,
            } => {
                let access = access.meta_ident();
                let lt: Vec<_> = ref_lifetime.iter().collect();
                quote! {
                    fixed_array, access = #access, len = #len,
                    ref_lifetime = [#(#lt),*]
                }
            }
            ParamKind::ImplTrait { trait_name, dispatch, ref_kind, trait_lifetime_args, lifetime_bounds, ref_lifetime } => {
                let dispatch_ident = format_ident!("{dispatch}");
                let ref_kind_ident = match ref_kind.as_str() {
                    "ref" => format_ident!("r#ref"),
                    "mut" => format_ident!("r#mut"),
                    other => format_ident!("{other}"),
                };
                let lt_idents: Vec<_> = trait_lifetime_args.iter().map(|lt| format_ident!("{lt}")).collect();
                let bounds: Vec<_> = lifetime_bounds.iter().map(|lt| format_ident!("{lt}")).collect();
                let reference: Vec<_> = ref_lifetime.iter().map(|lt| format_ident!("{lt}")).collect();
                quote! { impl_trait, trait_name = #trait_name, dispatch = #dispatch_ident, ref_kind = #ref_kind_ident, trait_lifetime_args = [#(#lt_idents),*], lifetime_bounds = [#(#bounds),*], ref_lifetime = [#(#reference),*] }
            }
        };
        let type_tokens = if p.is_impl_trait() {
            quote! {}
        } else {
            match &p.types {
                Some(tp) => tp.meta_tokens(),
                None => quote! {},
            }
        };
        quote! { { name = #id, kind = #kind_tokens, #type_tokens } }
    }).collect();

    let ret_tokens = match &m.ret {
        ReturnKind::Void => quote! { void },
        ReturnKind::Never => quote! { never },
        ReturnKind::ResultNeverOk {
            err_ident,
            err_type,
        } => {
            quote! { result_never_ok(err_ident = #err_ident, err_type = (#err_type),) }
        }
        ReturnKind::Value(tp) => {
            let fields = tp.meta_tokens();
            quote! { value(#fields) }
        }
        ReturnKind::Result {
            ok,
            err_ident,
            err_type,
        } => {
            let ok_tokens = match ok {
                None => quote! { ok = void },
                Some(tp) => {
                    let fields = tp.meta_tokens();
                    quote! { ok = some(#fields) }
                }
            };
            quote! { result(#ok_tokens, err_ident = #err_ident, err_type = (#err_type),) }
        }
    };

    let rust_ret_tokens = match &m.rust_ret {
        Some(rt) => quote! { rust_ret = (#rt), },
        None => quote! { rust_ret = (()), },
    };

    let context_tokens = match ctx {
        MethodMetaKind::Definition => {
            let has_default = m.has_default;
            let index = m.index;
            let raw_handle = m.raw_handle;
            quote! {
                method_kind = definition,
                has_default = #has_default,
                index = #index,
                raw_handle = #raw_handle,
            }
        }
        MethodMetaKind::Impl => {
            let ffi_name = &m.ffi_name;
            let returns_self = m.returns_self;
            quote! {
                method_kind = r#impl,
                ffi_name = #ffi_name,
                returns_self = #returns_self,
            }
        }
    };

    let cfg_tokens = match combine_cfg_predicates(&m.cfg_predicates) {
        Some(pred) => quote! { cfg = (#pred), },
        None => quote! {},
    };

    quote! {
        {
            name = #mname,
            doc = [#(#doc_tokens),*],
            receiver = #receiver_ident,
            receiver_lifetime = [#(#receiver_lifetime),*],
            #context_tokens
            method_lifetimes = [#(#method_lt_idents),*],
            params = [#(#param_tokens),*],
            ret = #ret_tokens,
            #rust_ret_tokens
            #cfg_tokens
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(sig: syn::Signature, self_ty: Option<&Type>) -> syn::Result<Option<MethodInfo>> {
        parse_method_sig(
            &sig,
            &[],
            &mut AliasContext::new(format_ident!("helper")),
            self_ty,
            false,
            false,
            None,
            None,
            false,
        )
    }

    fn assert_accepted(sig: syn::Signature) {
        let method = parse(sig, None).expect("signature rejected");
        assert!(method.is_some(), "signature skipped");
    }

    fn assert_rejected(sig: syn::Signature) {
        let result = parse(sig, None);
        assert!(result.is_err(), "signature accepted");
        assert!(
            result.err().unwrap().to_string().contains("where clauses"),
            "unexpected diagnostic"
        );
    }

    #[test]
    fn accepts_self_sized_on_trait_method() {
        assert_accepted(syn::parse_quote! {
            fn probe(&self) -> i32
            where
                Self: Sized
        });
    }

    #[test]
    fn accepts_self_sized_on_exported_impl_method() {
        let self_ty: Type = syn::parse_quote!(Widget);
        let method = parse(
            syn::parse_quote! {
                fn probe(&self) -> i32
                where
                    Self: Sized
            },
            Some(&self_ty),
        )
        .expect("signature rejected");
        assert!(method.is_some(), "signature skipped");
    }

    #[test]
    fn rejects_other_self_bounds() {
        assert_rejected(syn::parse_quote! {
            fn probe(&self) -> i32
            where
                Self: Clone
        });
    }

    #[test]
    fn rejects_other_where_predicates() {
        assert_rejected(syn::parse_quote! {
            fn probe<T>(&self) -> i32
            where
                T: 'static
        });
    }

    #[test]
    fn rejects_extra_predicates_beside_self_sized() {
        assert_rejected(syn::parse_quote! {
            fn probe(&self) -> i32
            where
                Self: Sized,
                Self: Clone
        });
    }

    #[test]
    fn rejects_lifetime_bounds_on_the_sized_predicate() {
        assert_rejected(syn::parse_quote! {
            fn probe(&self) -> i32
            where
                Self: Sized + 'static
        });
    }
}
