//! Marshal safe wrapper arguments and results around FFI calls.

use std::fmt::Write;

use ffier_schema::{CResultConvention, Library, ParamType, Return};

use crate::error::find_error_dispatch_fns;
use crate::ffi_traits::TypeRefExt;

const ERR_DECL: &str = "let mut __err: *mut core::ffi::c_void = core::ptr::null_mut();";
const ERR_ARG: &str = "&mut __err as *mut *mut core::ffi::c_void";

/// Emit a safe wrapper body that forwards to `ffi_name`: the symbol's
/// resolution, `receiver_pre` (statements taking the receiver apart), param
/// pre-bindings, the call with `self_arg` (if any) followed by the converted
/// params, and the conversion of the result into the wrapper's return value.
/// `receiver_return` gives the Rust success expression for an annotated
/// receiver return.
///
/// The symbol is resolved before anything gives up ownership (a consumed
/// receiver, an owned fd), so a missing symbol panics while the caller still
/// owns all of it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_call_body(
    out: &mut String,
    ffi_name: &str,
    receiver_pre: Option<&str>,
    self_arg: Option<&str>,
    params: &[ffier_schema::Param],
    ret: &Return,
    indent: &str,
    lib: &Library,
    receiver_return: Option<&str>,
) {
    writeln!(out, "{indent}ffi::{ffi_name}__resolve();").unwrap();
    // Boxing a callback can still panic: it resolves the vtable handle
    // allocator, and an implementor may override the boxing. Box every
    // callback first, while the receiver and every other argument are still
    // owned by the caller; a boxed callback is dropped by its handle if a
    // later one panics. Nothing after this point panics.
    let converted: Vec<_> = params
        .iter()
        .map(|p| (p, crate::conv::lower_arg(p, lib)))
        .collect();
    let is_callback = |p: &ffier_schema::Param| matches!(p.param_type, ParamType::ImplTrait { .. });
    for (_, c) in converted.iter().filter(|(p, _)| is_callback(p)) {
        for pre in &c.pre {
            writeln!(out, "{indent}{pre}").unwrap();
        }
    }
    if let Some(pre) = receiver_pre {
        writeln!(out, "{indent}{pre}").unwrap();
    }
    for (_, c) in converted.iter().filter(|(p, _)| !is_callback(p)) {
        for pre in &c.pre {
            writeln!(out, "{indent}{pre}").unwrap();
        }
    }
    let mut args: Vec<String> = self_arg.map(str::to_string).into_iter().collect();
    for (_, c) in converted {
        args.extend(c.exprs);
    }
    emit_ffi_call_return(
        out,
        ffi_name,
        &args.join(", "),
        ret,
        indent,
        lib,
        receiver_return,
    );
}

/// Emit an FFI call and convert its result into the wrapper's return value.
///
/// This is the only place that knows how each [`Return`] /
/// [`CResultConvention`] pair is decoded on the client side.
fn emit_ffi_call_return(
    out: &mut String,
    ffi_name: &str,
    args_str: &str,
    ret: &Return,
    indent: &str,
    lib: &Library,
    receiver_return: Option<&str>,
) {
    let i = indent;
    // The call expression, with return out-params appended to the args.
    let call = |out_params: &[&str]| -> String {
        let args = std::iter::once(args_str)
            .filter(|a| !a.is_empty())
            .chain(out_params.iter().copied())
            .collect::<Vec<_>>()
            .join(", ");
        format!("ffi::{ffi_name}({args})")
    };
    let err = |err_type: &str| format!("Err(unsafe {{ {err_type}::from_ffi(__r, __err) }})");
    match (ret, receiver_return) {
        (Return::Value(_), Some(receiver_return)) => {
            writeln!(out, "{i}unsafe {{ {} }};", call(&[])).unwrap();
            writeln!(out, "{i}{receiver_return}").unwrap();
        }
        (Return::Result { err_type, .. }, Some(receiver_return)) => {
            writeln!(out, "{i}{ERR_DECL}").unwrap();
            writeln!(out, "{i}let __r = unsafe {{ {} }};", call(&[ERR_ARG])).unwrap();
            writeln!(
                out,
                "{i}if __r == 0 {{ Ok({receiver_return}) }} else {{ {} }}",
                err(err_type)
            )
            .unwrap();
        }
        (Return::Void, _) => {
            writeln!(out, "{i}unsafe {{ {} }}", call(&[])).unwrap();
        }
        // The callee must not return; never manufacture an uninhabited value.
        (Return::Never, _) => {
            writeln!(out, "{i}unsafe {{ {} }};", call(&[])).unwrap();
            writeln!(out, "{i}std::process::abort()").unwrap();
        }
        (Return::Value(tr), None) => {
            writeln!(out, "{i}let __raw = unsafe {{ {} }};", call(&[])).unwrap();
            writeln!(out, "{i}{}", tr.convert_from_c(lib, "__raw")).unwrap();
        }
        (Return::OptionalValue(tr), _) => {
            let value_type = tr.without_optional();
            writeln!(
                out,
                "{i}let mut __out = std::mem::MaybeUninit::<{}>::uninit();",
                value_type.c_repr_static(lib)
            )
            .unwrap();
            writeln!(
                out,
                "{i}let __is_some = unsafe {{ {} }};",
                call(&["__out.as_mut_ptr()"])
            )
            .unwrap();
            writeln!(out, "{i}if __is_some {{").unwrap();
            let value = value_type.convert_from_c(lib, "__out.assume_init()");
            writeln!(out, "{i}    Some({value})").unwrap();
            writeln!(out, "{i}}} else {{").unwrap();
            writeln!(out, "{i}    None").unwrap();
            writeln!(out, "{i}}}").unwrap();
        }
        (
            Return::Result {
                ok: None, err_type, ..
            },
            None,
        )
        | (Return::ResultNeverOk { err_type }, _) => {
            let success = if matches!(ret, Return::ResultNeverOk { .. }) {
                "std::process::abort()"
            } else {
                "Ok(())"
            };
            writeln!(out, "{i}{ERR_DECL}").unwrap();
            writeln!(out, "{i}let __r = unsafe {{ {} }};", call(&[ERR_ARG])).unwrap();
            writeln!(
                out,
                "{i}if __r == 0 {{ {success} }} else {{ {} }}",
                err(err_type)
            )
            .unwrap();
        }
        (
            Return::Result {
                ok: Some(ok_tr),
                err_type,
                c_convention,
            },
            None,
        ) => {
            writeln!(out, "{i}{ERR_DECL}").unwrap();
            match c_convention {
                CResultConvention::HandleOrNull => {
                    // The handle is the return value, NULL on error; the
                    // error code is recovered from the error handle.
                    let (error_result_fn, _) = find_error_dispatch_fns(lib);
                    writeln!(out, "{i}let __raw = unsafe {{ {} }};", call(&[ERR_ARG])).unwrap();
                    writeln!(out, "{i}if !__raw.is_null() {{").unwrap();
                    writeln!(out, "{i}    Ok({})", ok_tr.convert_from_c(lib, "__raw")).unwrap();
                    writeln!(out, "{i}}} else {{").unwrap();
                    writeln!(
                        out,
                        "{i}    let __r = unsafe {{ ffi::{error_result_fn}(__err) }};"
                    )
                    .unwrap();
                    writeln!(out, "{i}    {}", err(err_type)).unwrap();
                    writeln!(out, "{i}}}").unwrap();
                }
                CResultConvention::OutParam => {
                    writeln!(
                        out,
                        "{i}let mut __result = core::mem::MaybeUninit::<{}>::uninit();",
                        ok_tr.c_repr_static(lib)
                    )
                    .unwrap();
                    writeln!(
                        out,
                        "{i}let __r = unsafe {{ {} }};",
                        call(&["__result.as_mut_ptr()", ERR_ARG])
                    )
                    .unwrap();
                    writeln!(out, "{i}if __r == 0 {{").unwrap();
                    let value = ok_tr.convert_from_c(lib, "__result.assume_init()");
                    writeln!(out, "{i}    Ok({value})").unwrap();
                    writeln!(out, "{i}}} else {{").unwrap();
                    writeln!(out, "{i}    {}", err(err_type)).unwrap();
                    writeln!(out, "{i}}}").unwrap();
                }
                CResultConvention::OptionalValueOutParam => {
                    // Presence flag plus a separate value out-param: `Ok(None)`
                    // leaves the value buffer untouched, and errors write only
                    // `err_out`.
                    let value_type = ok_tr.without_optional();
                    writeln!(out, "{i}let mut __result_is_some = false;").unwrap();
                    writeln!(
                        out,
                        "{i}let mut __result = core::mem::MaybeUninit::<{}>::uninit();",
                        value_type.c_repr_static(lib)
                    )
                    .unwrap();
                    writeln!(
                        out,
                        "{i}let __r = unsafe {{ {} }};",
                        call(&[
                            "&mut __result_is_some as *mut bool",
                            "__result.as_mut_ptr()",
                            ERR_ARG
                        ])
                    )
                    .unwrap();
                    writeln!(out, "{i}if __r == 0 {{").unwrap();
                    writeln!(out, "{i}    if __result_is_some {{").unwrap();
                    let value = value_type.convert_from_c(lib, "__result.assume_init()");
                    writeln!(out, "{i}        Ok(Some({value}))").unwrap();
                    writeln!(out, "{i}    }} else {{").unwrap();
                    writeln!(out, "{i}        Ok(None)").unwrap();
                    writeln!(out, "{i}    }}").unwrap();
                    writeln!(out, "{i}}} else {{").unwrap();
                    writeln!(out, "{i}    {}", err(err_type)).unwrap();
                    writeln!(out, "{i}}}").unwrap();
                }
            }
        }
    }
}
