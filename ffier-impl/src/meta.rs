//! Metadata types for ffier's reflection-based architecture.
//!
//! `#[ffier::export]` emits a metadata macro containing structured tokens.
//! Generator proc macros (`generate`) parse
//! these tokens back into the types defined here, then produce code.

use ffier_schema::{LifetimeVariance, ThreadSafety};
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::{Ident, LitBool, LitStr, Token, ext::IdentExt, parse::ParseStream};

// ---------------------------------------------------------------------------
// String case conversion helpers
// ---------------------------------------------------------------------------

pub fn camel_to_snake(s: &str) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn camel_to_upper_snake(s: &str) -> String {
    camel_to_snake(s).to_ascii_uppercase()
}

pub fn snake_to_pascal(s: &str) -> String {
    s.split('_')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.extend(c);
                    s
                }
                None => String::new(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Peek helper
// ---------------------------------------------------------------------------

/// Peek at the `@tag` identifier from a metadata token stream without consuming it.
pub fn peek_meta_tag(input: &TokenStream) -> String {
    let mut iter = input.clone().into_iter();
    // Skip `@` punct
    if let Some(proc_macro2::TokenTree::Punct(p)) = iter.next()
        && p.as_char() == '@'
        && let Some(proc_macro2::TokenTree::Ident(id)) = iter.next()
    {
        return id.to_string();
    }
    String::new()
}

/// Peek at the type/trait name from a metadata token stream.
///
/// Looks for `name = IDENT` or `trait_name = IDENT` and returns the IDENT.
#[allow(dead_code)]
fn peek_meta_name(input: &TokenStream) -> String {
    let tokens: Vec<proc_macro2::TokenTree> = input.clone().into_iter().collect();
    for i in 0..tokens.len().saturating_sub(2) {
        if let proc_macro2::TokenTree::Ident(ref id) = tokens[i]
            && (id == "name" || id == "trait_name")
            && let proc_macro2::TokenTree::Punct(ref p) = tokens[i + 1]
            && p.as_char() == '='
            && let proc_macro2::TokenTree::Ident(ref name) = tokens[i + 2]
        {
            return name.to_string();
        }
    }
    "Unknown".to_string()
}

/// Peek at a specific `field = VALUE` from a metadata token stream.
/// VALUE can be an ident or a string literal.
pub fn peek_meta_field(input: &TokenStream, field: &str) -> String {
    let tokens: Vec<proc_macro2::TokenTree> = input.clone().into_iter().collect();
    for i in 0..tokens.len().saturating_sub(2) {
        if let proc_macro2::TokenTree::Ident(ref id) = tokens[i]
            && id == field
            && let proc_macro2::TokenTree::Punct(ref p) = tokens[i + 1]
            && p.as_char() == '='
        {
            // The value might be wrapped in a Delimiter::None group
            // (macro_rules! replayed captures produce these).
            let val = match &tokens[i + 2] {
                proc_macro2::TokenTree::Group(g)
                    if g.delimiter() == proc_macro2::Delimiter::None =>
                {
                    g.stream().into_iter().next()
                }
                other => Some(other.clone()),
            };
            match val {
                Some(proc_macro2::TokenTree::Ident(name)) => return name.to_string(),
                Some(proc_macro2::TokenTree::Literal(lit)) => {
                    let s = lit.to_string();
                    return s.trim_matches('"').to_string();
                }
                _ => {}
            }
        }
    }
    "Unknown".to_string()
}

// ---------------------------------------------------------------------------
// Lifetime erasure helpers
// ---------------------------------------------------------------------------

/// Replace all named lifetimes with `'static` in a parsed type.
///
/// Used by annotations to produce types that can be used at the FFI boundary
/// (reexport modules, bridge macros) without free lifetime params.
pub fn erase_lifetimes(ty: &syn::Type) -> syn::Type {
    use syn::visit_mut::VisitMut;
    struct Eraser;
    impl VisitMut for Eraser {
        fn visit_lifetime_mut(&mut self, lt: &mut syn::Lifetime) {
            *lt = syn::Lifetime::new("'static", lt.apostrophe);
        }
    }
    let mut ty = ty.clone();
    Eraser.visit_type_mut(&mut ty);
    ty
}

// ---------------------------------------------------------------------------
// Shared prefix helpers
// ---------------------------------------------------------------------------

/// Return `#[cfg(PRED)]` token stream from a cfg predicate, if present.
pub fn cfg_predicate_attr(cfg: Option<&TokenStream>) -> Option<TokenStream> {
    let pred = cfg?;
    Some(quote! { #[cfg(#pred)] })
}

/// Common prefix formatting for metadata types with a `prefix` field.
pub trait HasPrefix {
    fn prefix(&self) -> &str;

    /// `"{prefix}_"` — C function name prefix.
    fn fn_pfx(&self) -> String {
        format!("{}_", self.prefix())
    }
}

// ---------------------------------------------------------------------------
// Metadata types --- parsed from the metadata macro's token stream
// ---------------------------------------------------------------------------

pub struct MetaExportable {
    pub struct_name: Ident,
    pub struct_path: TokenStream,
    pub prefix: String,
    /// Stable type tag assigned in `library_definition!`. Nonzero when set.
    pub type_tag: u32,
    /// Lifetime parameters with their declared variance, in declaration order.
    pub lifetimes: Vec<(Ident, LifetimeVariance)>,
    /// Compiler-verified guarantees from the inherent export's annotations.
    pub thread_safety: ThreadSafety,
    pub methods: Vec<MetaMethod>,
    /// `#[cfg(...)]` predicate for the entire type (e.g. `feature = "x"`).
    /// `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

impl HasPrefix for MetaExportable {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

/// Default max dispatch branches before compile error (auto mode).
pub const DEFAULT_MAX_DISPATCH: u64 = 64;

/// How `impl Trait` params are dispatched across concrete types.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DispatchMode {
    /// Concrete dispatch with default branch limit. Over the limit → compile error.
    Auto,
    /// Force concrete dispatch, no branch limit.
    Concrete,
    /// Force vtable dispatch (requires `#[ffier::export]` on the trait).
    Vtable,
}

/// A bridge/rust type pair used in params and return types, parsed once when
/// the metadata is read.
#[derive(Clone)]
pub struct MetaTypePair {
    pub bridge_type: syn::Type,
    pub rust_type: syn::Type,
    /// When set, the type comes from a foreign ffier library.
    /// The tokens are the absolute crate path (e.g. `::other_lib`) whose
    /// `__FfierLocalToken` the type's conversion impls use, instead of the
    /// local library's.
    pub foreign_crate: Option<TokenStream>,
    /// C typedef name for the foreign handle type (e.g. `"FlForeignConfig"`).
    pub foreign_c_name: Option<String>,
    /// Set when the type is `Self::X`, an associated type of the trait whose
    /// method returns it.
    pub associated: Option<MetaAssociatedReturn>,
}

/// A trait method's return of `Self::{name}`, which implements the exported
/// trait `bound`.
#[derive(Clone)]
pub struct MetaAssociatedReturn {
    pub name: Ident,
    pub bound: Ident,
}

/// An associated type declared by an exported trait.
pub struct MetaAssociatedType {
    pub name: Ident,
    /// The exported trait every implementation's type implements.
    pub bound: Ident,
    /// Declared with a `'static` bound.
    pub requires_static: bool,
    /// `#[cfg(...)]` predicate of the type. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

/// `type {name} = {ty};` in an exported trait impl.
pub struct MetaAssociatedTypeBinding {
    pub name: Ident,
    pub ty: syn::Type,
    /// `#[cfg(...)]` predicate of the binding. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

pub struct MetaMethod {
    pub name: Ident,
    pub receiver: MetaReceiver,
    /// Explicit reference lifetime of a shared or mutable receiver.
    /// Elided and `'_` receivers use `None`.
    pub receiver_lifetime: Option<Ident>,
    /// Doc comment lines, verbatim.
    pub doc: Vec<String>,
    /// Method-level lifetime params (e.g. `[a, b]` from `fn foo<'a, 'b>(...)`).
    pub method_lifetimes: Vec<Ident>,
    pub params: Vec<MetaParam>,
    pub ret: MetaReturn,
    /// The return type as written (`()` for none).
    pub rust_ret: syn::Type,
    pub context: MetaMethodContext,
    /// `#[cfg(...)]` predicate tokens (e.g. `feature = "x"`). `None` = unconditional.
    pub cfg: Option<TokenStream>,
}

/// Context-specific fields that are always present together.
pub enum MetaMethodContext {
    /// Method from an exported struct impl or trait impl block.
    Exportable {
        ffi_name: String,
        /// Method annotated with `#[ffier(returns_self)]`.
        returns_self: bool,
    },
    /// Method from an exported trait definition.
    Trait {
        has_default: bool,
        index: usize,
        raw_handle: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MetaReceiver {
    None,
    Ref,
    Mut,
    Value,
}

impl MetaMethod {
    // --- Exportable context accessors ---

    pub fn ffi_name(&self) -> &str {
        match &self.context {
            MetaMethodContext::Exportable { ffi_name, .. } => ffi_name,
            MetaMethodContext::Trait { .. } => "",
        }
    }

    /// See [`MetaMethodContext::Exportable::returns_self`].
    pub fn returns_self(&self) -> bool {
        matches!(
            &self.context,
            MetaMethodContext::Exportable {
                returns_self: true,
                ..
            }
        )
    }

    pub fn doc(&self) -> &[String] {
        &self.doc
    }

    // --- Trait context accessors ---

    pub fn has_default(&self) -> bool {
        matches!(
            &self.context,
            MetaMethodContext::Trait {
                has_default: true,
                ..
            }
        )
    }

    pub fn index(&self) -> usize {
        match &self.context {
            MetaMethodContext::Trait { index, .. } => *index,
            MetaMethodContext::Exportable { .. } => 0,
        }
    }

    pub fn raw_handle(&self) -> bool {
        matches!(
            &self.context,
            MetaMethodContext::Trait {
                raw_handle: true,
                ..
            }
        )
    }

    // --- Return type accessors ---

    pub fn is_mut(&self) -> bool {
        self.receiver == MetaReceiver::Mut
    }

    /// Return `#[cfg(PRED)]` token stream if this method has a cfg predicate.
    pub fn cfg_attr(&self) -> Option<TokenStream> {
        cfg_predicate_attr(self.cfg.as_ref())
    }

    /// The associated type this trait method returns, alone or as a `Result`'s
    /// success type.
    pub fn associated_return(&self) -> Option<&MetaAssociatedReturn> {
        match &self.ret {
            MetaReturn::Value(tp) | MetaReturn::Result { ok: Some(tp), .. } => {
                tp.associated.as_ref()
            }
            _ => None,
        }
    }
}

pub struct MetaParam {
    pub name: Ident,
    pub kind: MetaParamKind,
}

/// How an `impl Trait` parameter is referenced at the call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImplTraitRefKind {
    /// `param: impl Trait` — by value, handle is consumed.
    Value,
    /// `param: &impl Trait` — shared reference, handle is borrowed.
    Ref,
    /// `param: &mut impl Trait` — mutable reference, handle is borrowed mutably.
    Mut,
}

/// How a fixed-size array parameter is passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayAccess {
    /// `[T; N]`: the elements are converted one by one and move to the callee.
    Owned,
    /// `&[T; N]`: the elements are reinterpreted in place and only read.
    Shared,
    /// `&mut [T; N]`: the elements are reinterpreted in place and may be written.
    Mut,
}

impl ArrayAccess {
    /// The metadata spelling (`owned`, `shared`, `mutable`).
    pub fn meta_ident(self) -> Ident {
        let name = match self {
            ArrayAccess::Owned => "owned",
            ArrayAccess::Shared => "shared",
            ArrayAccess::Mut => "mutable",
        };
        Ident::new(name, proc_macro2::Span::call_site())
    }
}

pub enum MetaParamKind {
    Regular(MetaTypePair),
    StrSlice,
    /// `&[T]` where T crosses the ABI by value (a primitive, value struct,
    /// enum, or bitflags) — expands to two C params (pointer to element array
    /// plus length). The `MetaTypePair` contains the element type (T, not
    /// &[T]).
    ValueSlice(MetaTypePair),
    /// `[T; N]`, `&[T; N]` or `&mut [T; N]` — a fixed-size array. One C
    /// parameter: the element pointer the C declaration's `T a[N]` decays to.
    /// `pair` carries the element type.
    FixedArray {
        pair: MetaTypePair,
        access: ArrayAccess,
        /// Element count. Carried explicitly because the ABI pointer does not
        /// encode it: only the callee's type does.
        len: usize,
        /// The borrow's own lifetime, when the source named one. Recorded so the
        /// generated client can keep it instead of eliding it to a fresh one.
        ref_lifetime: Option<Ident>,
    },
    /// `impl Trait` parameter — the generator resolves concrete dispatch
    /// types from the trait map built from `@trait_impl`/`@implementable` metadata entries.
    ImplTrait {
        trait_name: String,
        dispatch: DispatchMode,
        /// How the param is passed: by value, &, or &mut.
        ref_kind: ImplTraitRefKind,
        /// Lifetime arguments on the trait at this usage site (e.g. `["a"]` for `impl Snapshot<'a>`).
        trait_lifetime_args: Vec<Ident>,
        lifetime_bounds: Vec<Ident>,
        ref_lifetime: Option<Ident>,
    },
}

pub enum MetaReturn {
    Void,
    Never,
    ResultNeverOk {
        err_ident: String,
        /// The error type's bridge tokens, checked against the registered error.
        err_type: TokenStream,
    },
    Value(MetaTypePair),
    Result {
        ok: Option<MetaTypePair>,
        err_ident: String,
        /// The error type's bridge tokens, checked against the registered error.
        err_type: TokenStream,
    },
}

// ---------------------------------------------------------------------------
// Error metadata
// ---------------------------------------------------------------------------

pub struct MetaError {
    pub name: Ident,
    pub path: TokenStream,
    pub prefix: String,
    /// Stable type tag assigned in `library_definition!`. Nonzero when set.
    pub type_tag: u32,
    pub variants: Vec<MetaErrorVariant>,
}

impl HasPrefix for MetaError {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

pub struct MetaErrorVariant {
    pub name: Ident,
    pub code: u32,
    pub message: String,
    pub data: MetaErrorVariantData,
    /// Generated clients map codes they do not know to this variant.
    pub unknown: bool,
}

pub enum MetaErrorVariantData {
    Fieldless,
    Tuple(Vec<MetaErrorField>),
}

pub enum MetaErrorField {
    /// A marshalled field: its type as written, and the definition-site alias
    /// the bridge uses to check that the schema names the same type.
    Typed {
        rust_type: Box<syn::Type>,
        /// Only emitted, never inspected: the derive writes it with `$crate`
        /// paths, which parse only once the metadata macro expands.
        bridge_type: TokenStream,
    },
    Opaque,
}

impl ToTokens for MetaErrorVariantData {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        tokens.extend(match self {
            Self::Fieldless => quote! { fieldless },
            Self::Tuple(fields) => quote! { tuple [#(#fields),*] },
        });
    }
}

impl ToTokens for MetaErrorField {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        tokens.extend(match self {
            Self::Typed {
                rust_type,
                bridge_type,
            } => quote! { typed(rust_type = (#rust_type), bridge_type = (#bridge_type),) },
            Self::Opaque => quote! { opaque },
        });
    }
}

// ---------------------------------------------------------------------------
// Enum metadata
// ---------------------------------------------------------------------------

/// An exported enum, or a `bitflags!` type exported as the same constants.
pub struct MetaEnum {
    /// A `bitflags!` type, whose constants keep their UPPER_SNAKE names.
    pub bitflags: bool,
    pub name: Ident,
    pub bridge_type: TokenStream,
    pub prefix: String,
    /// The `#[repr(...)]` integer type (e.g. "u32", "u64").
    pub repr: String,
    pub variants: Vec<MetaEnumVariant>,
    /// `#[cfg(...)]` predicate for the entire enum. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

impl HasPrefix for MetaEnum {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

pub struct MetaEnumVariant {
    pub name: Ident,
    pub value: u64,
}

// ---------------------------------------------------------------------------
// Constant metadata
// ---------------------------------------------------------------------------

/// An exported `const` item with a literal value.
pub struct MetaConst {
    pub name: Ident,
    pub prefix: String,
    pub doc: Vec<String>,
    pub value: ffier_schema::ConstValue,
    /// `#[cfg(...)]` predicate for the constant. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

impl HasPrefix for MetaConst {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

/// Evaluate the declared type and literal initializer of an exported `const`.
///
/// Only literals are accepted: the proc macro cannot evaluate expressions.
pub fn const_value(ty: &syn::Type, expr: &syn::Expr) -> syn::Result<ffier_schema::ConstValue> {
    use ffier_schema::ConstValue;

    let ty = crate::types::unwrap_invisible_group(ty);
    let expr = unwrap_expr_group(expr);
    let unsupported = || {
        syn::Error::new_spanned(
            ty,
            "ffier: exported constants must have type `bool`, `&str`, `&'static str`, \
             a primitive integer or `f32`/`f64`",
        )
    };

    if let syn::Type::Reference(reference) = ty {
        let elem = crate::types::unwrap_invisible_group(&reference.elem);
        let is_str = matches!(elem, syn::Type::Path(p) if p.path.is_ident("str"));
        let static_lifetime = reference
            .lifetime
            .as_ref()
            .is_none_or(|lifetime| lifetime.ident == "static");
        if !is_str || reference.mutability.is_some() || !static_lifetime {
            return Err(unsupported());
        }
        let syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(lit),
            ..
        }) = expr
        else {
            return Err(literal_error(expr, "a string literal"));
        };
        let value = lit.value();
        if value.contains('\0') {
            return Err(syn::Error::new_spanned(
                lit,
                "ffier: exported string constants cannot contain NUL bytes",
            ));
        }
        return Ok(ConstValue::Str { value });
    }

    let syn::Type::Path(type_path) = ty else {
        return Err(unsupported());
    };
    let name = type_path
        .path
        .get_ident()
        .ok_or_else(unsupported)?
        .to_string();
    if !matches!(
        name.as_str(),
        "bool"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "usize"
            | "f32"
            | "f64"
    ) {
        return Err(unsupported());
    }

    // A negative literal is a unary minus applied to a literal.
    let (negative, literal) = match expr {
        syn::Expr::Unary(syn::ExprUnary {
            op: syn::UnOp::Neg(_),
            expr: inner,
            ..
        }) => (true, unwrap_expr_group(inner)),
        other => (false, other),
    };
    let lit = match literal {
        syn::Expr::Lit(syn::ExprLit { lit, .. }) => lit,
        _ => return Err(literal_error(expr, "a literal")),
    };
    let wrong_literal = |kind: &str| literal_error(expr, kind);

    match name.as_str() {
        "bool" => match (lit, negative) {
            (syn::Lit::Bool(b), false) => Ok(ConstValue::Bool { value: b.value }),
            _ => Err(wrong_literal("`true` or `false`")),
        },
        "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => {
            let syn::Lit::Int(int) = lit else {
                return Err(wrong_literal("an integer literal"));
            };
            // Parse as the declared type, so out-of-range values and a sign
            // on an unsigned type are rejected by the type itself.
            macro_rules! int_value {
                ($ty:ty, $variant:ident, $wide:ty) => {{
                    let text =
                        format!("{}{}", if negative { "-" } else { "" }, int.base10_digits());
                    let value = text.parse::<$ty>().map_err(|_| {
                        syn::Error::new_spanned(
                            expr,
                            format!("ffier: `{text}` does not fit in `{name}`"),
                        )
                    })?;
                    ConstValue::$variant {
                        rust_type: name,
                        value: value as $wide,
                    }
                }};
            }
            Ok(match name.as_str() {
                "i8" => int_value!(i8, Int, i64),
                "i16" => int_value!(i16, Int, i64),
                "i32" => int_value!(i32, Int, i64),
                "i64" => int_value!(i64, Int, i64),
                "isize" => int_value!(isize, Int, i64),
                "u8" => int_value!(u8, Uint, u64),
                "u16" => int_value!(u16, Uint, u64),
                "u32" => int_value!(u32, Uint, u64),
                "u64" => int_value!(u64, Uint, u64),
                _ => int_value!(usize, Uint, u64),
            })
        }
        "f32" | "f64" => {
            // `1f64` is lexed as an integer literal with a float suffix.
            let digits = match lit {
                syn::Lit::Float(float) => float.base10_digits().to_string(),
                syn::Lit::Int(int) if matches!(int.suffix(), "f32" | "f64") => {
                    int.base10_digits().to_string()
                }
                _ => return Err(wrong_literal("a floating-point literal")),
            };
            let invalid = || syn::Error::new_spanned(expr, "ffier: invalid floating-point literal");
            let magnitude: f64 = if name == "f32" {
                f64::from(digits.parse::<f32>().map_err(|_| invalid())?)
            } else {
                digits.parse().map_err(|_| invalid())?
            };
            if !magnitude.is_finite() {
                return Err(syn::Error::new_spanned(
                    expr,
                    "ffier: constant is not a finite number",
                ));
            }
            Ok(ConstValue::Float {
                rust_type: name,
                value: if negative { -magnitude } else { magnitude },
            })
        }
        _ => unreachable!("type name checked above"),
    }
}

fn literal_error(expr: &syn::Expr, expected: &str) -> syn::Error {
    syn::Error::new_spanned(
        expr,
        format!(
            "ffier: exported constants must be initialized with {expected} of the declared type"
        ),
    )
}

/// Strip the invisible and parenthesized groups `macro_rules!` wraps around
/// captured expressions.
fn unwrap_expr_group(mut expr: &syn::Expr) -> &syn::Expr {
    while let syn::Expr::Group(syn::ExprGroup { expr: inner, .. })
    | syn::Expr::Paren(syn::ExprParen { expr: inner, .. }) = expr
    {
        expr = inner;
    }
    expr
}

// ---------------------------------------------------------------------------
// Value struct metadata
// ---------------------------------------------------------------------------

/// A fixed-layout `#[repr(C)]` struct exported by value.
pub struct MetaValueStruct {
    pub name: Ident,
    pub bridge_type: TokenStream,
    pub prefix: String,
    /// Lifetime parameters, in declaration order.
    pub lifetimes: Vec<Ident>,
    pub fields: Vec<MetaValueField>,
    /// `#[cfg(...)]` predicate for the entire struct. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

pub struct MetaValueField {
    pub name: Ident,
    pub bridge_type: syn::Type,
    /// The field's type as written, read by the schema generator.
    pub rust_type: syn::Type,
}

impl HasPrefix for MetaValueStruct {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

/// Strip one outer `Option<...>` wrapper from a type.
///
/// The metadata `bridge_type` for `Result<Option<T>, E>` keeps the `Option`
/// so the schema can record it; C signatures need the bare `T`.
pub fn option_inner(ty: &syn::Type) -> Option<&syn::Type> {
    let syn::Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != "Option" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    let syn::GenericArgument::Type(inner) = args.args.first()? else {
        return None;
    };
    Some(inner)
}

/// Classify a return type that wraps a registered value struct in `Option`.
///
/// Returns `Some(inner)` for `Option<ValueStruct>`, where `inner` is the value
/// struct type without the `Option` wrapper. Everything else — including
/// `Option<BorrowedFd>` and `Option<&str>`, which already have `FfiType` impls —
/// returns `None`.
///
/// The input is the *Rust* type: callers that emit code must strip the wrapper
/// from `bridge_type` instead, so the inner type stays definition-site resolved.
pub fn option_value_struct_inner<'a>(
    ty: &'a syn::Type,
    value_names: &std::collections::HashSet<String>,
) -> Option<&'a syn::Type> {
    let inner = option_inner(ty)?;
    let name = type_last_name(inner)?;
    value_names.contains(&name).then_some(inner)
}

// ---------------------------------------------------------------------------
// Free function metadata
// ---------------------------------------------------------------------------

pub struct MetaFreeFunction {
    pub name: Ident,
    pub fn_path: TokenStream,
    pub prefix: String,
    pub ffi_name: String,
    pub methods: Vec<MetaMethod>,
    /// `#[cfg(...)]` predicate for the entire free function. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

impl HasPrefix for MetaFreeFunction {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

// ---------------------------------------------------------------------------
// Implementable metadata
// ---------------------------------------------------------------------------

pub struct MetaImplementable {
    pub trait_name: Ident,
    pub trait_path: TokenStream,
    pub prefix: String,
    /// Stable type tag assigned in `library_definition!`. Nonzero when set.
    pub type_tag: u32,
    pub wrapper_name: TokenStream,
    /// Lifetime parameters on the trait definition (e.g. `[a]` for `trait Snapshot<'a>`).
    pub trait_lifetimes: Vec<Ident>,
    pub associated_types: Vec<MetaAssociatedType>,
    pub methods: Vec<MetaMethod>,
    /// Number of methods that belong to this trait (not supertrait methods).
    /// The first `own_method_count` entries in `methods` are this trait's
    /// own methods; the rest are from supertrait `supers(...)` blocks.
    pub own_method_count: usize,
    /// Optional blessing tag for well-known types (e.g. `"error_trait"`).
    pub bless: Option<String>,
    /// Number of virtual method slots, including reserved gaps but excluding drop.
    pub num_slots: usize,
    /// If true, no vtable wrapper type is generated. C callers cannot
    /// implement this trait — only concrete Rust implementors are dispatched.
    /// Useful for marker traits and traits with supertrait bounds.
    pub no_vtable: bool,
    /// Native Send/Sync supertraits on the trait definition.
    pub thread_safety: ThreadSafety,
    /// `#[cfg(...)]` predicate for the entire trait. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

impl HasPrefix for MetaImplementable {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

// ---------------------------------------------------------------------------
// Trait impl metadata (impl Trait for Struct, exported via C ABI)
// ---------------------------------------------------------------------------

pub struct MetaTraitImpl {
    pub trait_name: Ident,
    pub struct_name: Ident,
    pub struct_path: TokenStream,
    pub trait_path: TokenStream,
    pub prefix: String,
    /// Lifetime params from the impl block (e.g. `[a]` from `impl<'a> Trait<'a> for Struct<'a>`).
    pub lifetimes: Vec<Ident>,
    /// Lifetime arguments on the trait (e.g. `["static"]` from `impl Trait<'static> for Struct`,
    /// or `["a"]` from `impl<'a> Trait<'a> for Struct<'a>`). May differ from `lifetimes`.
    pub trait_lifetime_args: Vec<String>,
    /// Lifetime arguments on the struct type (e.g. `["a"]` from `impl<'a> Trait<'a> for View<'a>`,
    /// or `[]` from `impl<'a> Trait<'a> for Widget`). Used to correctly parameterize the struct
    /// in generated impl blocks — only the struct's own lifetimes, not the impl block's.
    pub struct_lifetime_args: Vec<String>,
    /// `type X = T;` items of the impl, as written.
    pub associated_types: Vec<MetaAssociatedTypeBinding>,
    pub methods: Vec<MetaMethod>,
    /// `#[cfg(...)]` predicate for the entire trait impl. `None` = unconditional.
    pub cfg_predicate: Option<TokenStream>,
}

impl HasPrefix for MetaTraitImpl {
    fn prefix(&self) -> &str {
        &self.prefix
    }
}

// ---------------------------------------------------------------------------
// Parsing --- from token stream back to metadata types
// ---------------------------------------------------------------------------

// Helper: parse `key = value` where key must match expected
fn expect_key(input: ParseStream, expected: &str) -> syn::Result<()> {
    let key: Ident = input.parse()?;
    if key != expected {
        return Err(syn::Error::new(
            key.span(),
            format!("expected `{expected}`, got `{key}`"),
        ));
    }
    input.parse::<Token![=]>()?;
    Ok(())
}

fn parse_comma(input: ParseStream) -> syn::Result<()> {
    if !input.is_empty() && input.peek(Token![,]) {
        input.parse::<Token![,]>()?;
    }
    Ok(())
}

fn parse_parenthesized_tokens(input: ParseStream) -> syn::Result<TokenStream> {
    let content;
    syn::parenthesized!(content in input);
    content.parse()
}

/// A parenthesized type, parsed once here so every consumer gets a `syn::Type`.
fn parse_parenthesized_type(input: ParseStream) -> syn::Result<syn::Type> {
    let content;
    syn::parenthesized!(content in input);
    content.parse()
}

fn parse_bool(input: ParseStream) -> syn::Result<bool> {
    let lit: LitBool = input.parse()?;
    Ok(lit.value())
}

fn parse_thread_safety(input: ParseStream) -> syn::Result<ThreadSafety> {
    expect_key(input, "send")?;
    let send = parse_bool(input)?;
    parse_comma(input)?;
    expect_key(input, "sync")?;
    let sync = parse_bool(input)?;
    parse_comma(input)?;
    Ok(ThreadSafety { send, sync })
}

fn parse_string(input: ParseStream) -> syn::Result<String> {
    let lit: LitStr = input.parse()?;
    Ok(lit.value())
}

/// Parse an optional `cfg_predicate = (predicate tokens),` field from the end
/// of a metadata blob.
fn parse_optional_cfg_predicate(input: ParseStream) -> syn::Result<Option<TokenStream>> {
    if !input.is_empty() && input.peek(Ident) {
        let fork = input.fork();
        if fork.parse::<Ident>().is_ok_and(|id| id == "cfg_predicate") {
            input.parse::<Ident>()?; // cfg_predicate
            input.parse::<Token![=]>()?;
            let tokens = parse_parenthesized_tokens(input)?;
            crate::cfg::from_tokens(&tokens)?;
            parse_comma(input)?;
            return Ok(Some(tokens));
        }
    }
    Ok(None)
}

/// Parse a `(predicate tokens)` group, empty for an unconditional item.
fn parse_optional_parenthesized_cfg(input: ParseStream) -> syn::Result<Option<TokenStream>> {
    let tokens = parse_parenthesized_tokens(input)?;
    if tokens.is_empty() {
        return Ok(None);
    }
    crate::cfg::from_tokens(&tokens)?;
    Ok(Some(tokens))
}

/// Parse a comma-separated list inside the given delimiter.
fn parse_delimited_list<T>(
    content: ParseStream,
    mut parse_item: impl FnMut(ParseStream) -> syn::Result<T>,
) -> syn::Result<Vec<T>> {
    let mut items = Vec::new();
    while !content.is_empty() {
        items.push(parse_item(content)?);
        if !content.is_empty() && content.peek(Token![,]) {
            content.parse::<Token![,]>()?;
        }
    }
    Ok(items)
}

/// Parse a `[item, item, ...]` list.
fn parse_bracketed_list<T>(
    input: ParseStream,
    parse_item: impl FnMut(ParseStream) -> syn::Result<T>,
) -> syn::Result<Vec<T>> {
    let content;
    syn::bracketed!(content in input);
    parse_delimited_list(&content, parse_item)
}

/// Parse a `(item, item, ...)` list.
fn parse_parenthesized_list<T>(
    input: ParseStream,
    parse_item: impl FnMut(ParseStream) -> syn::Result<T>,
) -> syn::Result<Vec<T>> {
    let content;
    syn::parenthesized!(content in input);
    parse_delimited_list(&content, parse_item)
}

impl syn::parse::Parse for MetaExportable {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        // @exported_impl
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_impl" {
            return Err(syn::Error::new(tag.span(), "expected `exported_impl`"));
        }
        parse_comma(input)?;

        expect_key(input, "name")?;
        let struct_name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "struct_path")?;
        let struct_path = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "type_tag")?;
        let type_tag: syn::LitInt = input.parse()?;
        let type_tag = type_tag.base10_parse::<u32>()?;
        parse_comma(input)?;

        expect_key(input, "lifetimes")?;
        let lifetimes = parse_parenthesized_list(input, |inner| {
            let content;
            syn::parenthesized!(content in inner);
            let name = content.parse::<Ident>()?;
            parse_comma(&content)?;
            let variance = content.parse::<Ident>()?;
            let variance = match variance.to_string().as_str() {
                "covariant" => LifetimeVariance::Covariant,
                "contravariant" => LifetimeVariance::Contravariant,
                "invariant" => LifetimeVariance::Invariant,
                _ => {
                    return Err(syn::Error::new_spanned(
                        variance,
                        "expected lifetime variance",
                    ));
                }
            };
            if !content.is_empty() {
                return Err(content.error("unexpected lifetime metadata"));
            }
            Ok((name, variance))
        })?;
        parse_comma(input)?;

        let thread_safety = parse_thread_safety(input)?;

        expect_key(input, "methods")?;
        let methods = parse_bracketed_list(input, |inner| inner.parse::<MetaMethod>())?;
        parse_comma(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaExportable {
            struct_name,
            struct_path,
            prefix,
            type_tag,
            lifetimes,
            thread_safety,
            methods,
            cfg_predicate,
        })
    }
}

impl syn::parse::Parse for MetaMethod {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let content;
        syn::braced!(content in input);
        let input = &content;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "doc")?;
        let doc = parse_bracketed_list(input, parse_string)?;
        parse_comma(input)?;

        expect_key(input, "receiver")?;
        let receiver = {
            let r: Ident = input.parse()?;
            match r.to_string().as_str() {
                "none" => MetaReceiver::None,
                "r#ref" | "ref" => MetaReceiver::Ref,
                "r#mut" | "mut" => MetaReceiver::Mut,
                "value" => MetaReceiver::Value,
                other => {
                    return Err(syn::Error::new(
                        r.span(),
                        format!("unknown receiver `{other}`"),
                    ));
                }
            }
        };
        parse_comma(input)?;

        expect_key(input, "receiver_lifetime")?;
        let receiver_lifetimes = parse_bracketed_list(input, Ident::parse_any)?;
        if receiver_lifetimes.len() > 1 {
            return Err(input.error("receiver has more than one lifetime"));
        }
        let receiver_lifetime = receiver_lifetimes.into_iter().next();
        parse_comma(input)?;

        // Parse kind-specific fields based on the explicit method_kind tag.
        expect_key(input, "method_kind")?;
        let kind_tag: Ident = input.parse()?;
        parse_comma(input)?;

        let context = match kind_tag.to_string().as_str() {
            "r#impl" | "impl" => {
                expect_key(input, "ffi_name")?;
                let ffi_name = parse_string(input)?;
                parse_comma(input)?;

                expect_key(input, "returns_self")?;
                let returns_self = parse_bool(input)?;
                parse_comma(input)?;

                MetaMethodContext::Exportable {
                    ffi_name,
                    returns_self,
                }
            }
            "definition" => {
                expect_key(input, "has_default")?;
                let has_default = parse_bool(input)?;
                parse_comma(input)?;

                expect_key(input, "index")?;
                let index_lit: syn::LitInt = input.parse()?;
                let index = index_lit.base10_parse::<usize>()?;
                // Slot count is index + 1, stored as u16 in the vtable header.
                if index >= usize::from(u16::MAX) {
                    return Err(syn::Error::new_spanned(
                        index_lit,
                        "vtable index must leave room for the slot count to fit \
                         in u16, because the vtable header stores it as u16",
                    ));
                }
                parse_comma(input)?;

                expect_key(input, "raw_handle")?;
                let raw_handle = parse_bool(input)?;
                parse_comma(input)?;

                MetaMethodContext::Trait {
                    has_default,
                    index,
                    raw_handle,
                }
            }
            other => {
                return Err(syn::Error::new(
                    kind_tag.span(),
                    format!("unknown method_kind `{other}`, expected `impl` or `definition`"),
                ));
            }
        };

        expect_key(input, "method_lifetimes")?;
        let method_lifetimes = parse_bracketed_list(input, |inner| inner.parse::<Ident>())?;
        parse_comma(input)?;

        expect_key(input, "params")?;
        let params = parse_bracketed_list(input, |inner| inner.parse::<MetaParam>())?;
        parse_comma(input)?;

        expect_key(input, "ret")?;
        let ret = input.parse::<MetaReturn>()?;
        parse_comma(input)?;

        expect_key(input, "rust_ret")?;
        let rust_ret = parse_parenthesized_type(input)?;
        parse_comma(input)?;

        // Optional: cfg = (predicate tokens),
        let cfg = if !input.is_empty() && input.peek(Ident) {
            let fork = input.fork();
            if fork.parse::<Ident>().is_ok_and(|id| id == "cfg") {
                input.parse::<Ident>()?; // cfg
                input.parse::<Token![=]>()?;
                let tokens = parse_parenthesized_tokens(input)?;
                crate::cfg::from_tokens(&tokens)?;
                parse_comma(input)?;
                Some(tokens)
            } else {
                None
            }
        } else {
            None
        };

        Ok(MetaMethod {
            name,
            receiver,
            receiver_lifetime,
            doc,
            method_lifetimes,
            params,
            ret,
            rust_ret,
            context,
            cfg,
        })
    }
}

/// Parse `bridge_type = (...), rust_type = (...), [foreign_crate = (...),] [foreign_c_name = (...),]
/// [associated = (Name, Bound),]` type pair.
fn parse_type_pair(input: ParseStream) -> syn::Result<MetaTypePair> {
    expect_key(input, "bridge_type")?;
    let bridge_type = parse_parenthesized_type(input)?;
    parse_comma(input)?;
    expect_key(input, "rust_type")?;
    let rust_type = parse_parenthesized_type(input)?;
    parse_comma(input)?;
    // Optional: foreign_crate = (tokens),
    let foreign_crate = if input.peek(Ident)
        && input
            .fork()
            .parse::<Ident>()
            .is_ok_and(|id| id == "foreign_crate")
    {
        expect_key(input, "foreign_crate")?;
        let fc = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;
        Some(fc)
    } else {
        None
    };
    // Optional: foreign_c_name = (literal),
    let foreign_c_name = if input.peek(Ident)
        && input
            .fork()
            .parse::<Ident>()
            .is_ok_and(|id| id == "foreign_c_name")
    {
        expect_key(input, "foreign_c_name")?;
        let content;
        syn::parenthesized!(content in input);
        let lit: syn::LitStr = content.parse()?;
        parse_comma(input)?;
        Some(lit.value())
    } else {
        None
    };
    // Optional: associated = (Name, Bound),
    let associated = if input.peek(Ident)
        && input
            .fork()
            .parse::<Ident>()
            .is_ok_and(|id| id == "associated")
    {
        expect_key(input, "associated")?;
        let content;
        syn::parenthesized!(content in input);
        let name: Ident = content.parse()?;
        content.parse::<Token![,]>()?;
        let bound: Ident = content.parse()?;
        parse_comma(input)?;
        Some(MetaAssociatedReturn { name, bound })
    } else {
        None
    };
    Ok(MetaTypePair {
        bridge_type,
        rust_type,
        foreign_crate,
        foreign_c_name,
        associated,
    })
}

impl syn::parse::Parse for MetaParam {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let content;
        syn::braced!(content in input);
        let input = &content;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "kind")?;
        let kind_ident: Ident = input.parse()?;
        let kind = match kind_ident.to_string().as_str() {
            "regular" => {
                parse_comma(input)?;
                let types = parse_type_pair(input)?;
                MetaParamKind::Regular(types)
            }
            "str_slice" => {
                parse_comma(input)?;
                MetaParamKind::StrSlice
            }
            "value_slice" => {
                parse_comma(input)?;
                let types = parse_type_pair(input)?;
                MetaParamKind::ValueSlice(types)
            }
            // `access` precedes the type pair: the parser reads the kind's
            // own fields before the shared pair.
            "fixed_array" => {
                parse_comma(input)?;
                expect_key(input, "access")?;
                let access: Ident = input.parse()?;
                let access = match access.to_string().as_str() {
                    "owned" => ArrayAccess::Owned,
                    "shared" => ArrayAccess::Shared,
                    "mutable" => ArrayAccess::Mut,
                    other => {
                        return Err(syn::Error::new(
                            access.span(),
                            format!("unknown array access `{other}`"),
                        ));
                    }
                };
                parse_comma(input)?;
                expect_key(input, "len")?;
                let len: syn::LitInt = input.parse()?;
                parse_comma(input)?;
                expect_key(input, "ref_lifetime")?;
                let ref_lifetime = parse_bracketed_list(input, Ident::parse_any)?;
                if ref_lifetime.len() > 1 {
                    return Err(input.error("array borrow has more than one lifetime"));
                }
                let ref_lifetime = ref_lifetime.into_iter().next();
                parse_comma(input)?;
                let types = parse_type_pair(input)?;
                MetaParamKind::FixedArray {
                    pair: types,
                    access,
                    len: len.base10_parse()?,
                    ref_lifetime,
                }
            }
            "impl_trait" => {
                parse_comma(input)?;
                expect_key(input, "trait_name")?;
                let trait_name = parse_string(input)?;
                parse_comma(input)?;
                expect_key(input, "dispatch")?;
                let dispatch_ident: Ident = input.parse()?;
                let dispatch = match dispatch_ident.to_string().as_str() {
                    "auto" => DispatchMode::Auto,
                    "concrete" => DispatchMode::Concrete,
                    "vtable" => DispatchMode::Vtable,
                    other => {
                        return Err(syn::Error::new(
                            dispatch_ident.span(),
                            format!("unknown dispatch mode `{other}`"),
                        ));
                    }
                };
                parse_comma(input)?;
                expect_key(input, "ref_kind")?;
                let ref_kind_ident: Ident = input.parse()?;
                let ref_kind = match ref_kind_ident.to_string().as_str() {
                    "value" => ImplTraitRefKind::Value,
                    "r#ref" | "ref" => ImplTraitRefKind::Ref,
                    "r#mut" | "mut" => ImplTraitRefKind::Mut,
                    other => {
                        return Err(syn::Error::new(
                            ref_kind_ident.span(),
                            format!("unknown ref_kind `{other}`"),
                        ));
                    }
                };
                parse_comma(input)?;
                expect_key(input, "trait_lifetime_args")?;
                let trait_lifetime_args = parse_bracketed_list(input, Ident::parse_any)?;
                parse_comma(input)?;
                expect_key(input, "lifetime_bounds")?;
                let lifetime_bounds = parse_bracketed_list(input, Ident::parse_any)?;
                parse_comma(input)?;
                expect_key(input, "ref_lifetime")?;
                let reference = parse_bracketed_list(input, Ident::parse_any)?;
                if reference.len() > 1 {
                    return Err(input.error("impl Trait reference has more than one lifetime"));
                }
                let ref_lifetime = reference.into_iter().next();
                parse_comma(input)?;
                MetaParamKind::ImplTrait {
                    trait_name,
                    dispatch,
                    ref_kind,
                    trait_lifetime_args,
                    lifetime_bounds,
                    ref_lifetime,
                }
            }
            other => {
                return Err(syn::Error::new(
                    kind_ident.span(),
                    format!("unknown param kind `{other}`"),
                ));
            }
        };

        Ok(MetaParam { name, kind })
    }
}

impl syn::parse::Parse for MetaReturn {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let kind: Ident = input.parse()?;
        match kind.to_string().as_str() {
            "void" => Ok(MetaReturn::Void),
            "never" => Ok(MetaReturn::Never),
            "result_never_ok" => {
                let content;
                syn::parenthesized!(content in input);
                expect_key(&content, "err_ident")?;
                let err_ident = parse_string(&content)?;
                parse_comma(&content)?;
                expect_key(&content, "err_type")?;
                let err_type = parse_parenthesized_tokens(&content)?;
                parse_comma(&content)?;
                Ok(MetaReturn::ResultNeverOk {
                    err_ident,
                    err_type,
                })
            }
            "value" => {
                let content;
                syn::parenthesized!(content in input);
                let tp = parse_type_pair(&content)?;
                Ok(MetaReturn::Value(tp))
            }
            "result" => {
                let content;
                syn::parenthesized!(content in input);

                expect_key(&content, "ok")?;
                let ok_kind: Ident = content.parse()?;
                let ok = if ok_kind == "void" {
                    None
                } else if ok_kind == "some" {
                    let inner;
                    syn::parenthesized!(inner in content);
                    Some(parse_type_pair(&inner)?)
                } else {
                    return Err(syn::Error::new(ok_kind.span(), "expected `void` or `some`"));
                };
                content.parse::<Token![,]>()?;

                expect_key(&content, "err_ident")?;
                let err_ident = parse_string(&content)?;
                parse_comma(&content)?;
                expect_key(&content, "err_type")?;
                let err_type = parse_parenthesized_tokens(&content)?;
                parse_comma(&content)?;

                Ok(MetaReturn::Result {
                    ok,
                    err_ident,
                    err_type,
                })
            }
            other => Err(syn::Error::new(
                kind.span(),
                format!("unknown return kind `{other}`"),
            )),
        }
    }
}

// ---------------------------------------------------------------------------
// Error metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaError {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_error" {
            return Err(syn::Error::new(tag.span(), "expected `exported_error`"));
        }
        parse_comma(input)?;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "path")?;
        let path = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "type_tag")?;
        let type_tag: syn::LitInt = input.parse()?;
        let type_tag = type_tag.base10_parse::<u32>()?;
        parse_comma(input)?;

        expect_key(input, "variants")?;
        let variants = parse_bracketed_list(input, |content| {
            let inner;
            syn::braced!(inner in content);
            expect_key(&inner, "name")?;
            let name: Ident = inner.parse()?;
            parse_comma(&inner)?;
            expect_key(&inner, "code")?;
            let code: syn::LitInt = inner.parse()?;
            let code = code.base10_parse::<u32>()?;
            parse_comma(&inner)?;
            expect_key(&inner, "message")?;
            let message = parse_string(&inner)?;
            parse_comma(&inner)?;
            expect_key(&inner, "data")?;
            let data = inner.parse()?;
            parse_comma(&inner)?;
            expect_key(&inner, "unknown")?;
            let unknown = inner.parse::<syn::LitBool>()?.value;
            parse_comma(&inner)?;
            Ok(MetaErrorVariant {
                name,
                code,
                message,
                data,
                unknown,
            })
        })?;
        parse_comma(input)?;

        Ok(MetaError {
            name,
            path,
            prefix,
            type_tag,
            variants,
        })
    }
}

impl syn::parse::Parse for MetaErrorVariantData {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let kind: Ident = input.parse()?;
        match kind.to_string().as_str() {
            "fieldless" => Ok(Self::Fieldless),
            "tuple" => Ok(Self::Tuple(parse_bracketed_list(input, |content| {
                content.parse()
            })?)),
            _ => Err(syn::Error::new(
                kind.span(),
                "expected `fieldless` or `tuple`",
            )),
        }
    }
}

impl syn::parse::Parse for MetaErrorField {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let kind: Ident = input.parse()?;
        match kind.to_string().as_str() {
            "typed" => {
                let content;
                syn::parenthesized!(content in input);
                expect_key(&content, "rust_type")?;
                let rust_type = Box::new(parse_parenthesized_type(&content)?);
                parse_comma(&content)?;
                expect_key(&content, "bridge_type")?;
                let bridge_type = parse_parenthesized_tokens(&content)?;
                parse_comma(&content)?;
                Ok(Self::Typed {
                    rust_type,
                    bridge_type,
                })
            }
            "opaque" => Ok(Self::Opaque),
            _ => Err(syn::Error::new(kind.span(), "expected `typed` or `opaque`")),
        }
    }
}

// ---------------------------------------------------------------------------
// Enum metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaEnum {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        let bitflags = match tag.to_string().as_str() {
            "exported_enum" => false,
            "exported_bitflags" => true,
            _ => {
                let msg = "expected `exported_enum` or `exported_bitflags`";
                return Err(syn::Error::new(tag.span(), msg));
            }
        };
        parse_comma(input)?;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "bridge_type")?;
        let bridge_type = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "repr")?;
        let repr = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "variants")?;
        let variants = parse_bracketed_list(input, |content| {
            let inner;
            syn::braced!(inner in content);
            expect_key(&inner, "name")?;
            let name: Ident = inner.parse()?;
            parse_comma(&inner)?;
            expect_key(&inner, "value")?;
            let value: syn::LitInt = inner.parse()?;
            let value = value.base10_parse::<u64>()?;
            parse_comma(&inner)?;
            Ok(MetaEnumVariant { name, value })
        })?;
        parse_comma(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaEnum {
            bitflags,
            name,
            bridge_type,
            prefix,
            repr,
            variants,
            cfg_predicate,
        })
    }
}

// ---------------------------------------------------------------------------
// Constant metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaConst {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_const" {
            return Err(syn::Error::new(tag.span(), "expected `exported_const`"));
        }
        parse_comma(input)?;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "doc")?;
        let doc = parse_bracketed_list(input, parse_string)?;
        parse_comma(input)?;

        expect_key(input, "rust_type")?;
        let rust_type = parse_parenthesized_type(input)?;
        parse_comma(input)?;

        expect_key(input, "value")?;
        let content;
        syn::parenthesized!(content in input);
        let expr: syn::Expr = content.parse()?;
        let value = const_value(&rust_type, &expr)?;
        parse_comma(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaConst {
            name,
            prefix,
            doc,
            value,
            cfg_predicate,
        })
    }
}

// ---------------------------------------------------------------------------
// Value struct metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaValueStruct {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_value" {
            return Err(syn::Error::new(tag.span(), "expected `exported_value`"));
        }
        parse_comma(input)?;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "bridge_type")?;
        let bridge_type = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "lifetimes")?;
        let lifetimes = parse_bracketed_list(input, Ident::parse_any)?;
        parse_comma(input)?;

        expect_key(input, "fields")?;
        let fields = parse_bracketed_list(input, |content| {
            let inner;
            syn::braced!(inner in content);
            expect_key(&inner, "name")?;
            let field_name: Ident = inner.parse()?;
            parse_comma(&inner)?;
            expect_key(&inner, "bridge_type")?;
            let bridge_type = parse_parenthesized_type(&inner)?;
            parse_comma(&inner)?;
            expect_key(&inner, "rust_type")?;
            let rust_type = parse_parenthesized_type(&inner)?;
            parse_comma(&inner)?;
            Ok(MetaValueField {
                name: field_name,
                bridge_type,
                rust_type,
            })
        })?;
        parse_comma(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaValueStruct {
            name,
            bridge_type,
            prefix,
            lifetimes,
            fields,
            cfg_predicate,
        })
    }
}

// ---------------------------------------------------------------------------
// Free function metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaFreeFunction {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_fn" {
            return Err(syn::Error::new(tag.span(), "expected `exported_fn`"));
        }
        parse_comma(input)?;

        expect_key(input, "name")?;
        let name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "fn_path")?;
        let fn_path = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "ffi_name")?;
        let ffi_name = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "methods")?;
        let methods = parse_bracketed_list(input, |inner| inner.parse::<MetaMethod>())?;
        parse_comma(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaFreeFunction {
            name,
            fn_path,
            prefix,
            ffi_name,
            methods,
            cfg_predicate,
        })
    }
}

// ---------------------------------------------------------------------------
// Implementable metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaImplementable {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_trait" {
            return Err(syn::Error::new(tag.span(), "expected `exported_trait`"));
        }
        parse_comma(input)?;

        expect_key(input, "trait_name")?;
        let trait_name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "trait_path")?;
        let trait_path = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "type_tag")?;
        let type_tag: syn::LitInt = input.parse()?;
        let type_tag = type_tag.base10_parse::<u32>()?;
        parse_comma(input)?;

        expect_key(input, "wrapper_name")?;
        let wrapper_name = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "trait_lifetimes")?;
        let trait_lifetimes = parse_parenthesized_list(input, |inner| inner.parse::<Ident>())?;
        parse_comma(input)?;

        expect_key(input, "associated_types")?;
        let associated_types = parse_bracketed_list(input, |inner| {
            let content;
            syn::parenthesized!(content in inner);
            let name: Ident = content.parse()?;
            content.parse::<Token![,]>()?;
            let bound: Ident = content.parse()?;
            content.parse::<Token![,]>()?;
            let requires_static = parse_bool(&content)?;
            content.parse::<Token![,]>()?;
            let cfg_predicate = parse_optional_parenthesized_cfg(&content)?;
            Ok(MetaAssociatedType {
                name,
                bound,
                requires_static,
                cfg_predicate,
            })
        })?;
        parse_comma(input)?;

        expect_key(input, "vtable_methods")?;
        let methods = parse_bracketed_list(input, |inner| inner.parse::<MetaMethod>())?;
        parse_comma(input)?;

        expect_key(input, "own_method_count")?;
        let own_method_count: syn::LitInt = input.parse()?;
        let own_method_count = own_method_count.base10_parse::<usize>()?;
        parse_comma(input)?;

        expect_key(input, "num_slots")?;
        let num_slots: syn::LitInt = input.parse()?;
        let num_slots = num_slots.base10_parse::<usize>()?;
        parse_comma(input)?;

        expect_key(input, "bless")?;
        let bless = if input.peek(syn::LitStr) {
            let lit: syn::LitStr = input.parse()?;
            Some(lit.value())
        } else {
            let ident: syn::Ident = input.parse()?;
            if ident != "none" {
                return Err(syn::Error::new(
                    ident.span(),
                    "expected string literal or `none`",
                ));
            }
            None
        };
        parse_comma(input)?;

        expect_key(input, "no_vtable")?;
        let no_vtable_ident: syn::Ident = input.parse()?;
        let no_vtable = if no_vtable_ident == "yes" {
            true
        } else if no_vtable_ident == "no" {
            false
        } else {
            return Err(syn::Error::new(
                no_vtable_ident.span(),
                "expected `yes` or `no`",
            ));
        };
        parse_comma(input)?;

        let thread_safety = parse_thread_safety(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaImplementable {
            trait_name,
            trait_path,
            prefix,
            type_tag,
            wrapper_name,
            trait_lifetimes,
            associated_types,
            methods,
            own_method_count,
            num_slots,
            bless,
            no_vtable,
            thread_safety,
            cfg_predicate,
        })
    }
}

// ---------------------------------------------------------------------------
// Trait impl metadata parsing
// ---------------------------------------------------------------------------

impl syn::parse::Parse for MetaTraitImpl {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        input.parse::<Token![@]>()?;
        let tag: Ident = input.parse()?;
        if tag != "exported_trait_impl" {
            return Err(syn::Error::new(
                tag.span(),
                "expected `exported_trait_impl`",
            ));
        }
        parse_comma(input)?;

        expect_key(input, "trait_name")?;
        let trait_name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "struct_name")?;
        let struct_name: Ident = input.parse()?;
        parse_comma(input)?;

        expect_key(input, "struct_path")?;
        let struct_path = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "trait_path")?;
        let trait_path = parse_parenthesized_tokens(input)?;
        parse_comma(input)?;

        expect_key(input, "prefix")?;
        let prefix = parse_string(input)?;
        parse_comma(input)?;

        expect_key(input, "lifetimes")?;
        let lifetimes = parse_parenthesized_list(input, |inner| inner.parse::<Ident>())?;
        parse_comma(input)?;

        expect_key(input, "trait_lifetime_args")?;
        let trait_lifetime_args = parse_bracketed_list(input, parse_string)?;
        parse_comma(input)?;

        expect_key(input, "struct_lifetime_args")?;
        let struct_lifetime_args = parse_bracketed_list(input, parse_string)?;
        parse_comma(input)?;

        expect_key(input, "associated_types")?;
        let associated_types = parse_bracketed_list(input, |inner| {
            let content;
            syn::parenthesized!(content in inner);
            let name: Ident = content.parse()?;
            content.parse::<Token![,]>()?;
            let ty = parse_parenthesized_type(&content)?;
            content.parse::<Token![,]>()?;
            let cfg_predicate = parse_optional_parenthesized_cfg(&content)?;
            Ok(MetaAssociatedTypeBinding {
                name,
                ty,
                cfg_predicate,
            })
        })?;
        parse_comma(input)?;

        expect_key(input, "methods")?;
        let methods = parse_bracketed_list(input, |inner| inner.parse::<MetaMethod>())?;
        parse_comma(input)?;

        let cfg_predicate = parse_optional_cfg_predicate(input)?;

        Ok(MetaTraitImpl {
            trait_name,
            struct_name,
            struct_path,
            trait_path,
            prefix,
            lifetimes,
            trait_lifetime_args,
            struct_lifetime_args,
            associated_types,
            methods,
            cfg_predicate,
        })
    }
}

// ---------------------------------------------------------------------------
// Type identity helpers
// ---------------------------------------------------------------------------

/// Extract the last path segment name from a `syn::Type::Path`.
///
/// e.g. `std::result::Result` → `"Result"`, `Widget` → `"Widget"`.
pub fn type_last_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(tp) => tp.path.segments.last().map(|seg| seg.ident.to_string()),
        _ => None,
    }
}

/// The `Ok` type of a `Result<OkType, ErrType>`, or the type itself.
fn result_ok_type(ty: &syn::Type) -> &syn::Type {
    if let syn::Type::Path(tp) = ty
        && let Some(last) = tp.path.segments.last()
        && last.ident == "Result"
        && let syn::PathArguments::AngleBracketed(args) = &last.arguments
        && let Some(syn::GenericArgument::Type(ok_ty)) = args.args.first()
    {
        return ok_ty;
    }
    ty
}

/// Check if a `Result<T, E>` return type has an `Ok` type that is a handle,
/// using the original Rust return type (not the aliased `bridge_type`).
pub fn is_result_ok_handle(
    rust_ret: &syn::Type,
    handle_names: &std::collections::HashSet<String>,
) -> bool {
    type_last_name(result_ok_type(rust_ret))
        .map(|name| name == "Self" || handle_names.contains(&name))
        .unwrap_or(false)
}
