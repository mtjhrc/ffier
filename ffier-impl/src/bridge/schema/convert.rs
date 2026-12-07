//! Convert each metadata item into its language-independent schema shape.

use std::collections::{BTreeMap, HashSet};

use proc_macro2::TokenStream as TokenStream2;

use super::types::CTypeResolver;
use crate::meta::{
    ArrayAccess, MetaConst, MetaEnum, MetaError, MetaErrorField, MetaErrorVariantData,
    MetaExportable, MetaFreeFunction, MetaImplementable, MetaMethod, MetaMethodContext,
    MetaParamKind, MetaReceiver, MetaReturn, MetaTraitImpl, MetaTypePair, MetaValueStruct,
    camel_to_snake, camel_to_upper_snake, option_inner,
};
use crate::return_shape::{ResultConv, ReturnShape, classify_return};

/// Convert parsed Rust metadata into a language-independent predicate tree.
fn cfg_to_schema(cfg: Option<&TokenStream2>) -> Option<ffier_schema::Cfg> {
    cfg.map(|tokens| crate::cfg::from_tokens(tokens).expect("valid cfg predicate"))
}

pub(super) fn convert_value_struct(
    meta: &MetaValueStruct,
    r: &CTypeResolver,
) -> syn::Result<ffier_schema::ValueStruct> {
    let name = meta.name.to_string();
    Ok(ffier_schema::ValueStruct {
        c_name: r.handle_c_name(&name),
        lifetime_params: meta.lifetimes.iter().map(ToString::to_string).collect(),
        fields: meta
            .fields
            .iter()
            .map(|field| {
                Ok(ffier_schema::ValueField {
                    name: field.name.to_string(),
                    type_ref: r.type_ref_from_syn(&field.rust_type)?,
                })
            })
            .collect::<syn::Result<_>>()?,
        cfg: cfg_to_schema(meta.cfg_predicate.as_ref()),
        name,
    })
}

pub(super) fn convert_enum(meta: &MetaEnum, r: &CTypeResolver) -> ffier_schema::EnumType {
    let name = meta.name.to_string();
    let name_upper = camel_to_upper_snake(&name);
    ffier_schema::EnumType {
        name: name.clone(),
        variants: meta
            .variants
            .iter()
            .map(|v| {
                // Bitflags constants are already UPPER_SNAKE_CASE (READ),
                // which camel_to_upper_snake would split into R_E_A_D.
                let variant = v.name.to_string();
                let variant_upper = if meta.bitflags {
                    variant.clone()
                } else {
                    camel_to_upper_snake(&variant)
                };
                ffier_schema::EnumVariant {
                    name: variant,
                    c_name: format!("{}{}_{}", r.upper_pfx, name_upper, variant_upper),
                    value: v.value,
                }
            })
            .collect(),
        cfg: cfg_to_schema(meta.cfg_predicate.as_ref()),
    }
}

pub(super) fn convert_const(meta: &MetaConst, r: &CTypeResolver) -> ffier_schema::Constant {
    let name = meta.name.to_string();
    ffier_schema::Constant {
        c_name: format!("{}{}", r.upper_pfx, name),
        name,
        doc: meta.doc.clone(),
        value: meta.value.clone(),
        cfg: cfg_to_schema(meta.cfg_predicate.as_ref()),
    }
}

pub(super) fn convert_free_fn(
    meta: &MetaFreeFunction,
    m: &MetaMethod,
    r: &CTypeResolver,
    handle_types: &HashSet<String>,
    type_registry: &BTreeMap<String, ffier_schema::TypeEntry>,
    value_types: &HashSet<String>,
) -> syn::Result<ffier_schema::FreeFunction> {
    // Use type-level cfg_predicate if set, otherwise fall back to method-level cfg.
    let cfg = meta.cfg_predicate.as_ref().or(m.cfg.as_ref());
    Ok(ffier_schema::FreeFunction {
        name: meta.name.to_string(),
        ffi_name: r.ffi_fn_name(&meta.ffi_name),
        doc: m.doc.clone(),
        lifetimes: m.method_lifetimes.iter().map(ToString::to_string).collect(),
        params: m
            .params
            .iter()
            .map(|p| convert_param(p, r, type_registry))
            .collect::<syn::Result<_>>()?,
        ret: convert_return(&m.ret, &m.rust_ret, r, None, handle_types, value_types)?,
        cfg: cfg_to_schema(cfg),
    })
}

pub(super) fn convert_exportable(
    meta: &MetaExportable,
    r: &CTypeResolver,
    handle_types: &HashSet<String>,
    type_registry: &BTreeMap<String, ffier_schema::TypeEntry>,
    value_types: &HashSet<String>,
) -> syn::Result<ffier_schema::ExportedType> {
    let name = meta.struct_name.to_string();
    let name_snake = camel_to_snake(&name);
    Ok(ffier_schema::ExportedType {
        name,
        destroy_ffi_name: r.ffi_fn_name(&format!("{name_snake}_destroy")),
        thread_safety: meta.thread_safety,
        methods: meta
            .methods
            .iter()
            .map(|m| convert_method(m, r, None, handle_types, type_registry, value_types))
            .collect::<syn::Result<_>>()?,
        cfg: cfg_to_schema(meta.cfg_predicate.as_ref()),
    })
}

pub(super) fn convert_error(
    meta: &MetaError,
    r: &CTypeResolver,
) -> syn::Result<ffier_schema::ErrorType> {
    Ok(ffier_schema::ErrorType {
        name: meta.name.to_string(),
        variants: meta
            .variants
            .iter()
            .map(|v| {
                let data = match &v.data {
                    MetaErrorVariantData::Fieldless => ffier_schema::ErrorVariantData::Fieldless,
                    MetaErrorVariantData::Tuple(fields) => ffier_schema::ErrorVariantData::Tuple(
                        fields
                            .iter()
                            .map(|field| {
                                Ok(match field {
                                    MetaErrorField::Typed { rust_type, .. } => {
                                        ffier_schema::ErrorField::Typed(
                                            r.type_ref_from_syn(rust_type)?,
                                        )
                                    }
                                    MetaErrorField::Opaque => ffier_schema::ErrorField::Opaque,
                                })
                            })
                            .collect::<syn::Result<_>>()?,
                    ),
                };
                Ok(ffier_schema::ErrorVariant {
                    name: v.name.to_string(),
                    c_name: r.error_const_name(&meta.name.to_string(), &v.name.to_string()),
                    code: v.code,
                    message: v.message.clone(),
                    data,
                    unknown: v.unknown,
                })
            })
            .collect::<syn::Result<_>>()?,
    })
}

pub(super) fn convert_implementable(
    meta: &MetaImplementable,
    r: &CTypeResolver,
    handle_types: &HashSet<String>,
    type_registry: &BTreeMap<String, ffier_schema::TypeEntry>,
    value_types: &HashSet<String>,
) -> syn::Result<ffier_schema::ImplementableTrait> {
    let name = meta.trait_name.to_string();
    let name_snake = camel_to_snake(&name);
    let ffi_prefix = format!("{name_snake}_");
    let name_upper_snake = camel_to_snake(&name).to_ascii_uppercase();
    Ok(ffier_schema::ImplementableTrait {
        name: name.clone(),
        destroy_ffi_name: r.ffi_fn_name(&format!("{name_snake}_destroy")),
        type_tag_constant: format!("{}{name_upper_snake}_TYPE_TAG", r.upper_pfx),
        vtable_struct_c_name: format!("{}{}Vtable", r.type_pfx, name),
        wrapper_c_name: format!("{}Vtable{}", r.type_pfx, name),
        vtable_struct_name: format!("{name}Vtable"),
        wrapper_name: format!("Vtable{name}"),
        thread_safety: meta.thread_safety,
        methods: meta
            .methods
            .iter()
            .map(|m| {
                convert_method(
                    m,
                    r,
                    Some(&ffi_prefix),
                    handle_types,
                    type_registry,
                    value_types,
                )
            })
            .collect::<syn::Result<_>>()?,
        own_method_count: meta.own_method_count,
        num_slots: meta.num_slots,
        no_vtable: meta.no_vtable,
        associated_types: meta
            .associated_types
            .iter()
            .map(|a| ffier_schema::AssociatedType {
                name: a.name.to_string(),
                bound: a.bound.to_string(),
                requires_static: a.requires_static,
                cfg: cfg_to_schema(a.cfg_predicate.as_ref()),
            })
            .collect(),
        cfg: cfg_to_schema(meta.cfg_predicate.as_ref()),
    })
}

pub(super) fn convert_trait_impl(
    meta: &MetaTraitImpl,
    r: &CTypeResolver,
    handle_types: &HashSet<String>,
    type_registry: &BTreeMap<String, ffier_schema::TypeEntry>,
    value_types: &HashSet<String>,
) -> syn::Result<ffier_schema::TraitImpl> {
    Ok(ffier_schema::TraitImpl {
        trait_name: meta.trait_name.to_string(),
        struct_name: meta.struct_name.to_string(),
        lifetimes: meta.lifetimes.iter().map(|lt| lt.to_string()).collect(),
        trait_lifetime_args: meta.trait_lifetime_args.clone(),
        struct_lifetime_args: meta.struct_lifetime_args.clone(),
        methods: meta
            .methods
            .iter()
            .map(|m| convert_method(m, r, None, handle_types, type_registry, value_types))
            .collect::<syn::Result<_>>()?,
        associated_types: meta
            .associated_types
            .iter()
            .map(|binding| {
                Ok(ffier_schema::AssociatedTypeBinding {
                    name: binding.name.to_string(),
                    type_ref: r.type_ref_from_syn(&binding.ty)?,
                    cfg: cfg_to_schema(binding.cfg_predicate.as_ref()),
                })
            })
            .collect::<syn::Result<_>>()?,
        cfg: cfg_to_schema(meta.cfg_predicate.as_ref()),
    })
}

/// Convert a method to its schema representation.
/// `parent_ffi_prefix` is the `"{type_snake}_"` prefix for the parent type/trait
/// (e.g. `"fruit_"` for an exported trait).
/// Only needed for trait definition methods; concrete methods already carry their own ffi_name.
fn convert_method(
    meta: &MetaMethod,
    r: &CTypeResolver,
    parent_ffi_prefix: Option<&str>,
    handle_types: &HashSet<String>,
    type_registry: &BTreeMap<String, ffier_schema::TypeEntry>,
    value_types: &HashSet<String>,
) -> syn::Result<ffier_schema::Method> {
    let (ffi_name, trait_definition) = match &meta.context {
        MetaMethodContext::Exportable { ffi_name, .. } => (Some(r.ffi_fn_name(ffi_name)), None),
        MetaMethodContext::Trait {
            has_default, index, ..
        } => {
            let prefix = parent_ffi_prefix.expect("trait method requires parent_ffi_prefix");
            // A Rust caller has no C type to receive an associated type as, so
            // such a method is a vtable slot only.
            let ffi_name = meta
                .associated_return()
                .is_none()
                .then(|| r.ffi_fn_name(&format!("{prefix}{}", meta.name)));
            let td = ffier_schema::TraitMethodDefinition {
                index: *index,
                has_default: *has_default,
            };
            (ffi_name, Some(td))
        }
    };

    let ret = convert_return(
        &meta.ret,
        &meta.rust_ret,
        r,
        meta.returns_self().then(|| self_type_ref(meta)),
        handle_types,
        value_types,
    )?;

    Ok(ffier_schema::Method {
        name: meta.name.to_string(),
        doc: meta.doc().to_vec(),
        receiver: convert_receiver(meta.receiver),
        receiver_lifetime: meta.receiver_lifetime.as_ref().map(ToString::to_string),
        method_lifetimes: meta
            .method_lifetimes
            .iter()
            .map(|lt| lt.to_string())
            .collect(),
        params: meta
            .params
            .iter()
            .map(|p| convert_param(p, r, type_registry))
            .collect::<syn::Result<_>>()?,
        ret,
        ffi_name,
        trait_definition,
        cfg: cfg_to_schema(meta.cfg.as_ref()),
    })
}

fn convert_receiver(recv: MetaReceiver) -> ffier_schema::Receiver {
    match recv {
        MetaReceiver::None => ffier_schema::Receiver::None,
        MetaReceiver::Ref => ffier_schema::Receiver::Ref,
        MetaReceiver::Mut => ffier_schema::Receiver::Mut,
        MetaReceiver::Value => ffier_schema::Receiver::Value,
    }
}

/// A slice param expanded into `{name}: const elem_c*` + `{name}_len: size_t`.
fn slice_param(
    name: &str,
    element: ffier_schema::TypeRef,
    c_type: String,
) -> ffier_schema::ParamType {
    ffier_schema::ParamType::Slice {
        element,
        c_params: vec![
            ffier_schema::CParam {
                name: name.to_string(),
                c_type,
            },
            ffier_schema::CParam {
                name: format!("{name}_len"),
                c_type: "size_t".to_string(),
            },
        ],
    }
}

fn convert_param(
    p: &crate::meta::MetaParam,
    r: &CTypeResolver,
    type_registry: &BTreeMap<String, ffier_schema::TypeEntry>,
) -> syn::Result<ffier_schema::Param> {
    let param_type = match &p.kind {
        MetaParamKind::Regular(tp) => {
            ffier_schema::ParamType::Regular(r.type_ref_from_syn(&tp.rust_type)?)
        }
        MetaParamKind::StrSlice => {
            // &[&str] → pointer to FfierBytes array + length.
            let str_c = format!("{}Str", r.prim_type_pfx);
            slice_param(
                &p.name.to_string(),
                ffier_schema::TypeRef {
                    type_name: "str".to_string(),
                    ref_kind: ffier_schema::RefKind::Shared,
                    ref_lifetime: None,
                    type_args: vec![],
                    optional: false,
                    owned: false,
                    array_len: None,
                    associated_type: None,
                },
                format!("const {str_c}*"),
            )
        }
        MetaParamKind::ValueSlice(tp) => {
            // &[T] where T crosses by value → pointer to T array + length.
            // The element may be a primitive or a value struct; both resolve to
            // a by-value C type, so the pointer spelling is the same.
            let elem_ref = r.type_ref_from_syn(&tp.rust_type)?;
            let elem_c = ffier_schema::Library::c_type_of_entry(type_registry, &elem_ref.type_name);
            slice_param(
                &p.name.to_string(),
                ffier_schema::TypeRef {
                    ref_kind: ffier_schema::RefKind::None,
                    ..elem_ref
                },
                // `const` qualifies the element, not its pointee: a pointer
                // element is `void* const*`, as the extern's `*const *mut _`.
                if elem_c.ends_with('*') {
                    format!("{elem_c} const*")
                } else {
                    format!("const {elem_c}*")
                },
            )
        }
        MetaParamKind::FixedArray {
            pair: tp,
            access,
            len,
            ref_lifetime,
        } => {
            // One C parameter. The element ref carries the length and the
            // access, so generators emit `T name[N]` in C and `[T; N]`,
            // `&[T; N]` or `&mut [T; N]` in Rust from the same record.
            let mut element = r.type_ref_from_syn(&tp.rust_type)?;
            if type_registry
                .get(&element.type_name)
                .is_some_and(|entry| entry.kind.is_handle())
            {
                return Err(syn::Error::new_spanned(
                    &tp.rust_type,
                    format!(
                        "ffier: array parameter `{}` holds handles; handles cannot be \
                         array elements",
                        p.name
                    ),
                ));
            }
            element.ref_kind = match access {
                ArrayAccess::Owned => ffier_schema::RefKind::None,
                ArrayAccess::Shared => ffier_schema::RefKind::Shared,
                ArrayAccess::Mut => ffier_schema::RefKind::Mut,
            };
            // The borrow's own lifetime, so the client cannot widen it. An
            // elided lifetime stays `None` and elides on the client side too.
            element.ref_lifetime = ref_lifetime.as_ref().map(ToString::to_string);
            element.array_len = Some(*len);
            ffier_schema::ParamType::FixedArray { element }
        }
        MetaParamKind::ImplTrait {
            trait_name,
            trait_lifetime_args,
            lifetime_bounds,
            ref_kind,
            ref_lifetime,
            ..
        } => ffier_schema::ParamType::ImplTrait {
            trait_name: trait_name.clone(),
            type_args: trait_lifetime_args
                .iter()
                .map(|lt| lt.to_string())
                .collect(),
            lifetime_bounds: lifetime_bounds.iter().map(ToString::to_string).collect(),
            ref_kind: match ref_kind {
                crate::meta::ImplTraitRefKind::Value => ffier_schema::RefKind::None,
                crate::meta::ImplTraitRefKind::Ref => ffier_schema::RefKind::Shared,
                crate::meta::ImplTraitRefKind::Mut => ffier_schema::RefKind::Mut,
            },
            ref_lifetime: ref_lifetime.as_ref().map(ToString::to_string),
        },
    };
    Ok(ffier_schema::Param {
        name: p.name.to_string(),
        param_type,
    })
}

fn self_type_ref(meta: &MetaMethod) -> ffier_schema::TypeRef {
    let ref_kind = match meta.receiver {
        MetaReceiver::Ref => ffier_schema::RefKind::Shared,
        MetaReceiver::Mut => ffier_schema::RefKind::Mut,
        MetaReceiver::Value | MetaReceiver::None => ffier_schema::RefKind::None,
    };
    ffier_schema::TypeRef {
        type_name: ffier_schema::SELF_TYPE.to_string(),
        ref_kind,
        ref_lifetime: meta.receiver_lifetime.as_ref().map(ToString::to_string),
        type_args: vec![],
        optional: false,
        owned: false,
        array_len: None,
        associated_type: None,
    }
}

fn convert_return(
    ret: &MetaReturn,
    rust_ret: &syn::Type,
    r: &CTypeResolver,
    self_return: Option<ffier_schema::TypeRef>,
    handle_types: &HashSet<String>,
    value_types: &HashSet<String>,
) -> syn::Result<ffier_schema::Return> {
    // Schema type refs come from the Rust types, not the bridge types. An
    // associated type crosses as an owned handle of the trait it implements.
    let type_ref = |tp: &MetaTypePair| match &tp.associated {
        Some(associated) => Ok(ffier_schema::TypeRef {
            type_name: associated.bound.to_string(),
            ref_kind: ffier_schema::RefKind::None,
            ref_lifetime: None,
            type_args: vec![],
            optional: false,
            owned: false,
            array_len: None,
            associated_type: Some(associated.name.to_string()),
        }),
        None => r.type_ref_from_syn(&tp.rust_type),
    };
    let optional_inner_ref = |tp: &MetaTypePair| {
        let inner = option_inner(&tp.rust_type).expect("optional value is an Option");
        r.type_ref_from_syn(inner)
    };
    Ok(
        match classify_return(ret, rust_ret, handle_types, value_types) {
            ReturnShape::Void => {
                self_return.map_or(ffier_schema::Return::Void, ffier_schema::Return::Value)
            }
            ReturnShape::Never => ffier_schema::Return::Never,
            ReturnShape::ResultNeverOk { err_ident } => ffier_schema::Return::ResultNeverOk {
                err_type: err_ident.to_string(),
            },
            ReturnShape::OptionalValue { tp, .. } => {
                ffier_schema::Return::OptionalValue(optional_inner_ref(tp)?)
            }
            ReturnShape::Value { tp, .. } => ffier_schema::Return::Value(type_ref(tp)?),
            ReturnShape::Result {
                ok,
                err_ident,
                conv,
            } => {
                let ok_ref = match (ok, &conv) {
                    // `Result<Option<ValueStruct>, E>` keeps the value type and
                    // marks it optional; the presence out-param is implied by the
                    // convention.
                    (Some(tp), ResultConv::OptionalValueOutParam { .. }) => {
                        let mut ok_ref = optional_inner_ref(tp)?;
                        ok_ref.optional = true;
                        Some(ok_ref)
                    }
                    (Some(tp), _) => Some(type_ref(tp)?),
                    (None, _) => self_return,
                };
                ffier_schema::Return::Result {
                    ok: ok_ref,
                    err_type: err_ident.to_string(),
                    c_convention: conv.c_convention(),
                }
            }
        },
    )
}
