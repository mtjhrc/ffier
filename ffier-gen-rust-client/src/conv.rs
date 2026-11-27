//! Convert arguments for generated library calls and parameters for Rust
//! callback trampolines. Both use the type's C conversion for ordinary
//! values and handle slices and call-scoped borrows here.

use ffier_schema::{Library, Param, ParamType, RefKind, TypeRef};

use crate::ffi_traits::{self, TypeRefExt};

/// Statements to emit before the call, and the converted expressions.
#[derive(Default)]
pub(crate) struct Converted {
    pub(crate) pre: Vec<String>,
    /// One expression per C value (a slice lowers to pointer and length).
    pub(crate) exprs: Vec<String>,
}

impl Converted {
    fn expr(expr: String) -> Self {
        Self {
            pre: Vec::new(),
            exprs: vec![expr],
        }
    }
}

/// A `&Handle` / `&mut Handle`: the client wrapper lends the pointer it
/// holds. Returns the token of the handle's impls.
fn borrowed_handle(tr: &TypeRef, lib: &Library) -> Option<String> {
    let is_handle = lib
        .type_entry(&tr.type_name)
        .is_some_and(|e| e.kind.is_handle());
    (tr.ref_kind != RefKind::None && is_handle).then(|| ffi_traits::token(tr, lib))
}

/// Cast an argument whose lifetime the extern erases.
///
/// The extern declaration spells every lifetime `'static`, which is what lets
/// one declaration serve every call. An argument borrowing from the caller does
/// not satisfy that, so its pointer is cast at the call instead — the extern only
/// forwards it. The cast keeps the argument's mutability, since `*const` and
/// `*mut` are not interchangeable.
fn needs_lifetime_erase(tr: &TypeRef, lib: &Library) -> bool {
    lib.is_value_struct(&tr.type_name)
        && lib
            .type_entry(&tr.type_name)
            .is_some_and(|e| !e.lifetime_params.is_empty())
}

fn erase_lifetime_cast(tr: &TypeRef, lib: &Library, expr: &str) -> String {
    // Only a lifetime-bearing value struct needs this: everything else either
    // has no lifetime or is already `'static`.
    if !needs_lifetime_erase(tr, lib) {
        return expr.to_string();
    }
    match tr.ref_kind {
        // A borrow loses its lifetime in the pointer type.
        RefKind::Mut => format!("{expr} as *mut _"),
        RefKind::Shared => format!("{expr} as *const _"),
        // By value the extern names `T<'static>` and the conversion yields
        // `T<'a>`. The layout is identical and the callee only borrows it for
        // the call, so erasing the lifetime is a reinterpretation, not a
        // conversion.
        // Spelled out rather than inferred: clippy requires both sides, and
        // naming them documents exactly what the erasure is.
        RefKind::None => format!(
            "core::mem::transmute::<{}, {}>({expr})",
            tr.to_rust_type(),
            tr.to_rust_type_static()
        ),
    }
}

/// The Rust element type and length of a fixed-size array parameter, read from
/// its schema element.
fn fixed_array_types(element: &TypeRef) -> (String, usize) {
    let len = element
        .array_len
        .expect("fixed array element carries its length");
    (element.array_element().to_rust_type(), len)
}

/// Lower an argument passed to a library call, for the duration of the call.
pub(crate) fn lower_arg(p: &Param, lib: &Library) -> Converted {
    let name = &p.name;
    match &p.param_type {
        // `as_handle` keeps the borrow's lifetime; `into_c` would let the
        // pointer escape it.
        ParamType::Regular(tr) => Converted::expr(match borrowed_handle(tr, lib) {
            Some(tok) => format!("ffier::ClientHandle::<{tok}>::as_handle({name})"),
            None => erase_lifetime_cast(tr, lib, &tr.convert_into_c(lib, name)),
        }),
        ParamType::Slice { element, .. } => {
            if element.ref_kind == RefKind::None {
                // A slice of values: reinterpreted, not converted, so
                // `FfiTransparent` is what permits it.
                let tok = ffi_traits::token(element, lib);
                let elem = element.to_rust_type();
                let ptr = format!("ffier::ffier_slice_c::<{tok}, {elem}>({name}).as_ptr()");
                // The extern spells the element's lifetime `'static`; the slice
                // is only borrowed for the call.
                let ptr = if needs_lifetime_erase(element, lib) {
                    format!("{ptr} as *const _")
                } else {
                    ptr
                };
                return Converted {
                    pre: Vec::new(),
                    exprs: vec![ptr, format!("{name}.len()")],
                };
            }
            // Ref elements (strings): convert each into a C array.
            let tok = ffi_traits::token(element, lib);
            let elem_ty = element.to_rust_type();
            let binding = format!("__ffi_{name}");
            Converted {
                pre: vec![format!(
                    "let {binding}: Vec<{}> = {name}.iter().map(|s| {}).collect();",
                    ffi_traits::c_repr(&elem_ty, &tok),
                    ffi_traits::into_c(&elem_ty, &tok, "*s"),
                )],
                exprs: vec![format!("{binding}.as_ptr()"), format!("{binding}.len()")],
            }
        }
        // An owned callback transfers its handle; a borrowed one keeps a
        // guard alive for the call.
        ParamType::ImplTrait { ref_kind, .. } => {
            let method = match ref_kind {
                RefKind::None => {
                    return Converted::expr(format!("{name}.__into_callback_handle().into_raw()"));
                }
                RefKind::Shared => "__borrow_callback_handle",
                RefKind::Mut => "__borrow_callback_handle_mut",
            };
            let binding = format!("__ffi_{name}");
            Converted {
                pre: vec![format!("let {binding} = {name}.{method}();")],
                exprs: vec![format!("{binding}.as_raw()")],
            }
        }
        // A borrowed fixed-size array lowers to the element pointer. The
        // layout proof inside the helper makes this a reinterpretation rather
        // than a conversion.
        ParamType::FixedArray { element } => {
            let (elem, len) = fixed_array_types(element);
            let tok = ffi_traits::token(element, lib);
            let convert = if element.ref_kind == RefKind::Mut {
                format!("ffier::ffier_array_ptr_mut::<{tok}, {elem}, {len}>({name})")
            } else {
                format!("ffier::ffier_array_ptr::<{tok}, {elem}, {len}>({name})")
            };
            Converted::expr(convert)
        }
    }
}

/// Lift a parameter a trampoline received from C. Params are named after
/// the schema's C params (see `abi::push_extern_params`).
pub(crate) fn lift_param(p: &Param, lib: &Library) -> Converted {
    let name = &p.name;
    match &p.param_type {
        ParamType::Regular(tr) => Converted::expr(match borrowed_handle(tr, lib) {
            Some(_) => format!(
                "compile_error!(\"ffier: Rust callbacks cannot receive a borrowed handle `{}` yet\")",
                tr.type_name
            ),
            None => format!("unsafe {{ {} }}", tr.convert_from_c(lib, name)),
        }),
        // The raw callback handle is passed through.
        ParamType::ImplTrait { .. } => Converted::expr(name.clone()),
        // A fixed-size array arrives as an element pointer; the array is
        // reconstituted at the schema length, no per-element work.
        ParamType::FixedArray { element } => {
            let (elem, len) = fixed_array_types(element);
            let tok = ffi_traits::token(element, lib);
            let lift = if element.ref_kind == RefKind::Mut {
                format!("unsafe {{ ffier::ffier_array_ref_mut::<{tok}, {elem}, {len}>({name}) }}")
            } else {
                format!("unsafe {{ ffier::ffier_array_ref::<{tok}, {elem}, {len}>({name}) }}")
            };
            Converted::expr(lift)
        }
        ParamType::Slice { element, c_params } => {
            let [ptr, len] = c_params.as_slice() else {
                panic!("slice param `{name}` must expand to pointer + length");
            };
            let (ptr, len) = (&ptr.name, &len.name);
            let binding = format!("__slice_{name}");
            let elem_ty = element.to_rust_type();
            let slice = format!(
                "if {len} == 0 {{ &[] }} else {{ unsafe {{ core::slice::from_raw_parts({ptr}, {len}) }} }}"
            );
            if element.ref_kind == RefKind::None {
                // The C array is reinterpreted as the Rust slice.
                let tok = ffi_traits::token(element, lib);
                Converted {
                    pre: vec![format!(
                        "let {binding}: &[{elem_ty}] = ffier::ffier_slice_rust::<{tok}, {elem_ty}>({slice});"
                    )],
                    exprs: vec![binding],
                }
            } else {
                // Ref elements: convert each C value back.
                Converted {
                    pre: vec![format!(
                        "let {binding}: Vec<{elem_ty}> = ({slice}).iter().map(|v| unsafe {{ {} }}).collect();",
                        element.convert_from_c(lib, "*v")
                    )],
                    exprs: vec![format!("&{binding}")],
                }
            }
        }
    }
}
