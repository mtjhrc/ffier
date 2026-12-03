//! Shared type classification and rewriting for export and bridge generation.

use syn::{GenericArgument, PathArguments, Type, visit_mut::VisitMut};

/// Detect `&[&str]` — a slice of string references.
pub(crate) fn is_str_slice(ty: &Type) -> bool {
    let Type::Reference(ref_ty) = ty else {
        return false;
    };
    let Type::Slice(sl) = &*ref_ty.elem else {
        return false;
    };
    let Type::Reference(inner_ref) = &*sl.elem else {
        return false;
    };
    matches!(&*inner_ref.elem, Type::Path(tp) if tp.path.is_ident("str"))
}

/// Check for types that should not be used across FFI and return a
/// compile error message if found. Returns `None` if the type is fine.
pub(crate) fn check_forbidden_ffi_type(ty: &Type) -> Option<&'static str> {
    // Peel through references
    let inner = match ty {
        Type::Reference(r) => &*r.elem,
        _ => ty,
    };
    let Type::Path(tp) = inner else { return None };
    let last = tp.path.segments.last()?;
    let name = last.ident.to_string();
    match name.as_str() {
        "String" => {
            return Some(
                "String cannot be used in FFI — use `Box<str>` (owned) or `&str` (borrowed) instead",
            );
        }
        "Vec" => {
            return Some(
                "Vec<T> cannot be used in FFI — use `&[T]` (borrowed slice) or `Box<[T]>` instead",
            );
        }
        _ => {}
    }
    // Recurse into generic args (Result<String, E>, Option<Vec<T>>, etc.)
    if let syn::PathArguments::AngleBracketed(args) = &last.arguments {
        for arg in &args.args {
            if let syn::GenericArgument::Type(inner_ty) = arg
                && let Some(msg) = check_forbidden_ffi_type(inner_ty)
            {
                return Some(msg);
            }
        }
    }
    None
}

/// Detect `&[&T]` or `&[T]` where T is a non-primitive named type.
///
/// Syntax cannot tell a handle from a value struct, so this is a candidate for
/// either. The caller resolves it against the type registry: a value struct
/// element is a [`slice_elem`], a handle element is rejected.
pub(crate) fn handle_slice_elem(ty: &Type) -> Option<&Type> {
    let Type::Reference(ref_ty) = ty else {
        return None;
    };
    let Type::Slice(sl) = &*ref_ty.elem else {
        return None;
    };
    // Peel off inner & if present: &[&T] → T, &[T] → T
    let elem = match &*sl.elem {
        Type::Reference(inner_ref) => &*inner_ref.elem,
        other => other,
    };
    // Not &[&str] / &[str] (already handled by is_str_slice)
    if matches!(elem, Type::Path(tp) if tp.path.is_ident("str")) {
        return None;
    }
    // Must be a named type that isn't a primitive
    let Type::Path(tp) = elem else {
        return None;
    };
    let name = tp
        .path
        .segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_default();
    if PRIMITIVES.contains(&name.as_str()) {
        return None;
    }
    Some(elem)
}

/// Detect `&[T]` where `T` crosses the ABI by value.
///
/// This is one shape for every such element: a pointer plus a length. A
/// primitive (`u32`, `f64`, ...) and a value struct, enum, or bitflags are the
/// same here — the element's C layout is its Rust layout, so nothing is
/// converted per element.
///
/// Returns the element type. Excluded, because they are different shapes:
/// `&[u8]` (`FfierBytes`), `&[&str]` (`StrSlice`), and `&[&T]` / `&[T]` of a
/// handle (rejected: a borrowed handle slice could not preserve lifetimes).
pub(crate) fn slice_elem(ty: &Type) -> Option<&Type> {
    let Type::Reference(ref_ty) = ty else {
        return None;
    };
    let Type::Slice(sl) = &*ref_ty.elem else {
        return None;
    };
    // A reference element is a slice of borrows, not a slice of values.
    if matches!(&*sl.elem, Type::Reference(_)) {
        return None;
    }
    let Type::Path(tp) = &*sl.elem else {
        return None;
    };
    let name = tp
        .path
        .segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_default();
    // `u8` is `FfierBytes`; `str` is `StrSlice`.
    if name == "u8" || name == "str" {
        return None;
    }
    Some(&*sl.elem)
}

/// Compat wrapper — returns true for `&[&T]` or `&[T]` of a named type.
pub(crate) fn is_handle_slice(ty: &Type) -> bool {
    handle_slice_elem(ty).is_some()
}

/// Detect `&[&T]`: a slice of borrowed handles, which has no C representation.
///
/// Distinct from `&[T]` of a named type, where the element is a value rather
/// than a borrow and the C array holds the values themselves.
pub(crate) fn is_borrowed_handle_slice(ty: &Type) -> bool {
    let Type::Reference(reference) = ty else {
        return false;
    };
    let Type::Slice(slice) = &*reference.elem else {
        return false;
    };
    let Type::Reference(inner) = &*slice.elem else {
        return false;
    };
    // `&[&str]` is a string slice, handled by `is_str_slice`.
    !matches!(&*inner.elem, Type::Path(tp) if tp.path.is_ident("str"))
}

pub(crate) fn extract_result_types(ty: &Type) -> Option<(Type, Type)> {
    let Type::Path(tp) = ty else { return None };
    let last = tp.path.segments.last()?;
    if !is_builtin_type_path(tp, "Result") {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    if args.args.len() != 2 {
        return None;
    }
    let mut iter = args.args.iter();
    let GenericArgument::Type(ok_ty) = iter.next()? else {
        return None;
    };
    let GenericArgument::Type(err_ty) = iter.next()? else {
        return None;
    };
    Some((ok_ty.clone(), err_ty.clone()))
}

pub(crate) fn type_ident_name(ty: &Type) -> String {
    let Type::Path(tp) = ty else {
        return "Error".to_string();
    };
    tp.path
        .segments
        .last()
        .map(|s| s.ident.to_string())
        .unwrap_or_else(|| "Error".to_string())
}

/// Strip the invisible groups around a `macro_rules!` `$t:ty` capture.
pub(crate) fn unwrap_invisible_group(mut ty: &Type) -> &Type {
    while let Type::Group(group) = ty {
        ty = &group.elem;
    }
    ty
}

pub(crate) fn is_unit_type(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(t) if t.elems.is_empty())
}

/// Replace all occurrences of `Self` in a type with a concrete type.
pub(crate) fn replace_self_type(ty: &Type, replacement: &Type) -> Type {
    struct Replacer<'a>(&'a Type);
    impl VisitMut for Replacer<'_> {
        fn visit_type_mut(&mut self, ty: &mut Type) {
            if let Type::Path(tp) = ty
                && tp.path.is_ident("Self")
            {
                *ty = self.0.clone();
                return;
            }
            syn::visit_mut::visit_type_mut(self, ty);
        }
    }
    let mut ty = ty.clone();
    Replacer(replacement).visit_type_mut(&mut ty);
    ty
}

/// The `X` of `Self::X`, an associated type of the trait being defined.
pub(crate) fn self_projection(ty: &Type) -> Option<&syn::Ident> {
    let Type::Path(tp) = unwrap_invisible_group(ty) else {
        return None;
    };
    let mut segments = tp.path.segments.iter();
    match (segments.next(), segments.next(), segments.next()) {
        (Some(this), Some(name), None)
            if tp.qself.is_none()
                && tp.path.leading_colon.is_none()
                && this.ident == "Self"
                && this.arguments.is_none()
                && name.arguments.is_none() =>
        {
            Some(&name.ident)
        }
        _ => None,
    }
}

/// Whether `ty` names a type through `Self` (`Self::X`, `<Self as T>::X`)
/// anywhere inside it.
pub(crate) fn mentions_self_projection(ty: &Type) -> bool {
    struct Find(bool);
    impl VisitMut for Find {
        fn visit_type_path_mut(&mut self, tp: &mut syn::TypePath) {
            let qualified = tp
                .qself
                .as_ref()
                .is_some_and(|q| matches!(&*q.ty, Type::Path(p) if p.path.is_ident("Self")));
            let relative = tp.path.segments.len() > 1 && tp.path.segments[0].ident == "Self";
            self.0 |= qualified || relative;
            syn::visit_mut::visit_type_path_mut(self, tp);
        }
    }
    let mut find = Find(false);
    find.visit_type_mut(&mut ty.clone());
    find.0
}

/// Replace each `Self::X` in `ty` with the type `bindings` gives `X`.
pub(crate) fn replace_self_projections(ty: &mut Type, bindings: &[(syn::Ident, Type)]) {
    struct Replacer<'a>(&'a [(syn::Ident, Type)]);
    impl VisitMut for Replacer<'_> {
        fn visit_type_mut(&mut self, ty: &mut Type) {
            if let Some((_, bound)) =
                self_projection(ty).and_then(|name| self.0.iter().find(|(n, _)| n == name))
            {
                *ty = bound.clone();
                return;
            }
            syn::visit_mut::visit_type_mut(self, ty);
        }
    }
    Replacer(bindings).visit_type_mut(ty);
}

/// Recognize Option, Box, and Result by their bare or standard-library paths.
pub(crate) fn is_builtin_type_path(tp: &syn::TypePath, name: &str) -> bool {
    if tp.qself.is_some() {
        return false;
    }
    let segments = &tp.path.segments;
    if segments.len() == 1 {
        return tp.path.leading_colon.is_none() && segments[0].ident == name;
    }
    let (module, roots) = match name {
        "Option" => ("option", ["std", "core"]),
        "Box" => ("boxed", ["std", "alloc"]),
        "Result" => ("result", ["std", "core"]),
        _ => return false,
    };
    segments.len() == 3
        && roots.iter().any(|root| segments[0].ident == root)
        && segments[1].ident == module
        && segments[2].ident == name
        && matches!(segments[0].arguments, syn::PathArguments::None)
        && matches!(segments[1].arguments, syn::PathArguments::None)
}

/// Extract the single type argument from `Path<T>`.
fn single_angle_arg(path: &syn::Path) -> Option<&Type> {
    let last = path.segments.last()?;
    if let PathArguments::AngleBracketed(args) = &last.arguments
        && args.args.len() == 1
        && let GenericArgument::Type(ty) = &args.args[0]
    {
        return Some(ty);
    }
    None
}

/// Check if a TypePath is `Option<_>`.
pub(crate) fn is_option(tp: &syn::TypePath) -> bool {
    is_builtin_type_path(tp, "Option") && single_angle_arg(&tp.path).is_some()
}

/// Extract the inner type from `Option<T>`.
pub(crate) fn option_inner(tp: &syn::TypePath) -> &Type {
    single_angle_arg(&tp.path).expect("expected Option<T>")
}

/// The `T` of a `Box<T>`. An owned value crosses as `T`'s representation; the
/// schema decides which `T` may be boxed.
pub(crate) fn box_inner(tp: &syn::TypePath) -> Option<&Type> {
    if is_builtin_type_path(tp, "Box") {
        single_angle_arg(&tp.path)
    } else {
        None
    }
}

pub(crate) const PRIMITIVES: &[&str] = &[
    "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "isize", "usize", "bool", "f32", "f64",
];

pub(crate) fn is_primitive(ty: &Type) -> bool {
    let Type::Path(tp) = ty else { return false };
    tp.path.segments.len() == 1
        && PRIMITIVES.contains(&tp.path.segments[0].ident.to_string().as_str())
}

/// Split `[T; N]` into its element type and length.
///
/// `N` must be a literal integer: the schema carries a concrete length, so a
/// const generic or a `const` expression has nothing to record. Accepted only
/// where the length is inherent to the type; see [`TypeRef::array_len`] for
/// where an array can appear.
pub(crate) fn array_parts(ty: &Type) -> Option<(&Type, usize)> {
    let Type::Array(array) = unwrap_invisible_group(ty) else {
        return None;
    };
    let syn::Expr::Lit(lit) = &array.len else {
        return None;
    };
    let syn::Lit::Int(int) = &lit.lit else {
        return None;
    };
    let len = int.base10_parse::<usize>().ok()?;
    Some((&array.elem, len))
}

/// Reject `[T; N]` whose length is not a usable literal.
///
/// Without this the array is simply not recognised, and the user sees the
/// generic "unsupported FFI type" message instead of the real reason.
pub(crate) fn array_len_error(ty: &Type) -> Option<syn::Error> {
    let ty = unwrap_invisible_group(ty);
    let Type::Array(array) = ty else { return None };
    match array_parts(ty) {
        Some((_, 0)) => Some(syn::Error::new_spanned(
            &array.len,
            "ffier fixed-size arrays cannot be empty: C does not allow `T a[0]`",
        )),
        Some(_) => None,
        None => Some(syn::Error::new_spanned(
            &array.len,
            "ffier fixed-size arrays need a literal integer length, e.g. `[u8; 16]`; \
             const generics and const expressions are not part of the schema",
        )),
    }
}
