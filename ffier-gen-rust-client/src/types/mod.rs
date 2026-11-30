//! Client type definitions and their FFI conversions.

use std::fmt::Write;

use ffier_schema::Cfg;

use crate::cfg::emit_cfg_attr;
use crate::ffi_traits::TOKEN;

mod enums;
mod handles;
mod values;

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
    emit_cfg_attr(out, cfg);
    writeln!(
        out,
        "impl ffier::FfiType<{TOKEN}> for {ty} {{ type CRepr = {repr}; }}"
    )
    .unwrap();
    emit_cfg_attr(out, cfg);
    writeln!(out, "impl ffier::IntoC<{TOKEN}> for {ty} {{").unwrap();
    writeln!(out, "    fn into_c(self) -> {repr} {{ {into_c} }}").unwrap();
    writeln!(out, "}}").unwrap();
    emit_cfg_attr(out, cfg);
    writeln!(out, "impl ffier::FromC<{TOKEN}> for {ty} {{").unwrap();
    writeln!(
        out,
        "    unsafe fn from_c(repr: {repr}) -> Self {{ {from_c} }}"
    )
    .unwrap();
    writeln!(out, "}}").unwrap();
    writeln!(out).unwrap();
}
