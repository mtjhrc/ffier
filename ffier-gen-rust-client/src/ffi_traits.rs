//! Spelling the shared `ffier` conversion traits in generated code.
//!
//! The traits live in `ffier-rt` and take a token type. A generated client
//! defines its own `__FfierLocalToken` and implements the traits for its
//! types with it. A foreign handle type comes from another generated client
//! crate and implements them with that crate's token.

use ffier_schema::{Library, RefKind, Return, TypeKind, TypeRef};

/// The token type each generated client defines at its root.
pub(crate) const TOKEN: &str = "__FfierLocalToken";

/// The client's alias for `<T as FfiType<TOKEN>>::CRepr`. Reserved
/// (`_`-prefixed) so it cannot collide with an exported type.
pub(crate) const C_REPR_ALIAS: &str = "__FfierCRepr";

// Box reconstruction would use the receiving side's allocator.
const BOX_TRANSFER_ERROR: &str =
    r#"compile_error!("ffier: Box<str> transfers are unsupported in Rust client bindings")"#;

/// The token whose impls cover `tr`: the foreign client's for a foreign
/// handle, this client's for everything else.
fn token(tr: &TypeRef, lib: &Library) -> String {
    match lib.type_entry(&tr.type_name).map(|e| &e.kind) {
        Some(TypeKind::ForeignHandle { foreign_crate, .. }) => format!("{foreign_crate}::{TOKEN}"),
        _ => TOKEN.to_string(),
    }
}

fn is_handle(tr: &TypeRef, lib: &Library) -> bool {
    lib.type_entry(&tr.type_name)
        .is_some_and(|entry| entry.kind.is_handle())
}

fn render_client_type(tr: &TypeRef, render: impl FnOnce() -> String) -> String {
    if tr.owned {
        BOX_TRANSFER_ERROR.to_string()
    } else {
        render()
    }
}

/// Render a return after checking the value inside the return convention.
pub(crate) fn client_return_type(ret: &Return, lib: &Library) -> String {
    let render = || ret.to_rust_type(&lib.type_registry);
    match ret {
        Return::Value(tr) | Return::OptionalValue(tr) | Return::Result { ok: Some(tr), .. } => {
            render_client_type(tr, render)
        }
        Return::Void
        | Return::Never
        | Return::Result { ok: None, .. }
        | Return::ResultNeverOk { .. } => render(),
    }
}

/// Render client signatures and conversions from checked schema types.
pub(crate) trait TypeRefExt {
    fn client_rust_type(&self) -> String;
    /// `CRepr` of the type with lifetimes erased to `'static`.
    fn c_repr_static(&self, lib: &Library) -> String;
    fn convert_into_c(&self, lib: &Library, arg: &str) -> String;
    fn convert_from_c(&self, lib: &Library, arg: &str) -> String;
}

impl TypeRefExt for TypeRef {
    fn client_rust_type(&self) -> String {
        render_client_type(self, || self.to_rust_type())
    }

    fn c_repr_static(&self, lib: &Library) -> String {
        render_client_type(self, || {
            let ty = self.to_rust_type_static();
            let tok = token(self, lib);
            if tok == TOKEN {
                format!("{C_REPR_ALIAS}<{ty}>")
            } else {
                format!("<{ty} as ffier::FfiType<{tok}>>::CRepr")
            }
        })
    }

    fn convert_into_c(&self, lib: &Library, arg: &str) -> String {
        render_client_type(self, || {
            let tok = token(self, lib);
            if lib.uses_foreign_handle_slot(self) {
                format!("ffier::ClientHandle::<{tok}>::as_handle_slot({arg})")
            } else if is_handle(self, lib) {
                let method = match self.ref_kind {
                    RefKind::None => "into_raw",
                    RefKind::Shared | RefKind::Mut => "as_handle",
                };
                format!("ffier::ClientHandle::<{tok}>::{method}({arg})")
            } else {
                let ty = self.to_rust_type();
                format!("<{ty} as ffier::IntoC<{tok}>>::into_c({arg})")
            }
        })
    }

    fn convert_from_c(&self, lib: &Library, arg: &str) -> String {
        render_client_type(self, || {
            let handle = is_handle(self, lib);
            if handle && self.ref_kind != RefKind::None {
                return format!(
                    "compile_error!(\"ffier: Rust callbacks cannot receive a borrowed handle `{}` yet\")",
                    self.type_name
                );
            }
            let ty = self.to_rust_type();
            let tok = token(self, lib);
            if handle {
                format!("unsafe {{ <{ty} as ffier::ClientHandle<{tok}>>::from_raw({arg}) }}")
            } else {
                format!("unsafe {{ <{ty} as ffier::FromC<{tok}>>::from_c({arg}) }}")
            }
        })
    }
}
