//! Convert arguments for generated library calls and parameters for Rust
//! callback trampolines. Both use the type's C conversion for ordinary
//! values and handle slices and call-scoped borrows here.

use ffier_schema::{Library, Param, ParamType, RefKind};

use crate::ffi_traits::TypeRefExt;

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

/// Lower an argument passed to a library call, for the duration of the call.
pub(crate) fn lower_arg(p: &Param, lib: &Library) -> Converted {
    let name = &p.name;
    match &p.param_type {
        ParamType::Regular(tr) => Converted::expr(tr.convert_into_c(lib, name)),
        ParamType::Slice { element, .. } => {
            if element.ref_kind == RefKind::None {
                // Primitives are layout-compatible with their CRepr.
                return Converted {
                    pre: Vec::new(),
                    exprs: vec![format!("{name}.as_ptr()"), format!("{name}.len()")],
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
    }
}

/// Lift a parameter a trampoline received from C. Params are named after
/// the schema's C params (see `abi::push_extern_params`).
pub(crate) fn lift_param(p: &Param, lib: &Library) -> Converted {
    let name = &p.name;
    match &p.param_type {
        ParamType::Regular(tr) => Converted::expr(tr.convert_from_c(lib, name)),
        // The raw callback handle is passed through.
        ParamType::ImplTrait { .. } => Converted::expr(name.clone()),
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
                // Primitives: the C array is the slice.
                Converted {
                    pre: vec![format!("let {binding}: &[{elem_ty}] = {slice};")],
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
