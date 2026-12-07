//! Exported constants.

use std::fmt::Write;

use ffier_schema::{ConstValue, Constant};

use crate::cfg::emit_cfg_attr;
use crate::signature::emit_doc_attrs;

/// Emit `pub const NAME: T = value;`. Constants have no C representation to
/// convert, so the client holds the literal itself.
pub(crate) fn emit_constant(out: &mut String, constant: &Constant) {
    let (ty, value) = match &constant.value {
        ConstValue::Int { rust_type, value } => (rust_type.as_str(), value.to_string()),
        ConstValue::Uint { rust_type, value } => (rust_type.as_str(), value.to_string()),
        ConstValue::Float { rust_type, value } => (
            rust_type.as_str(),
            ConstValue::float_literal(rust_type, *value),
        ),
        ConstValue::Bool { value } => ("bool", value.to_string()),
        ConstValue::Str { value } => ("&str", format!("{value:?}")),
    };
    emit_doc_attrs(out, &constant.doc, "");
    emit_cfg_attr(out, constant.cfg.as_ref());
    writeln!(out, "pub const {}: {ty} = {value};\n", constant.name).unwrap();
}
