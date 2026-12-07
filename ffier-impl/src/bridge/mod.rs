//! Bridge generation from batched metadata.
//!
//! This module coordinates the item emitters and schema output. Sibling modules
//! handle C signatures, parameter/return conversion, and trait dispatch.

use std::collections::{HashMap, HashSet};

use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};

use crate::meta::{
    MetaError, MetaExportable, MetaFreeFunction, MetaImplementable, MetaMethod, MetaParamKind,
    MetaTraitImpl, MetaValueStruct, cfg_predicate_attr, peek_meta_field, peek_meta_tag,
};

mod builtins;
mod dispatch;
mod errors;
mod export;
mod function;
mod generate_bridge;
mod params;
mod returns;
mod schema;
mod signature;

pub(super) use generate_bridge::generate_bridge;

use builtins::generate_owned_free;
use dispatch::{ErrorInfo, ErrorMap, build_trait_map, generate_self_dispatch_bridge};
use errors::{
    generate_error_bridge, generate_error_factory, generate_error_getters, generate_strerror_bridge,
};
use export::{
    generate_exportable_bridge, generate_free_fn_bridge, generate_implementable_bridge,
    generate_trait_impl_bridge,
};
use function::Bridge;
use schema::{TypeChecks, emit_json};

/// Wrap a multi-item token stream in `#[cfg(PRED)] const _: () = { ... };`
/// so all items are gated as a unit. Returns `code` unchanged if `cfg_attr`
/// is empty (no cfg predicate).
fn wrap_cfg(cfg_attr: Option<TokenStream2>, code: TokenStream2) -> TokenStream2 {
    match cfg_attr {
        Some(attr) => quote! { #attr const _: () = { #code }; },
        None => code,
    }
}

fn generate_one(item: TokenStream2, bridge: &Bridge) -> TokenStream2 {
    let lib_crate = bridge.lib_crate;
    let tag = peek_meta_tag(&item);
    match tag.as_str() {
        "exported_impl" => {
            let meta: MetaExportable = match syn::parse2(item) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let cfg_attr = cfg_predicate_attr(meta.cfg_predicate.as_ref());
            let code = generate_exportable_bridge(meta, bridge);
            wrap_cfg(cfg_attr, code)
        }
        "exported_error" => {
            let meta: MetaError = match syn::parse2(item) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            generate_error_bridge(meta, lib_crate)
        }
        "exported_trait" => {
            let meta: MetaImplementable = match syn::parse2(item) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let cfg_attr = cfg_predicate_attr(meta.cfg_predicate.as_ref());
            let code = generate_implementable_bridge(meta, lib_crate);
            wrap_cfg(cfg_attr, code)
        }
        "exported_trait_impl" => {
            let meta: MetaTraitImpl = match syn::parse2(item) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let cfg_attr = cfg_predicate_attr(meta.cfg_predicate.as_ref());
            let code = generate_trait_impl_bridge(meta, bridge);
            wrap_cfg(cfg_attr, code)
        }
        "exported_enum" | "exported_bitflags" | "exported_value" | "exported_const" => {
            // No bridge code needed — enums, bitflags, value structs and
            // constants appear only in the schema and generated bindings.
            quote! {}
        }
        "exported_fn" => {
            let meta: MetaFreeFunction = match syn::parse2(item) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let cfg_attr = cfg_predicate_attr(meta.cfg_predicate.as_ref());
            let code = generate_free_fn_bridge(meta, bridge);
            wrap_cfg(cfg_attr, code)
        }
        _ => {
            let msg = format!("unknown metadata tag `@{tag}`");
            quote! { compile_error!(#msg); }
        }
    }
}

/// Extract a string literal value from a token tree, unwrapping transparent
/// (None-delimited) groups that `macro_rules!` wraps around captured fragments.
/// Uses `syn::LitStr` for proper unescaping.
fn unwrap_literal(tt: Option<proc_macro2::TokenTree>) -> Option<String> {
    match tt {
        Some(proc_macro2::TokenTree::Literal(lit)) => {
            let stream = proc_macro2::TokenStream::from(proc_macro2::TokenTree::Literal(lit));
            syn::parse2::<syn::LitStr>(stream).ok().map(|s| s.value())
        }
        Some(proc_macro2::TokenTree::Group(g)) if g.delimiter() == proc_macro2::Delimiter::None => {
            // Recurse into the transparent group
            unwrap_literal(g.stream().into_iter().next())
        }
        _ => None,
    }
}

/// Generates bridge code from batched metadata items.
///
/// Input: `{ @tag, ... } { @tag, ... } ...` — multiple brace-delimited items.
/// Sorts into errors → exportables → implementables → trait_impls, generates
/// bridge code for each.
pub(super) fn generate_batch_impl(input: TokenStream2) -> TokenStream2 {
    // Parse @lib_crate = path; @primitives_prefix = "..."; from chain macro
    let mut iter = input.into_iter().peekable();
    let lib_crate: TokenStream2 = {
        let mut path_tokens = Vec::new();
        let mut found = false;
        if let Some(proc_macro2::TokenTree::Punct(p)) = iter.peek()
            && p.as_char() == '@'
        {
            found = true;
            iter.next(); // @
            iter.next(); // lib_crate
            iter.next(); // =
            for tt in iter.by_ref() {
                if let proc_macro2::TokenTree::Punct(p) = &tt
                    && p.as_char() == ';'
                {
                    break;
                }
                path_tokens.push(tt);
            }
        }
        if !found {
            return quote! { compile_error!("missing @lib_crate prefix in bridge metadata"); };
        }
        path_tokens.into_iter().collect()
    };
    // Parse optional @-prefixed preamble keys.
    // Known keys: @primitives_prefix, @schema_output.
    let mut primitives_prefix: Option<String> = None;
    let mut schema_output: Option<String> = None;
    while let Some(proc_macro2::TokenTree::Punct(p)) = iter.peek()
        && p.as_char() == '@'
    {
        iter.next(); // @
        let key = match iter.next() {
            Some(proc_macro2::TokenTree::Ident(id)) => id.to_string(),
            _ => {
                return quote! { compile_error!("expected identifier after `@` in preamble"); };
            }
        };
        match iter.next() {
            Some(proc_macro2::TokenTree::Punct(p)) if p.as_char() == '=' => {}
            _ => {
                let msg = format!("expected `=` after @{key}");
                return quote! { compile_error!(#msg); };
            }
        }
        let value = match unwrap_literal(iter.next()) {
            Some(s) => s,
            None => {
                let msg = format!("expected string literal for @{key}");
                return quote! { compile_error!(#msg); };
            }
        };
        match iter.next() {
            Some(proc_macro2::TokenTree::Punct(p)) if p.as_char() == ';' => {}
            _ => {
                let msg = format!("expected `;` after @{key} value");
                return quote! { compile_error!(#msg); };
            }
        }
        match key.as_str() {
            "primitives_prefix" => primitives_prefix = Some(value),
            "schema_output" => schema_output = Some(value),
            _ => {
                let msg = format!("unknown preamble key @{key}");
                return quote! { compile_error!(#msg); };
            }
        }
    }
    let schema_output = match schema_output {
        Some(s) => s,
        None => return quote! { compile_error!("missing @schema_output in bridge metadata"); },
    };

    let mut items: Vec<TokenStream2> = Vec::new();
    for tt in iter {
        if let proc_macro2::TokenTree::Group(g) = tt
            && g.delimiter() == proc_macro2::Delimiter::Brace
        {
            items.push(g.stream());
        }
    }

    // Sort by category for correct ordering
    let mut errors = Vec::new();
    let mut exportables = Vec::new();
    let mut implementables = Vec::new();
    let mut trait_impls = Vec::new();
    let mut enum_constants = Vec::new();
    let mut bitflags_constants = Vec::new();
    let mut value_structs = Vec::new();
    let mut free_fns = Vec::new();
    let mut constants = Vec::new();

    for item in &items {
        match peek_meta_tag(item).as_str() {
            "exported_error" => errors.push(item.clone()),
            "exported_impl" => exportables.push(item.clone()),
            "exported_trait" => implementables.push(item.clone()),
            "exported_trait_impl" => trait_impls.push(item.clone()),
            "exported_enum" => enum_constants.push(item.clone()),
            "exported_bitflags" => bitflags_constants.push(item.clone()),
            "exported_value" => value_structs.push(item.clone()),
            "exported_fn" => free_fns.push(item.clone()),
            "exported_const" => constants.push(item.clone()),
            tag => {
                let msg = format!("unknown metadata tag `@{tag}` in batch");
                return quote! { compile_error!(#msg); };
            }
        }
    }

    // Pass 1: Build trait-to-impls map from @trait_impl and @implementable entries.
    // This allows resolving `impl Trait` params automatically.
    let trait_map = build_trait_map(&implementables, &trait_impls);

    let validate_callback_traits = |methods: &[MetaMethod]| -> Option<TokenStream2> {
        for param in methods.iter().flat_map(|method| &method.params) {
            let MetaParamKind::ImplTrait { trait_name, .. } = &param.kind else {
                continue;
            };
            if !trait_map
                .get(trait_name)
                .is_some_and(|info| info.implementable.is_some())
            {
                let message = format!(
                    "ffier: callback trait `{trait_name}` requires a registered exported trait definition to preserve its supertrait and lifetime contracts; annotate the trait and register `trait {trait_name}` in library_definition! (use no_vtable for concrete dispatch only)",
                );
                return Some(quote! { compile_error!(#message); });
            }
        }
        None
    };
    for item in &exportables {
        let meta: MetaExportable = syn::parse2(item.clone()).expect("validated export metadata");
        if let Some(error) = validate_callback_traits(&meta.methods) {
            return error;
        }
    }
    for item in &implementables {
        let meta: MetaImplementable = syn::parse2(item.clone()).expect("validated trait metadata");
        if let Some(error) = validate_callback_traits(&meta.methods) {
            return error;
        }
    }
    for item in &trait_impls {
        let meta: MetaTraitImpl = syn::parse2(item.clone()).expect("validated trait impl metadata");
        if let Some(error) = validate_callback_traits(&meta.methods) {
            return error;
        }
    }
    for item in &free_fns {
        let meta: MetaFreeFunction =
            syn::parse2(item.clone()).expect("validated function metadata");
        if let Some(error) = validate_callback_traits(&meta.methods) {
            return error;
        }
    }

    // A C implementation returns an associated type as a handle of its bound,
    // and the library hands such a handle back as the bound's vtable wrapper.
    for (trait_name, info) in &trait_map {
        let Some(implementable) = &info.implementable else {
            continue;
        };
        for associated in &implementable.associated_types {
            let bound = associated.bound.to_string();
            if !trait_map
                .get(&bound)
                .is_some_and(|b| b.implementable.is_some() && b.has_vtable())
            {
                let message = format!(
                    "ffier: `{trait_name}::{}` is bound by `{bound}`, which must be an \
                     exported trait with a vtable registered as `trait {bound}` in \
                     library_definition!",
                    associated.name,
                );
                return quote! { compile_error!(#message); };
            }
            // A value of the bound's wrapper lives as long as the callback that
            // returned it. When the bound has a `'static` associated type, only its
            // `'static` wrapper implements it, so this type must be `'static` too.
            // Where either type is cfg-gated, the restriction applies only in builds
            // that have both, and there the compiler reports the lifetime mismatch.
            let bound_static_only = trait_map[&bound].implementable.as_ref().is_some_and(|b| {
                b.associated_types
                    .iter()
                    .any(|a| a.requires_static && a.cfg_predicate.is_none())
            });
            if bound_static_only
                && !associated.requires_static
                && associated.cfg_predicate.is_none()
            {
                let message = format!(
                    "ffier: `{trait_name}::{}` must be bounded by `{bound} + 'static`, \
                     because `{bound}` has an associated type bounded by `'static`",
                    associated.name,
                );
                return quote! { compile_error!(#message); };
            }
        }
    }
    for item in &trait_impls {
        let meta: MetaTraitImpl = syn::parse2(item.clone()).expect("validated trait impl metadata");
        // Generated clients rebuild an unexported trait from its impls, which
        // cannot say which method types are the associated types.
        if !meta.associated_types.is_empty()
            && trait_map
                .get(&meta.trait_name.to_string())
                .is_none_or(|info| info.implementable.is_none())
        {
            let message = format!(
                "ffier: `impl {} for {}` binds associated types, so `{}` must be exported \
                 with #[ffier::export] and registered in library_definition!",
                meta.trait_name, meta.struct_name, meta.trait_name,
            );
            return quote! { compile_error!(#message); };
        }
        let Some(implementable) = trait_map
            .get(&meta.trait_name.to_string())
            .and_then(|info| info.implementable.as_ref())
        else {
            continue;
        };
        for binding in &meta.associated_types {
            let (name, ty) = (&binding.name, &binding.ty);
            let Some(associated) = implementable
                .associated_types
                .iter()
                .find(|a| a.name == *name)
            else {
                continue;
            };
            let bound = associated.bound.to_string();
            let ty_name = crate::meta::type_last_name(crate::types::unwrap_invisible_group(ty))
                .unwrap_or_default();
            if !trait_map
                .get(&bound)
                .is_some_and(|b| b.has_concrete(&ty_name))
            {
                let message = format!(
                    "ffier: `{} for {}` sets `{name}` to `{ty_name}`, which must be an \
                     exported type with an exported `impl {bound} for {ty_name}`",
                    meta.trait_name, meta.struct_name,
                );
                return quote! { compile_error!(#message); };
            }
        }
    }

    // Build error map: error name → (type_tag, path)
    let error_map: ErrorMap = {
        let mut map = ErrorMap::new();
        for item in &errors {
            if let Ok(meta) = syn::parse2::<MetaError>(item.clone()) {
                map.insert(
                    meta.name.to_string(),
                    ErrorInfo {
                        type_tag: meta.type_tag,
                    },
                );
            }
        }
        map
    };

    // Build handle set: type names that are opaque handles (exportables + implementables).
    // Used to determine handle-or-null returns for Result<Handle, E>.
    let handle_types: HashSet<String> = {
        let mut set = HashSet::new();
        for item in &exportables {
            if let Ok(meta) = syn::parse2::<MetaExportable>(item.clone()) {
                set.insert(meta.struct_name.to_string());
            }
        }
        for item in &implementables {
            if let Ok(meta) = syn::parse2::<MetaImplementable>(item.clone()) {
                // Vtable wrapper types are also handles
                set.insert(format!("Vtable{}", meta.trait_name));
            }
        }
        set
    };

    // Names of exported value structs. Used to classify `Option<ValueStruct>`
    // returns and to reject value-struct uses the ABI cannot represent.
    let value_types: HashSet<String> = value_structs
        .iter()
        .filter_map(|item| syn::parse2::<MetaValueStruct>(item.clone()).ok())
        .map(|meta| meta.name.to_string())
        .collect();

    // All items share the prefix used for schema names and shared C functions.
    let first_prefix = items
        .first()
        .map(|item| peek_meta_field(item, "prefix"))
        .unwrap_or_default();
    let type_checks = match TypeChecks::new(&items, &first_prefix, primitives_prefix.as_deref()) {
        Ok(checks) => checks,
        Err(error) => return error.to_compile_error(),
    };

    // Borrowed handles cannot be returned. A method that always exists gets
    // the syntactic error with the clearer message; every method also gets a
    // type-level assertion, gated by its cfg, that no type alias can hide.
    let mut type_assertions = Vec::new();
    {
        let local_token = crate::ffi_traits::token_of(&lib_crate);
        let mut check = |owner: Option<&dyn std::fmt::Display>,
                         owner_cfg: Option<&TokenStream2>,
                         methods: &[MetaMethod]|
         -> Option<TokenStream2> {
            for m in methods {
                if owner_cfg.is_none()
                    && m.cfg.is_none()
                    && let Some(error) =
                        crate::return_shape::reject_borrowed_handle_return(owner, m, &handle_types)
                {
                    return Some(error);
                }
                let owner_cfg = cfg_predicate_attr(owner_cfg);
                for assertion in [
                    crate::return_shape::assert_no_borrowed_handle_return(
                        owner,
                        m,
                        &handle_types,
                        &value_types,
                        &local_token,
                    ),
                    type_checks.method(m),
                    crate::c_abi::assert_foreign_method(m),
                ]
                .into_iter()
                .flatten()
                {
                    type_assertions.push(quote! { #owner_cfg #assertion });
                }
            }
            None
        };
        for item in &exportables {
            let meta: MetaExportable =
                syn::parse2(item.clone()).expect("validated export metadata");
            if let Some(error) = check(
                Some(&meta.struct_name),
                meta.cfg_predicate.as_ref(),
                &meta.methods,
            ) {
                return error;
            }
        }
        for item in &implementables {
            let meta: MetaImplementable =
                syn::parse2(item.clone()).expect("validated trait metadata");
            if let Some(error) = check(
                Some(&meta.trait_name),
                meta.cfg_predicate.as_ref(),
                &meta.methods,
            ) {
                return error;
            }
        }
        for item in &trait_impls {
            let meta: MetaTraitImpl =
                syn::parse2(item.clone()).expect("validated trait impl metadata");
            if let Some(error) = check(
                Some(&meta.struct_name),
                meta.cfg_predicate.as_ref(),
                &meta.methods,
            ) {
                return error;
            }
        }
        for item in &free_fns {
            let meta: MetaFreeFunction =
                syn::parse2(item.clone()).expect("validated function metadata");
            if let Some(error) = check(None, meta.cfg_predicate.as_ref(), &meta.methods) {
                return error;
            }
        }
    }

    // A value-struct field is stored in the struct's own bytes, so it must be
    // a value. A reference is a pointer, which the struct's layout would record
    // as the pointee's bytes unless rejected here.
    //
    // What kind of value is a field is settled by the type system rather than by
    // matching names: every field type must implement `FfiTransparent`, which the
    // generated conversion impls assert against the field's actual type. A
    // spelling check would be weaker (a shadowing `type RawFd = NonZeroI32` would
    // pass) and redundant. Slice and array elements need no pass here for the
    // same reason: their conversions require `FfiTransparent` too.
    for item in &value_structs {
        let meta: MetaValueStruct = match syn::parse2(item.clone()) {
            Ok(meta) => meta,
            Err(error) => return error.to_compile_error(),
        };
        for field in &meta.fields {
            let ty = &field.rust_type;
            // `[T; N]` is a value; its element must be one too.
            let value_ty = match crate::types::array_parts(ty) {
                Some((elem, _)) => elem,
                None => ty,
            };
            if matches!(value_ty, syn::Type::Reference(_)) {
                let struct_name = meta.name.to_string();
                let field_name = field.name.to_string();
                let msg = format!(
                    "ffier value struct `{struct_name}` field `{field_name}` is a \
                     reference; a field is stored inline, so it must be a value. \
                     Use an owning type, or a borrow type such as `BorrowedFd`"
                );
                return quote! { compile_error!(#msg); };
            }
            if let Some(assertion) = type_checks.field(field) {
                let cfg = cfg_predicate_attr(meta.cfg_predicate.as_ref());
                type_assertions.push(quote! { #cfg #assertion });
            }
        }
    }

    // Pass 1.5: Validate type tags — check for missing (tag=0) and duplicates.
    // Also builds a tag→name map used to generate __ffier_type_name() for
    // human-readable panic messages on type mismatch.
    let mut tag_to_name: HashMap<u32, String> = HashMap::new();
    {
        let mut check_tag = |tag: u32, name: &str, hint: &str| -> Option<TokenStream2> {
            if tag == 0 {
                let msg =
                    format!("type `{name}` has no type tag; add `{hint}` in library_definition!()");
                return Some(quote! { compile_error!(#msg); });
            }
            if let Some(prev) = tag_to_name.get(&tag) {
                let msg = format!("duplicate type tag {tag}: used by both `{prev}` and `{name}`");
                return Some(quote! { compile_error!(#msg); });
            }
            tag_to_name.insert(tag, name.to_string());
            None
        };

        for item in &errors {
            let meta: MetaError = match syn::parse2(item.clone()) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let name = meta.name.to_string();
            if let Some(err) = check_tag(meta.type_tag, &name, &format!("{name} = N")) {
                return err;
            }
            if let Some(assertion) = type_checks.error(&meta) {
                type_assertions.push(assertion);
            }
        }

        for item in &exportables {
            let meta: MetaExportable = match syn::parse2(item.clone()) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let name = meta.struct_name.to_string();
            if let Some(err) = check_tag(meta.type_tag, &name, &format!("{name} = N")) {
                return err;
            }
        }

        for item in &implementables {
            let meta: MetaImplementable = match syn::parse2(item.clone()) {
                Ok(m) => m,
                Err(e) => return e.to_compile_error(),
            };
            let name = format!("Vtable{}", meta.trait_name);
            if let Some(err) = check_tag(
                meta.type_tag,
                &name,
                &format!("trait {} = N", meta.trait_name),
            ) {
                return err;
            }
        }
    }

    // Generate __ffier_type_name(), __ffier_dispatch_panic(), and per-trait
    // accepted-types constants. These are used by all dispatch error messages
    // (self-dispatch, impl Trait, type assertions) for consistent, human-readable
    // panic messages.
    let dispatch_helpers = {
        let mut sorted: Vec<_> = tag_to_name.iter().collect();
        sorted.sort_by_key(|(tag, _)| *tag);
        let tags: Vec<u32> = sorted.iter().map(|(t, _)| **t).collect();
        let names: Vec<&str> = sorted.iter().map(|(_, n)| n.as_str()).collect();

        // Generate one const per trait: __FFIER_ACCEPTED_Fruit = "Apple | Orange | VtableFruit"
        let accepted_consts: Vec<TokenStream2> = trait_map
            .iter()
            .map(|(trait_name, info)| {
                let const_name = format_ident!("__FFIER_ACCEPTED_{trait_name}");
                let accepted = info
                    .variants
                    .iter()
                    .map(|v| v.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ");
                quote! {
                    const #const_name: &str = #accepted;
                }
            })
            .collect();

        quote! {
            /// Look up the type name for a given type tag. Returns "unknown" for
            /// unrecognized tags (e.g. corrupted handle or use-after-free).
            fn __ffier_type_name(tag: u32) -> &'static str {
                match tag {
                    #(#tags => #names,)*
                    _ => "unknown",
                }
            }

            /// Read the type tag of a handle C passed to `fn_name`, which
            /// must not be null.
            #[inline]
            unsafe fn __ffier_handle_tag(fn_name: &str, handle: *const core::ffi::c_void) -> u32 {
                if handle.is_null() {
                    __ffier_null_handle_panic(fn_name);
                }
                unsafe { ffier::handle_type_tag(handle) }
            }

            #[cold]
            #[inline(never)]
            fn __ffier_null_handle_panic(fn_name: &str) -> ! {
                panic!("{}(): null handle", fn_name);
            }

            /// Panic with a clear message when a handle's type tag doesn't match
            /// any expected type.
            ///
            /// - `fn_name`: the C function name (e.g. "ft_fruit_value")
            /// - `expected`: what was expected (e.g. "Fruit implementor")
            /// - `accepted`: list of accepted type names (e.g. "Apple | Orange | VtableFruit"),
            ///   or empty string if not applicable (e.g. for single-type assertions)
            /// - `actual_tag`: the type tag read from the handle
            #[cold]
            #[inline(never)]
            fn __ffier_dispatch_panic(
                fn_name: &str,
                expected: &str,
                accepted: &str,
                actual_tag: u32,
            ) -> ! {
                let actual_name = __ffier_type_name(actual_tag);
                let actual_lib = ffier::extract_library_tag(actual_tag);
                // Detect cross-library handle confusion: if the library_tag
                // doesn't match any known type in this library, the handle
                // likely belongs to a different ffier library.
                let cross_lib_hint = if actual_name == "unknown" && actual_lib != 0 {
                    " (handle appears to belong to a different ffier library)"
                } else {
                    ""
                };
                if accepted.is_empty() {
                    panic!(
                        "{}(): expected {}, got {} (type_tag=0x{:08x}){}",
                        fn_name, expected, actual_name, actual_tag, cross_lib_hint,
                    );
                } else {
                    panic!(
                        "{}(): expected {} ({}), got {} (type_tag=0x{:08x}){}",
                        fn_name, expected, accepted, actual_name, actual_tag, cross_lib_hint,
                    );
                }
            }

            #(#accepted_consts)*
        }
    };

    // Pass 2: Generate bridge code for each item in sorted order
    let bridge = Bridge {
        trait_map: &trait_map,
        error_map: &error_map,
        handle_types: &handle_types,
        value_types: &value_types,
        lib_crate: &lib_crate,
    };
    let mut all_code = Vec::new();

    for item in errors
        .iter()
        .chain(exportables.iter())
        .chain(implementables.iter())
        .chain(trait_impls.iter())
        .chain(enum_constants.iter())
        .chain(bitflags_constants.iter())
        .chain(value_structs.iter())
        .chain(constants.iter())
        .chain(free_fns.iter())
    {
        all_code.push(generate_one(item.clone(), &bridge));
    }

    // Debug utility: exported function to inspect a handle's type tag and name.
    let debug_fn = {
        let debug_fn_name = format_ident!("{first_prefix}_debug_handle_type");
        quote! {
            /// Debug utility: read the type tag from a handle and return the
            /// type name as a string. Returns "null" for null handles,
            /// "unknown" for unrecognized tags.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #debug_fn_name(
                handle: *const core::ffi::c_void,
            ) -> ffier::FfierBytes {
                if handle.is_null() {
                    return unsafe { ffier::FfierBytes::from_str("null") };
                }
                let tag = unsafe { ffier::handle_type_tag(handle) };
                let name = __ffier_type_name(tag);
                unsafe { ffier::FfierBytes::from_str(name) }
            }
        }
    };

    // Owned vtable handle constructor for C callers: owned parameters accept
    // vtable-based objects, and the handle allocation must come from this
    // library so its allocator matches on free.
    let vtable_handle_new_fn = {
        let ctor_name = format_ident!("{first_prefix}_vtable_handle_new");
        quote! {
            /// Allocate an owned vtable handle from this library's allocator.
            ///
            /// The only sound way for non-Rust callers to create a handle for
            /// an owned parameter accepting a vtable-based object. The handle
            /// allocation is made by this library, so its consume and destroy
            /// paths may free it. Stack-allocated or foreign-heap vtable
            /// handles must only be passed to borrowed parameters.
            ///
            /// The vtable's `drop` callback (slot 0, if present) releases
            /// `user_data`; it must not free the handle itself.
            ///
            /// # Safety
            /// - `vtable` must point to a valid vtable for the trait matching
            ///   `type_tag`, starting with its `VtableHeader`.
            /// - `user_data` must stay valid until the vtable `drop` callback
            ///   runs.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #ctor_name(
                type_tag: u32,
                vtable: *const core::ffi::c_void,
                user_data: *const core::ffi::c_void,
            ) -> *mut core::ffi::c_void {
                ffier::ffier_handle_new(
                    type_tag,
                    ffier::VtableHandle {
                        vtable_ptr: vtable,
                        user_data,
                    },
                )
            }
        }
    };

    // Pass 3: Generate self-dispatch functions for exported traits.
    // For each trait with an @implementable entry, generate per-trait dispatching
    // C functions that read the type tag and dispatch to the concrete implementor.
    for (trait_name, info) in &trait_map {
        if let Some(impl_info) = &info.implementable {
            let cfg_attr = cfg_predicate_attr(impl_info.cfg_predicate.as_ref());
            let code = generate_self_dispatch_bridge(trait_name, info, &first_prefix, &bridge);
            all_code.push(wrap_cfg(cfg_attr, code));
        }
    }

    // Generate result names and static messages from packed result codes.
    let strerror_fn = generate_strerror_bridge(&first_prefix, &errors, &lib_crate);

    // Generate per-variant field getters for data-carrying error variants
    let error_getters = generate_error_getters(&first_prefix, &errors, &lib_crate);
    let error_factory = generate_error_factory(&first_prefix, &errors, &lib_crate);

    // Free functions for owned strings and paths (Box<str>, Box<Path>).
    let str_free_fn = generate_owned_free(&first_prefix);

    // Emit JSON schema to the user-specified path.
    if let Err(error) = emit_json(
        &first_prefix,
        primitives_prefix.as_deref(),
        &schema_output,
        &errors,
        &exportables,
        &implementables,
        &trait_impls,
        &enum_constants,
        &bitflags_constants,
        &value_structs,
        &constants,
        &free_fns,
    ) {
        return error.to_compile_error();
    }

    quote! {
        #dispatch_helpers

        #debug_fn

        #vtable_handle_new_fn

        #(#all_code)*

        #strerror_fn

        #error_getters

        #error_factory

        #str_free_fn

        #(#type_assertions)*
    }
}
