//! Emit traits that support callback vtables and default dispatch.

use std::fmt::Write;

use ffier_schema::{ImplementableTrait, Library, Method};

use crate::calls::emit_call_body;
use crate::cfg::emit_cfg_attr;
use crate::ffi::{ExternFn, RawBindings, emit_extern_fns, extern_fn, extern_fn_from_dispatch};
use crate::ffi_traits::into_vtable_fn;
use crate::signature::build_trait_method_sig;

use super::vtable::{emit_vtable_constructor, emit_vtable_struct};

pub(crate) fn emit_implementable_trait(
    out: &mut String,
    tr: &ImplementableTrait,
    lib: &Library,
    raw: &mut RawBindings,
) {
    let entry = lib.type_entry(&tr.name).unwrap();
    let type_tag = entry.type_tag.unwrap();
    let vtable_name = &tr.vtable_struct_name;
    // Trait definition
    let bounds = tr
        .thread_safety
        .rust_bounds()
        .collect::<Vec<_>>()
        .join(" + ");
    let bounds = if bounds.is_empty() {
        String::new()
    } else {
        format!(": {bounds}")
    };
    emit_cfg_attr(out, tr.cfg.as_ref());
    writeln!(out, "pub trait {}{bounds} {{", tr.name).unwrap();
    for associated in &tr.associated_types {
        let lifetime = if associated.requires_static {
            " + 'static"
        } else {
            ""
        };
        emit_cfg_attr(out, associated.cfg.as_ref());
        writeln!(
            out,
            "    type {}: {}{lifetime};",
            associated.name, associated.bound
        )
        .unwrap();
    }
    for m in &tr.methods {
        let Some(td) = &m.trait_definition else {
            continue;
        };

        emit_cfg_attr(out, m.cfg.as_ref());
        let method_sig = build_trait_method_sig(m, lib);

        if td.has_default {
            // Default impl via self-dispatch
            writeln!(out, "    {method_sig} where Self: Sized {{").unwrap();
            emit_default_dispatch_body(out, m, lib, tr, type_tag, td.index);
            writeln!(out, "    }}").unwrap();
        } else {
            writeln!(out, "    {method_sig};").unwrap();
        }
    }

    // Raw transfers cannot encode callback lifetimes.
    writeln!(out, "    /// # Safety").unwrap();
    writeln!(out, "    /// Callee must destroy this handle exactly once before any borrowed callback data expires.").unwrap();
    writeln!(out, "    #[doc(hidden)]").unwrap();
    writeln!(
        out,
        "    unsafe fn __into_raw_handle(self) -> *mut core::ffi::c_void where Self: Sized {{"
    )
    .unwrap();
    writeln!(
        out,
        "        unsafe {{ self.__into_callback_handle().into_raw() }}"
    )
    .unwrap();
    writeln!(out, "    }}").unwrap();

    emit_callback_handle_methods(
        out,
        Some((type_tag, tr.name.as_str(), vtable_name)),
        &lib.prefix,
        &tr.destroy_ffi_name,
    );

    writeln!(out, "}}").unwrap();
    writeln!(out).unwrap();

    // Vtable struct
    emit_vtable_struct(&mut raw.declarations, tr, lib, vtable_name);
    emit_cfg_attr(out, tr.cfg.as_ref());
    writeln!(out, "#[allow(non_snake_case)]").unwrap();
    writeln!(
        out,
        "fn __ffier_vtable_{}<__T: {}>() -> &'static ffi::{vtable_name} {{",
        tr.name, tr.name
    )
    .unwrap();
    emit_vtable_constructor(out, tr, lib);
    writeln!(out, "}}").unwrap();

    let is_associated_bound = lib
        .traits
        .iter()
        .flat_map(|t| &t.associated_types)
        .any(|associated| associated.bound == tr.name);
    if is_associated_bound {
        emit_cfg_attr(out, tr.cfg.as_ref());
        writeln!(out, "#[allow(non_snake_case)]").unwrap();
        writeln!(
            out,
            "fn {}<__T: {}>(value: __T) -> *mut core::ffi::c_void {{",
            into_vtable_fn(&tr.name),
            tr.name
        )
        .unwrap();
        writeln!(out, "    let vtable = __ffier_vtable_{}::<__T>() as *const ffi::{vtable_name} as *const core::ffi::c_void;", tr.name).unwrap();
        writeln!(
            out,
            "    let user_data = Box::into_raw(Box::new(value)) as *const core::ffi::c_void;"
        )
        .unwrap();
        writeln!(
            out,
            "    unsafe {{ ffi::{}_vtable_handle_new({type_tag}, vtable, user_data) }}",
            lib.prefix
        )
        .unwrap();
        writeln!(out, "}}").unwrap();
    }

    // Self-dispatch externs for defaulted methods
    let default_fns: Vec<ExternFn> = tr
        .methods
        .iter()
        .filter_map(|m| {
            let td = m.trait_definition.as_ref()?;
            if !td.has_default {
                return None;
            }
            Some(extern_fn_from_dispatch(m.required_ffi_name(), m, lib))
        })
        .collect();
    if !default_fns.is_empty() {
        emit_extern_fns(raw, &default_fns, tr.cfg.as_ref());
    }
    emit_extern_fns(
        raw,
        &[extern_fn(
            &tr.destroy_ffi_name,
            vec!["handle: *mut core::ffi::c_void".to_string()],
            String::new(),
        )],
        tr.cfg.as_ref(),
    );
}

/// Keep raw extraction unsafe; safe handles carry the value's borrow lifetime.
pub(super) fn emit_callback_handle_methods(
    out: &mut String,
    vtable: Option<(u32, &str, &str)>,
    prefix: &str,
    destroy_fn: &str,
) {
    writeln!(out, "    #[doc(hidden)]").unwrap();
    if let Some((type_tag, trait_name, vtable_name)) = vtable {
        writeln!(out, "    fn __into_callback_handle(self) -> ::ffier_rt::CallbackHandle<Box<Self>> where Self: Sized {{").unwrap();
        writeln!(
            out,
            "        unsafe fn destroy(raw: *mut core::ffi::c_void) {{"
        )
        .unwrap();
        writeln!(out, "        unsafe {{ ffi::{destroy_fn}(raw) }};").unwrap();
        writeln!(out, "        }}").unwrap();
        // Resolve the constructor, and the destructor the returned handle
        // calls when dropped, before the box is released: a missing symbol
        // then panics while `self` is still owned and dropped normally, and
        // dropping the handle while unwinding cannot panic again.
        writeln!(out, "        ffi::{prefix}_vtable_handle_new__resolve();").unwrap();
        writeln!(out, "        ffi::{destroy_fn}__resolve();").unwrap();
        writeln!(out, "        let value = ::ffier_rt::VtableHandle {{ vtable_ptr: __ffier_vtable_{trait_name}::<Self>() as *const ffi::{vtable_name} as *const core::ffi::c_void, user_data: Box::into_raw(Box::new(self)) as *const core::ffi::c_void }};").unwrap();
        writeln!(out, "        unsafe {{ ::ffier_rt::CallbackHandle::from_raw(ffi::{prefix}_vtable_handle_new({type_tag}, value.vtable_ptr, value.user_data), destroy) }}").unwrap();
        writeln!(out, "    }}").unwrap();
    } else {
        writeln!(out, "    fn __into_callback_handle(self) -> ::ffier_rt::CallbackHandle<Box<Self>> where Self: Sized;").unwrap();
    }
    for (method, reference) in [
        ("__borrow_callback_handle", "&self"),
        ("__borrow_callback_handle_mut", "&mut self"),
    ] {
        let borrowed = if reference == "&mut self" {
            "&mut Self"
        } else {
            "&Self"
        };
        writeln!(out, "    #[doc(hidden)]").unwrap();
        if let Some((type_tag, trait_name, vtable_name)) = vtable {
            let pointer = if reference == "&mut self" {
                "self as *mut Self"
            } else {
                "self as *const Self"
            };
            writeln!(
                out,
                "    fn {method}({reference}) -> ::ffier_rt::CallbackHandle<{borrowed}> where Self: Sized {{"
            )
            .unwrap();
            writeln!(out, "        let value = ::ffier_rt::VtableHandle {{ vtable_ptr: __ffier_vtable_{trait_name}::<Self>() as *const ffi::{vtable_name} as *const core::ffi::c_void, user_data: {pointer} as *const core::ffi::c_void }};").unwrap();
            // The borrowed shell belongs to this client, so allocate and free
            // it here. Its metadata forbids consuming it inside the library.
            // Never run the callback drop: user_data only borrows Self.
            writeln!(out, "        unsafe fn destroy(raw: *mut core::ffi::c_void) {{ unsafe {{ drop(Box::from_raw(raw as *mut ::ffier_rt::FfierHandle<::ffier_rt::VtableHandle>)) }} }}").unwrap();
            writeln!(out, "        let shell = Box::new(::ffier_rt::FfierHandle {{ type_tag: {type_tag}, metadata: 0, value }});").unwrap();
            writeln!(out, "        unsafe {{ ::ffier_rt::CallbackHandle::from_raw(Box::into_raw(shell) as *mut core::ffi::c_void, destroy) }}").unwrap();
            writeln!(out, "    }}").unwrap();
        } else {
            writeln!(
                out,
                "    fn {method}({reference}) -> ::ffier_rt::CallbackHandle<{borrowed}> where Self: Sized;"
            )
            .unwrap();
        }
    }
}

pub(super) fn emit_default_dispatch_body(
    out: &mut String,
    m: &Method,
    lib: &Library,
    tr: &ImplementableTrait,
    type_tag: u32,
    index: usize,
) {
    let dispatch_fn = m.required_ffi_name();
    let vtable_name = &tr.vtable_struct_name;

    writeln!(
        out,
        "        let __vtable: &'static ffi::{vtable_name} = __ffier_vtable_{}::<Self>();",
        tr.name
    )
    .unwrap();
    writeln!(
        out,
        "        let __metadata: u32 = ::ffier_rt::default_dispatch_metadata({});",
        index
    )
    .unwrap();
    writeln!(out, "        let mut __temp = ::ffier_rt::FfierHandle {{").unwrap();
    writeln!(out, "            type_tag: {type_tag}u32,").unwrap();
    writeln!(out, "            metadata: __metadata,").unwrap();
    writeln!(out, "            value: ::ffier_rt::VtableHandle {{").unwrap();
    writeln!(
        out,
        "                vtable_ptr: __vtable as *const ffi::{vtable_name} as *const core::ffi::c_void,"
    )
    .unwrap();
    writeln!(
        out,
        "                user_data: self as *const Self as *const core::ffi::c_void,"
    )
    .unwrap();
    writeln!(out, "            }},").unwrap();
    writeln!(out, "        }};").unwrap();

    emit_call_body(
        out,
        dispatch_fn,
        None,
        Some(
            "&mut __temp as *mut ::ffier_rt::FfierHandle<::ffier_rt::VtableHandle> as *mut core::ffi::c_void",
        ),
        &m.params,
        &m.ret,
        "        ",
        lib,
        None,
    );
}
