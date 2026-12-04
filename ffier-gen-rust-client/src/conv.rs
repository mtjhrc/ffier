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
    (element.array_element().client_rust_type(), len)
}

/// Lower an argument passed to a library call, for the duration of the call.
pub(crate) fn lower_arg(p: &Param, lib: &Library) -> Converted {
    let name = &p.name;
    match &p.param_type {
        ParamType::Regular(tr) => {
            Converted::expr(erase_lifetime_cast(tr, lib, &tr.convert_into_c(lib, name)))
        }
        ParamType::Slice { element, .. } => {
            if element.ref_kind == RefKind::None {
                // A slice of values: reinterpreted, not converted, so
                // `FfiTransparent` is what permits it.
                let tok = ffi_traits::token(element, lib);
                let elem = element.client_rust_type();
                let ptr = format!("::ffier_rt::ffier_slice_c::<{tok}, {elem}>({name}).as_ptr()");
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
            let binding = format!("__ffi_{name}");
            Converted {
                pre: vec![format!(
                    "let {binding}: Vec<_> = {name}.iter().map(|s| {}).collect();",
                    element.convert_into_c(lib, "*s"),
                )],
                exprs: vec![format!("{binding}.as_ptr()"), format!("{binding}.len()")],
            }
        }
        // A callback handle owns the boxed callback (or, borrowed, guards it)
        // until the call; an owned one hands its handle over only there.
        ParamType::ImplTrait { ref_kind, .. } => {
            let (method, release) = match ref_kind {
                RefKind::None => ("__into_callback_handle", "into_raw"),
                RefKind::Shared => ("__borrow_callback_handle", "as_raw"),
                RefKind::Mut => ("__borrow_callback_handle_mut", "as_raw"),
            };
            let binding = format!("__ffi_{name}");
            Converted {
                pre: vec![format!("let {binding} = {name}.{method}();")],
                exprs: vec![format!("{binding}.{release}()")],
            }
        }
        // An array lowers to the element pointer. A borrowed one is
        // reinterpreted, so the layout proof inside the helper is what permits
        // it; an owned one is converted first and the C copy kept alive for the
        // call, while the library takes ownership of every element.
        ParamType::FixedArray { element } => {
            let (elem, len) = fixed_array_types(element);
            let tok = ffi_traits::token(element, lib);
            // As for a slice, the extern spells a lifetime-bearing element
            // `'static`; the array is only borrowed or read for the call.
            let erase = |ptr: String, mutable: bool| {
                if !needs_lifetime_erase(&element.array_element(), lib) {
                    ptr
                } else if mutable {
                    format!("{ptr} as *mut _")
                } else {
                    format!("{ptr} as *const _")
                }
            };
            match element.ref_kind {
                RefKind::None => {
                    let binding = format!("__ffi_{name}");
                    Converted {
                        pre: vec![format!(
                            "let {binding} = ::ffier_rt::ffier_array_into_c::<{tok}, {elem}, {len}>({name});"
                        )],
                        exprs: vec![erase(format!("{binding}.as_ptr()"), false)],
                    }
                }
                RefKind::Shared => Converted::expr(erase(
                    format!("::ffier_rt::ffier_array_ptr::<{tok}, {elem}, {len}>({name})"),
                    false,
                )),
                RefKind::Mut => Converted::expr(erase(
                    format!("::ffier_rt::ffier_array_ptr_mut::<{tok}, {elem}, {len}>({name})"),
                    true,
                )),
            }
        }
    }
}

/// Lift a parameter a trampoline received from C. Params are named after
/// the schema's C params (see `abi::push_extern_params`).
pub(crate) fn lift_param(p: &Param, lib: &Library) -> Converted {
    let name = &p.name;
    // The extern spells a lifetime-bearing value struct `'static`, and a
    // mutable borrow is invariant: cast the pointer to the callback's own
    // lifetime, which only shortens it.
    let unerase_mut = |tr: &TypeRef| {
        if tr.ref_kind == RefKind::Mut && needs_lifetime_erase(&tr.array_element(), lib) {
            format!("{name} as *mut _")
        } else {
            name.clone()
        }
    };
    match &p.param_type {
        ParamType::Regular(tr) => Converted::expr(tr.convert_from_c(lib, &unerase_mut(tr))),
        // The raw callback handle is passed through.
        ParamType::ImplTrait { .. } => Converted::expr(name.clone()),
        // An array arrives as an element pointer. A borrowed one is
        // reconstituted in place at the schema length; an owned one is
        // converted element by element, and the callback owns every element.
        ParamType::FixedArray { element } => {
            let (elem, len) = fixed_array_types(element);
            let tok = ffi_traits::token(element, lib);
            let helper = match element.ref_kind {
                RefKind::None => "ffier_array_from_c",
                RefKind::Shared => "ffier_array_ref",
                RefKind::Mut => "ffier_array_ref_mut",
            };
            let ptr = unerase_mut(element);
            Converted::expr(format!(
                "unsafe {{ ::ffier_rt::{helper}::<{tok}, {elem}, {len}>({ptr}) }}"
            ))
        }
        ParamType::Slice { element, c_params } => {
            let [ptr, len] = c_params.as_slice() else {
                panic!("slice param `{name}` must expand to pointer + length");
            };
            let (ptr, len) = (&ptr.name, &len.name);
            let binding = format!("__slice_{name}");
            let elem_ty = element.client_rust_type();
            let slice = format!(
                "if {len} == 0 {{ &[] }} else {{ unsafe {{ core::slice::from_raw_parts({ptr}, {len}) }} }}"
            );
            if element.ref_kind == RefKind::None {
                // The C array is reinterpreted as the Rust slice.
                let tok = ffi_traits::token(element, lib);
                Converted {
                    pre: vec![
                        format!("let {binding}_c = {slice};"),
                        format!(
                            "let {binding}: &[{elem_ty}] = unsafe {{ ::ffier_rt::ffier_slice_rust::<{tok}, {elem_ty}>({binding}_c) }};"
                        ),
                    ],
                    exprs: vec![binding],
                }
            } else {
                // Ref elements: convert each C value back.
                Converted {
                    pre: vec![format!(
                        "let {binding}: Vec<{elem_ty}> = ({slice}).iter().map(|v| {}).collect();",
                        element.convert_from_c(lib, "*v")
                    )],
                    exprs: vec![format!("&{binding}")],
                }
            }
        }
    }
}
