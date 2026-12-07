//! Client type definitions and their FFI conversions.

use std::fmt::Write;

use ffier_schema::Cfg;

use crate::cfg::emit_cfg_attr;
use crate::ffi_traits::TOKEN;

mod constants;
mod enums;
mod handles;
mod values;

pub(crate) use constants::emit_constant;
pub(crate) use enums::{emit_bitflags_type, emit_enum_type};
pub(crate) use handles::emit_exported_type;
pub(crate) use values::emit_value_structs;

/// Emit conversion impls for client-defined enums, flags, and value structs.
fn emit_conversions(
    out: &mut String,
    cfg: Option<&Cfg>,
    ty: &str,
    repr: &str,
    into_c: &str,
    from_c: &str,
) {
    emit_conversions_generic(out, cfg, "", ty, repr, into_c, from_c);
}

/// [`emit_conversions`] with extra impl generics (e.g. `<'a> `), for a type
/// that carries lifetime parameters.
fn emit_conversions_generic(
    out: &mut String,
    cfg: Option<&Cfg>,
    impl_generics: &str,
    ty: &str,
    repr: &str,
    into_c: &str,
    from_c: &str,
) {
    emit_cfg_attr(out, cfg);
    writeln!(
        out,
        "impl {impl_generics}::ffier_rt::FfiType<{TOKEN}> for {ty} {{ type CRepr = {repr}; }}"
    )
    .unwrap();
    emit_cfg_attr(out, cfg);
    writeln!(
        out,
        "impl {impl_generics}::ffier_rt::IntoC<{TOKEN}> for {ty} {{"
    )
    .unwrap();
    writeln!(out, "    fn into_c(self) -> {repr} {{ {into_c} }}").unwrap();
    writeln!(out, "}}").unwrap();
    emit_cfg_attr(out, cfg);
    writeln!(
        out,
        "impl {impl_generics}::ffier_rt::FromC<{TOKEN}> for {ty} {{"
    )
    .unwrap();
    writeln!(
        out,
        "    unsafe fn from_c(repr: {repr}) -> Self {{ {from_c} }}"
    )
    .unwrap();
    writeln!(out, "}}").unwrap();
    writeln!(out).unwrap();
}

/// Emit `FfiTransparent` for `ty`, a client type whose Rust layout is its C
/// representation (an enum's or flags' integer, a value struct's `#[repr(C)]`),
/// so it may be a field, an array element, or a slice element.
fn emit_transparent(out: &mut String, cfg: Option<&Cfg>, impl_generics: &str, ty: &str) {
    emit_cfg_attr(out, cfg);
    writeln!(
        out,
        "unsafe impl {impl_generics}::ffier_rt::FfiTransparent<{TOKEN}> for {ty} {{}}"
    )
    .unwrap();
}
