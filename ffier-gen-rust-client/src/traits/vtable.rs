//! Emit callback vtable layouts and Rust trampoline constructors.

use std::collections::HashMap;
use std::fmt::Write;

use ffier_schema::{ImplementableTrait, Library, Method, Receiver, Return};

use crate::abi::{ParamNames, push_extern_params, push_return_and_out_params};
use crate::cfg::{emit_cfg_attr, uncovered_guard};
use crate::ffi_traits::TypeRefExt;

pub(super) fn emit_vtable_struct(
    out: &mut String,
    tr: &ImplementableTrait,
    lib: &Library,
    vtable_name: &str,
) {
    emit_cfg_attr(out, tr.cfg.as_ref());
    writeln!(out, "#[repr(C)]").unwrap();
    writeln!(out, "pub struct {vtable_name} {{").unwrap();
    writeln!(
        out,
        "    /// Number of virtual method slots (excluding drop), including reserved gaps."
    )
    .unwrap();
    writeln!(out, "    pub _num_slots: u16,").unwrap();
    writeln!(out, "    /// Reserved for future use; initialize to zero.").unwrap();
    writeln!(out, "    pub _reserved1: u16,").unwrap();
    writeln!(out, "    /// Reserved for future use; initialize to zero.").unwrap();
    writeln!(out, "    pub _reserved2: u32,").unwrap();
    writeln!(
        out,
        "    pub drop: Option<unsafe extern \"C\" fn(*mut core::ffi::c_void)>,"
    )
    .unwrap();

    let mut methods_by_index: HashMap<usize, Vec<&Method>> = HashMap::new();
    for m in &tr.methods {
        if let Some(td) = &m.trait_definition {
            methods_by_index.entry(td.index).or_default().push(m);
        }
    }

    for slot in 0..tr.num_slots {
        let Some(variants) = methods_by_index.get(&slot) else {
            writeln!(
                out,
                "    pub __reserved_{slot}: Option<unsafe extern \"C\" fn()>,"
            )
            .unwrap();
            continue;
        };
        for m in variants {
            emit_cfg_attr(out, m.cfg.as_ref());
            let mut params = vec!["*mut core::ffi::c_void".to_string()];
            push_extern_params(&m.params, &mut params, lib, ParamNames::TypesOnly);
            let ret = push_return_and_out_params(&m.ret, &mut params, lib, ParamNames::TypesOnly);
            let params_str = params.join(", ");
            writeln!(
                out,
                "    pub {}: Option<unsafe extern \"C\" fn({params_str}){ret}>,",
                m.name
            )
            .unwrap();
        }
        // Keep the slot filled wherever no variant applies, so later slots keep
        // their offsets.
        if let Some(guard) = uncovered_guard(variants.iter().map(|m| m.cfg.as_ref())) {
            writeln!(out, "#[cfg({guard})]").unwrap();
            writeln!(
                out,
                "    pub __reserved_{slot}: Option<unsafe extern \"C\" fn()>,"
            )
            .unwrap();
        }
    }
    writeln!(out, "}}").unwrap();
    writeln!(out).unwrap();
}

pub(super) fn emit_vtable_constructor(out: &mut String, tr: &ImplementableTrait, lib: &Library) {
    let vtable_name = &tr.vtable_struct_name;
    let num_slots = u16::try_from(tr.num_slots).expect("num_slots exceeds u16::MAX");

    writeln!(out, "        &ffi::{vtable_name} {{").unwrap();
    writeln!(out, "            _num_slots: {num_slots},").unwrap();
    writeln!(out, "            _reserved1: 0,").unwrap();
    writeln!(out, "            _reserved2: 0,").unwrap();

    // drop trampoline
    writeln!(out, "            drop: Some({{").unwrap();
    writeln!(out, "                unsafe extern \"C\" fn __drop_trampoline<__T>(__ud: *mut core::ffi::c_void) {{").unwrap();
    writeln!(
        out,
        "                    unsafe {{ drop(Box::from_raw(__ud as *mut __T)) }};"
    )
    .unwrap();
    writeln!(out, "                }}").unwrap();
    writeln!(out, "                __drop_trampoline::<__T>").unwrap();
    writeln!(out, "            }}),").unwrap();

    let mut methods_by_index: HashMap<usize, Vec<&Method>> = HashMap::new();
    for m in &tr.methods {
        if let Some(td) = &m.trait_definition {
            methods_by_index.entry(td.index).or_default().push(m);
        }
    }

    for slot in 0..tr.num_slots {
        let Some(variants) = methods_by_index.get(&slot) else {
            writeln!(out, "            __reserved_{slot}: None,").unwrap();
            continue;
        };
        for m in variants {
            emit_cfg_attr(out, m.cfg.as_ref());
            let is_mut = m.receiver == Receiver::Mut;
            let borrow = if is_mut { "&mut *" } else { "&*" };

            // Build trampoline params — same convention as vtable struct field
            let mut tramp_params = vec!["__ud: *mut core::ffi::c_void".to_string()];
            push_extern_params(&m.params, &mut tramp_params, lib, ParamNames::Named);
            let ret = push_return_and_out_params(&m.ret, &mut tramp_params, lib, ParamNames::Named);
            let tramp_params_str = tramp_params.join(", ");
            let method_lifetimes = m
                .method_lifetimes
                .iter()
                .map(|lt| format!("'{lt}, "))
                .collect::<String>();
            // The erased receiver pointer is borrowed for the lifetime required
            // by the Rust method, so its concrete value must outlive that borrow.
            let receiver_bound = m
                .receiver_lifetime
                .as_ref()
                .map(|lt| format!(" + '{lt}"))
                .unwrap_or_default();

            writeln!(out, "            {}: Some({{", m.name).unwrap();
            if !m.method_lifetimes.is_empty() {
                writeln!(
                    out,
                    "                #[allow(clippy::extra_unused_lifetimes)]"
                )
                .unwrap();
            }
            writeln!(
                out,
                "                unsafe extern \"C\" fn __trampoline<{method_lifetimes}__T: {}{receiver_bound}>(",
                tr.name
            )
            .unwrap();
            writeln!(out, "                    {tramp_params_str},").unwrap();
            writeln!(out, "                ){ret} {{").unwrap();

            let cast = if is_mut {
                "__ud as *mut __T"
            } else {
                "__ud as *const __T"
            };
            writeln!(
                out,
                "                    let __val = unsafe {{ {borrow}({cast}) }};"
            )
            .unwrap();

            // Build call args
            let mut call_args = Vec::new();
            for p in &m.params {
                let converted = crate::conv::lift_param(p, lib);
                for pre in converted.pre {
                    writeln!(out, "                    {pre}").unwrap();
                }
                call_args.extend(converted.exprs);
            }
            let call_str = call_args.join(", ");
            let call = format!("__val.{}({call_str})", m.name);
            match m.ret {
                Return::Void | Return::Never => {
                    writeln!(out, "                    {call};").unwrap()
                }
                _ => writeln!(out, "                    let __result = {call};").unwrap(),
            }

            match &m.ret {
                Return::Void | Return::Never => {}
                // Only the error is marshalled. A success would violate the contract.
                Return::ResultNeverOk { .. } => {
                    writeln!(out, "                    match __result.err() {{").unwrap();
                    writeln!(
                        out,
                        "                        None => std::process::abort(),"
                    )
                    .unwrap();
                    emit_packed_error_arm(out, "Some(__e)");
                    writeln!(out, "                    }}").unwrap();
                }
                Return::OptionalValue(tr) => {
                    let ty_ref = tr.without_optional();
                    writeln!(out, "                    match __result {{").unwrap();
                    writeln!(out, "                        Some(__value) => {{").unwrap();
                    writeln!(
                        out,
                        "                            unsafe {{ result.write({}) }};",
                        ty_ref.convert_into_c(lib, "__value")
                    )
                    .unwrap();
                    writeln!(out, "                            true").unwrap();
                    writeln!(out, "                        }}").unwrap();
                    writeln!(out, "                        None => false,").unwrap();
                    writeln!(out, "                    }}").unwrap();
                }
                Return::Value(tr) => {
                    writeln!(
                        out,
                        "                    {}",
                        tr.convert_into_c(lib, "__result")
                    )
                    .unwrap();
                }
                Return::Result {
                    ok, c_convention, ..
                } => {
                    use ffier_schema::CResultConvention;
                    writeln!(out, "                    match __result {{").unwrap();
                    match c_convention {
                        CResultConvention::HandleOrNull => {
                            match ok {
                                Some(ok_tr) => {
                                    writeln!(
                                        out,
                                        "                        Ok(__ok) => {},",
                                        ok_tr.convert_into_c(lib, "__ok")
                                    )
                                    .unwrap();
                                }
                                None => {
                                    writeln!(
                                        out,
                                        "                        Ok(()) => core::ptr::null_mut(),"
                                    )
                                    .unwrap();
                                }
                            }
                            writeln!(out, "                        Err(__e) => {{").unwrap();
                            writeln!(out, "                            if !err_out.is_null() {{")
                                .unwrap();
                            writeln!(
                                out,
                                "                                let (_, __handle) = __e.into_ffi();"
                            )
                            .unwrap();
                            writeln!(
                                out,
                                "                                unsafe {{ *err_out = __handle }};"
                            )
                            .unwrap();
                            writeln!(out, "                            }}").unwrap();
                            writeln!(out, "                            core::ptr::null_mut()")
                                .unwrap();
                            writeln!(out, "                        }}").unwrap();
                        }
                        CResultConvention::OutParam => {
                            match ok {
                                Some(ok_tr) => {
                                    writeln!(out, "                        Ok(__ok) => {{")
                                        .unwrap();
                                    writeln!(out, "                            unsafe {{ result.write({}) }};", ok_tr.convert_into_c(lib, "__ok")).unwrap();
                                    writeln!(
                                        out,
                                        "                            0 // FFIER_RESULT_SUCCESS"
                                    )
                                    .unwrap();
                                    writeln!(out, "                        }}").unwrap();
                                }
                                None => {
                                    writeln!(out, "                        Ok(()) => 0, // FFIER_RESULT_SUCCESS").unwrap();
                                }
                            }
                            emit_packed_error_arm(out, "Err(__e)");
                        }
                        CResultConvention::OptionalValueOutParam => {
                            let ok_tr = ok
                                .as_ref()
                                .expect("OptionalValueOutParam requires an ok type");
                            let ty_ref = ok_tr.without_optional();
                            writeln!(out, "                        Ok(Some(__ok)) => {{").unwrap();
                            writeln!(out, "                            unsafe {{").unwrap();
                            writeln!(
                                out,
                                "                                result_is_some.write(true);"
                            )
                            .unwrap();
                            writeln!(
                                out,
                                "                                result.write({});",
                                ty_ref.convert_into_c(lib, "__ok")
                            )
                            .unwrap();
                            writeln!(out, "                            }}").unwrap();
                            writeln!(out, "                            0 // FFIER_RESULT_SUCCESS")
                                .unwrap();
                            writeln!(out, "                        }}").unwrap();
                            writeln!(out, "                        Ok(None) => {{").unwrap();
                            writeln!(out, "                            unsafe {{ result_is_some.write(false) }};").unwrap();
                            writeln!(out, "                            0 // FFIER_RESULT_SUCCESS")
                                .unwrap();
                            writeln!(out, "                        }}").unwrap();
                            emit_packed_error_arm(out, "Err(__e)");
                        }
                    }
                    writeln!(out, "                    }}").unwrap();
                }
            }

            writeln!(out, "                }}").unwrap();
            writeln!(out, "                __trampoline::<__T>").unwrap();
            writeln!(out, "            }}),").unwrap();
        }
        // Keep the slot filled wherever no variant applies, so later slots keep
        // their offsets.
        if let Some(guard) = uncovered_guard(variants.iter().map(|m| m.cfg.as_ref())) {
            writeln!(out, "#[cfg({guard})]").unwrap();
            writeln!(out, "            __reserved_{slot}: None,").unwrap();
        }
    }

    writeln!(out, "        }}").unwrap();
}

fn emit_packed_error_arm(out: &mut String, pattern: &str) {
    writeln!(out, "                        {pattern} => {{").unwrap();
    writeln!(out, "                            if err_out.is_null() {{").unwrap();
    writeln!(out, "                                __e.ffi_result_of()").unwrap();
    writeln!(out, "                            }} else {{").unwrap();
    writeln!(
        out,
        "                                let (__code, __handle) = __e.into_ffi();"
    )
    .unwrap();
    writeln!(
        out,
        "                                unsafe {{ *err_out = __handle }};"
    )
    .unwrap();
    writeln!(out, "                                __code").unwrap();
    writeln!(out, "                            }}").unwrap();
    writeln!(out, "                        }}").unwrap();
}
