//! Spelling the shared `ffier` conversion traits in generated code.
//!
//! The traits live in `ffier-rt` and take a token type. A generated client
//! defines its own `__FfierLocalToken` and implements the traits for its
//! types with it. A foreign handle type comes from another generated client
//! crate and implements them with that crate's token.

use ffier_schema::{Library, RefKind, Return, TypeKind, TypeRef};

/// The token type each generated client defines in its `ffi` module.
pub(crate) const TOKEN: &str = "__FfierLocalToken";

/// The client's alias for `<T as FfiType<TOKEN>>::CRepr`. Reserved
/// (`_`-prefixed) so it cannot collide with an exported type.
pub(crate) const C_REPR_ALIAS: &str = "__FfierCRepr";

/// The client's type for a `Box<str>` / `Box<Path>` the library allocated. A
/// client never rebuilds such a `Box`: that would free it with the client's
/// allocator.
fn owned_client_type(tr: &TypeRef) -> String {
    let owned = match tr.type_name.as_str() {
        "str" => "ffier::OwnedStr",
        ffier_schema::PATH_TYPE => "ffier::OwnedPath",
        other => {
            return format!(
                "compile_error!(\"ffier: an owned `{other}` has no Rust client form\")"
            );
        }
    };
    if tr.optional {
        return "compile_error!(\"ffier: an optional owned string or path is unsupported\")"
            .to_string();
    }
    owned.to_string()
}

/// The token whose impls cover `tr`: the foreign client's for a foreign
/// handle, this client's for everything else.
pub(crate) fn token(tr: &TypeRef, lib: &Library) -> String {
    match lib.type_entry(&tr.type_name).map(|e| &e.kind) {
        Some(TypeKind::ForeignHandle { foreign_crate, .. }) => format!("{foreign_crate}::{TOKEN}"),
        _ => TOKEN.to_string(),
    }
}

/// The client function that moves a value implementing `trait_name` into an
/// owned vtable object of that trait.
pub(crate) fn into_vtable_fn(trait_name: &str) -> String {
    format!("__ffier_into_vtable_{trait_name}")
}

fn is_handle(tr: &TypeRef, lib: &Library) -> bool {
    lib.type_entry(&tr.type_name)
        .is_some_and(|entry| entry.kind.is_handle())
}

/// The Rust type the client spells for `tr`, `'static` for extern
/// declarations.
fn client_type(tr: &TypeRef, use_static: bool) -> String {
    if tr.owned {
        let owned = owned_client_type(&tr.array_element());
        match (tr.array_len, tr.ref_kind) {
            (None, _) => owned,
            // An array taken by value moves each element; a borrowed one
            // would need `FfiTransparent`, which owned strings lack.
            (Some(len), RefKind::None) => format!("[{owned}; {len}]"),
            (Some(_), _) => {
                "compile_error!(\"ffier: a borrowed array of owned strings or paths is unsupported\")"
                    .to_string()
            }
        }
    } else if use_static {
        tr.to_rust_type_static()
    } else {
        tr.to_rust_type()
    }
}

/// Render a return, with an owned string or path in the client's form.
pub(crate) fn client_return_type(ret: &Return, lib: &Library) -> String {
    match ret {
        Return::Value(tr) if tr.owned => client_type(tr, false),
        Return::Result {
            ok: Some(tr),
            err_type,
            ..
        } if tr.owned => format!("Result<{}, {err_type}>", client_type(tr, false)),
        _ => ret.to_rust_type(&lib.type_registry),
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
        client_type(self, false)
    }

    fn c_repr_static(&self, lib: &Library) -> String {
        // An associated type crosses as an owned handle of its bound.
        if self.associated_type.is_some() {
            return "*mut core::ffi::c_void".to_string();
        }
        let ty = client_type(self, true);
        let tok = token(self, lib);
        if tok == TOKEN {
            format!("{C_REPR_ALIAS}<{ty}>")
        } else {
            format!("<{ty} as ::ffier_rt::FfiType<{tok}>>::CRepr")
        }
    }

    fn convert_into_c(&self, lib: &Library, arg: &str) -> String {
        // The library accepts only a vtable object of the bound, so even a
        // library handle is wrapped in one.
        if self.associated_type.is_some() {
            return format!("{}({arg})", into_vtable_fn(&self.type_name));
        }
        let tok = token(self, lib);
        if is_handle(self, lib) {
            let method = match self.ref_kind {
                RefKind::None => "into_raw",
                RefKind::Shared | RefKind::Mut => "as_handle",
            };
            format!("::ffier_rt::ClientHandle::<{tok}>::{method}({arg})")
        } else {
            let ty = client_type(self, false);
            format!("<{ty} as ::ffier_rt::IntoC<{tok}>>::into_c({arg})")
        }
    }

    fn convert_from_c(&self, lib: &Library, arg: &str) -> String {
        let handle = is_handle(self, lib);
        if handle && self.ref_kind != RefKind::None {
            return format!(
                "compile_error!(\"ffier: Rust callbacks cannot receive a borrowed handle `{}` yet\")",
                self.type_name
            );
        }
        let ty = client_type(self, false);
        let tok = token(self, lib);
        if handle {
            format!("unsafe {{ <{ty} as ::ffier_rt::ClientHandle<{tok}>>::from_raw({arg}) }}")
        } else {
            format!("unsafe {{ <{ty} as ::ffier_rt::FromC<{tok}>>::from_c({arg}) }}")
        }
    }
}
