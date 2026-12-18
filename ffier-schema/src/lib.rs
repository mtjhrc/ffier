//! JSON schema for ffier library metadata.
//!
//! This is the universal binding description format. A program in any language
//! can read this JSON and generate complete bindings to the Rust library —
//! including doc comments, lifetime relationships, C type names, and error
//! variant codes.
//!
//! All types are registered in a single `type_registry` keyed by Rust type
//! name. Params and returns reference types by name + usage modifiers
//! (ref kind, lifetimes).

mod cfg;
pub use cfg::Cfg;

use serde::{Deserialize, Serialize, de::Error as _};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Top-level library
// ---------------------------------------------------------------------------

/// Version emitted by the bridge and required by binding generators.
pub const SCHEMA_VERSION: &str = "0.4.0";

/// Metadata about the schema document.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub version: String,
}

/// Complete description of an ffier library.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    pub metadata: Metadata,
    /// FFI prefix (e.g. "ft" → functions are `ft_widget_new`, C types are `FtWidget`).
    pub prefix: String,
    /// Override prefix for primitive types (Str, Bytes, Result, VtableHandle).
    /// When set, these use a different prefix from the library's own
    /// (e.g. `"krun"` for a library with prefix `"krun_init"`).
    /// When `None`, defaults to `prefix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primitives_prefix: Option<String>,
    /// All types used in the library, keyed by Rust name.
    /// Includes primitives (`"i32"`), builtins (`"str"`), handles (`"Widget"`),
    /// errors (`"TestError"`), and traits (`"Fruit"`).
    pub type_registry: BTreeMap<String, TypeEntry>,
    pub exported_types: Vec<ExportedType>,
    /// Fixed-layout `#[repr(C)]` structs passed inline or by pointer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub value_structs: Vec<ValueStruct>,
    pub errors: Vec<ErrorType>,
    /// Plain enums exported as C `#define` constants.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enum_constants: Vec<EnumType>,
    /// Bitflags types exported as C `#define` constants.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bitflags_constants: Vec<EnumType>,
    /// Plain `const` items with literal values, exported via `#[ffier::export]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constants: Vec<Constant>,
    /// Free (non-method) functions exported via `#[ffier::export]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub free_functions: Vec<FreeFunction>,
    pub traits: Vec<ImplementableTrait>,
    pub trait_impls: Vec<TraitImpl>,
}

// ---------------------------------------------------------------------------
// Type registry
// ---------------------------------------------------------------------------

/// Semantic tags that inform generators how to handle a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blessing {
    /// The error dispatch trait (provides `code`, `message`, `result`).
    ErrorTrait,
    /// FFI result type (e.g. `uint64_t` typedef).
    Result,
    /// UTF-8 string (ptr + len struct).
    Str,
    /// Byte slice (ptr + len struct).
    Bytes,
    /// Filesystem path (ptr + len, not necessarily UTF-8).
    Path,
    /// Stack-allocated vtable handle for passing trait objects.
    VtableHandle,
    /// Raw file descriptor (platform-level integer).
    RawFd,
    /// Borrowed file descriptor (non-owning).
    BorrowedFd,
    /// Owned file descriptor (transfers ownership).
    OwnedFd,
    /// Raw Windows handle (platform-level pointer).
    RawHandle,
    /// Borrowed Windows handle (non-owning).
    BorrowedHandle,
    /// Owned Windows handle (transfers ownership).
    OwnedHandle,
    /// Raw Windows socket (SOCKET).
    RawSocket,
    /// Owned Windows socket (transfers ownership).
    OwnedSocket,
    /// Annotated receiver return. The C ABI omits its success value.
    ReplacesSelf,
    /// Streaming string writer trait (PushStr).
    PushStr,
    /// Generic handle type (any concrete handle).
    Object,
}

/// An entry in the type registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeEntry {
    /// What kind of type this is.
    pub kind: TypeKind,
    /// Stable type tag from `library_definition!`. Only present for
    /// handles, errors, and exported traits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_tag: Option<u32>,
    /// Optional blessing for well-known types.
    /// Generators use this to locate special types without hardcoding names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bless: Option<Blessing>,
    /// Lifetime parameters on the type definition, in declaration order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifetime_params: Vec<LifetimeParam>,
}

/// A type lifetime parameter. Locally exported opaque handles require an
/// explicit variance. Foreign handles inherit their variance from the imported
/// Rust binding, so their parameter names alone are recorded here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifetimeParam {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variance: Option<LifetimeVariance>,
}

impl TypeEntry {
    /// Compare registration metadata without comparing lifetime parameter names.
    /// Lifetime names may differ between references to the same type.
    /// Variance is part of the registration contract: a mismatch is a
    /// conflicting registration, not the same one.
    pub fn same_registration(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.type_tag == other.type_tag
            && self.bless == other.bless
            && self.lifetime_params.len() == other.lifetime_params.len()
            && self
                .lifetime_params
                .iter()
                .zip(&other.lifetime_params)
                .all(|(a, b)| a.variance == b.variance)
    }
}

/// The kind of a type in the registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeKind {
    /// Primitive integer or bool: `i32`, `u64`, `bool`, `usize`, etc.
    Primitive {
        /// C type name (e.g. `"int32_t"`, `"uint64_t"`, `"bool"`).
        c_type: std::string::String,
    },
    /// String slice: `str`. Passed as a struct (ptr+len).
    String {
        /// Library-prefixed C struct name (e.g. `"FtStr"`).
        c_name: std::string::String,
    },
    /// Byte slice: `[u8]`. Passed as a struct (ptr+len).
    Bytes {
        /// Library-prefixed C struct name (e.g. `"FtBytes"`).
        c_name: std::string::String,
    },
    /// Type alias for another type (e.g. `BorrowedFd` → `RawFd`).
    Alias {
        /// The underlying type name this aliases.
        alias_of: std::string::String,
    },
    /// Opaque handle type (a struct exported via `#[ffier::export]`).
    Handle {
        /// Library-prefixed C typedef name (e.g. `"FtWidget"`).
        c_name: std::string::String,
    },
    /// Error type (an enum exported via `#[derive(FfiError)]`).
    Error {
        /// Library-prefixed C typedef name (e.g. `"FtTestError"`).
        c_name: std::string::String,
    },
    /// Trait (from `#[ffier::export]` on a trait definition, or discovered via trait impls).
    Trait {
        /// Library-prefixed C typedef name (e.g. `"FtFruit"`).
        c_name: std::string::String,
    },
    /// Plain enum with explicit discriminant values and a `#[repr(uN)]`.
    /// At the C ABI level the parameter is the underlying integer type
    /// (resolved via `alias_of`), but the schema carries the variant names
    /// and values so generators can emit `#define` constants / typed enums.
    Enum {
        /// The underlying integer type name (e.g. `"u32"`, `"u64"`).
        alias_of: std::string::String,
    },
    /// Fixed-layout `#[repr(C)]` struct passed inline or by pointer.
    ValueStruct {
        /// Library-prefixed C struct name (e.g. `FtInputEvent`).
        c_name: std::string::String,
    },
    /// Bitflags type — a newtype struct over an integer with named flag
    /// constants. Like `Enum`, the C ABI passes the underlying integer
    /// type by value. Generators emit `#define` constants for C and
    /// `bitflags!` invocations for Rust client code.
    Bitflags {
        /// The underlying integer type name (e.g. `"u32"`, `"u64"`).
        alias_of: std::string::String,
    },
    /// Handle type from a foreign ffier library. Passed as `*mut c_void`
    /// across the C ABI but the type definition lives in the foreign
    /// library's generated client crate, not in this library's.
    /// Generators should not emit a struct definition for this type;
    /// instead they should reference it from the foreign client crate.
    ForeignHandle {
        /// The Rust crate path that provides this type (e.g.
        /// `"ffier_test_foreign_lib_via_cdylib"`). Generators emit
        /// a `use` import for this crate and reference the type directly.
        foreign_crate: String,
        /// C typedef name (e.g. `"FlForeignConfig"`). Used by the C header
        /// generator to emit typed parameters instead of `void*`.
        c_name: String,
    },
}

impl TypeKind {
    /// True for `Handle` and `ForeignHandle` — any opaque handle type.
    pub fn is_handle(&self) -> bool {
        matches!(
            self,
            TypeKind::Handle { .. } | TypeKind::ForeignHandle { .. }
        )
    }
}

// ---------------------------------------------------------------------------
// Type references (used in params, returns)
// ---------------------------------------------------------------------------

/// A reference to a type in the registry, with usage-site modifiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeRef {
    /// Key into `type_registry` (e.g. `"Widget"`, `"i32"`, `"str"`).
    #[serde(rename = "type")]
    pub type_name: String,
    /// How the type is accessed at this usage site.
    #[serde(default, skip_serializing_if = "is_ref_none")]
    pub ref_kind: RefKind,
    /// Lifetime on the reference itself (e.g. `"a"` in `&'a Widget`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_lifetime: Option<String>,
    /// Lifetime arguments applied to the type's params
    /// (e.g. `["a"]` in `View<'a>`, `["b"]` in `&'a View<'b>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_args: Vec<String>,
    /// Whether this type is wrapped in `Option<_>`. At the C ABI level
    /// the representation is the same (e.g. `FfierBytes` with null data
    /// for `None`), but generators use this to emit `Option<&str>` in
    /// Rust client code.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// Whether this type is owned via `Box<_>`. At the C ABI level the
    /// representation is the same (e.g. `FfierBytes`), but generators
    /// use this to emit `Box<str>` and the caller must free the value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owned: bool,
    /// Fixed array length when this reference names `[T; N]`.
    ///
    /// Set on a value-struct field, and on the element of a
    /// [`ParamType::FixedArray`], whose `ref_kind` is then the array's access.
    /// A field is plain `#[repr(C)]` layout; a parameter crosses as the element
    /// pointer C's `T a[N]` parameter decays to. Arrays are never returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array_len: Option<usize>,
    /// Set on a trait method's return of `Self::{name}`, an associated type
    /// of the trait. `type_name` is then the exported trait bounding it, and
    /// the value crosses as an owned handle of that trait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub associated_type: Option<String>,
}

/// How a type is accessed at a usage site.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    /// By value.
    #[default]
    None,
    /// `&T` or `&'a T`.
    Shared,
    /// `&mut T` or `&'a mut T`.
    Mut,
}

impl TypeRef {
    /// The same type reference with the `optional` marker cleared.
    pub fn without_optional(&self) -> TypeRef {
        TypeRef {
            optional: false,
            ..self.clone()
        }
    }

    /// True when this reference is a fixed-size array.
    pub fn is_array(&self) -> bool {
        self.array_len.is_some()
    }

    /// The element type of a fixed-size array, with no borrow and no length.
    ///
    /// `&[T; N]` borrows the whole array rather than each element, and `N`
    /// belongs to the array rather than to `T`. Both are dropped so what remains
    /// is the type that actually crosses the ABI, one element at a time.
    pub fn array_element(&self) -> TypeRef {
        TypeRef {
            ref_kind: RefKind::None,
            ref_lifetime: None,
            array_len: None,
            ..self.clone()
        }
    }

    /// Reconstruct the Rust type syntax from this reference.
    /// E.g. `TypeRef { type: "Widget", ref_kind: Shared, ref_lifetime: Some("a") }` → `&'a Widget`
    /// E.g. `TypeRef { type: "View", type_args: ["a"] }` → `View<'a>`
    pub fn to_rust_type(&self) -> String {
        self.render(false)
    }

    /// Reconstruct with lifetimes erased to `'static` (for extern declarations).
    pub fn to_rust_type_static(&self) -> String {
        self.render(true)
    }

    fn render(&self, use_static: bool) -> String {
        // An array wraps its whole element, `Option` and `Box` included, and a
        // borrow belongs to the whole array: `&[Option<T>; N]`, never
        // `Option<&[T; N]>`. That is what `&[T; N]` means and what the C
        // parameter `T a[N]` decays from.
        if let Some(len) = self.array_len {
            let element = self.array_element().render(use_static);
            return self.with_ref(format!("[{element}; {len}]"), use_static);
        }
        let mut s = match &self.associated_type {
            Some(name) => format!("Self::{name}"),
            None => self.type_name.clone(),
        };
        if !self.type_args.is_empty() {
            let args: Vec<String> = self
                .type_args
                .iter()
                .map(|arg| {
                    if use_static {
                        "'static".to_string()
                    } else {
                        format!("'{arg}")
                    }
                })
                .collect();
            s = format!("{s}<{}>", args.join(", "));
        }
        // The borrow is inside `Option` / `Box`: `Option<&T>`.
        s = self.with_ref(s, use_static);
        if self.owned {
            s = format!("Box<{s}>");
        }
        if self.optional {
            s = format!("Option<{s}>");
        }
        s
    }

    /// Prefix `ty` with this reference's borrow, if any.
    fn with_ref(&self, ty: String, use_static: bool) -> String {
        let lifetime = if use_static {
            "'static ".to_string()
        } else {
            self.ref_lifetime
                .as_ref()
                .map(|lt| format!("'{lt} "))
                .unwrap_or_default()
        };
        match self.ref_kind {
            RefKind::None => ty,
            RefKind::Shared => format!("&{lifetime}{ty}"),
            RefKind::Mut => format!("&{lifetime}mut {ty}"),
        }
    }

    /// Convert an owned type to its borrowed equivalent.
    /// `Box<str>` → `&str`. Non-owned types are returned unchanged.
    pub fn as_borrowed(&self) -> TypeRef {
        let mut tr = self.clone();
        if tr.owned {
            tr.owned = false;
            tr.ref_kind = RefKind::Shared;
        }
        tr
    }
}

// ---------------------------------------------------------------------------
// Exported types (structs with #[ffier::export] methods)
// ---------------------------------------------------------------------------

/// A fixed-layout struct exported by value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValueStruct {
    /// Rust struct name — key into the type registry.
    pub name: String,
    /// Library-prefixed C typedef name.
    pub c_name: String,
    /// Lifetime parameters in declaration order.
    ///
    /// A value struct may borrow: `struct Planes<'a> { fds: [BorrowedFd<'a>; 4] }`
    /// is a plain `#[repr(C)]` layout, because `BorrowedFd` is
    /// `#[repr(transparent)]` over `RawFd`. The borrow is a contract on the
    /// caller, not a wire representation: C sees an `int32_t fds[4]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifetime_params: Vec<String>,
    /// Fields in source declaration order.
    pub fields: Vec<ValueField>,
    /// Conditional compilation predicate gating this type. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

/// One field of an exported value struct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueField {
    pub name: String,
    #[serde(flatten)]
    pub type_ref: TypeRef,
}

/// Verified thread-safety guarantees for an opaque type or exported trait.
/// These are independent: `Send` permits ownership transfer, while `Sync`
/// permits sharing references. Neither guarantee relaxes lifetime requirements.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSafety {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub send: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync: bool,
}

impl ThreadSafety {
    pub fn is_empty(&self) -> bool {
        !self.send && !self.sync
    }

    pub fn rust_bounds(self) -> impl Iterator<Item = &'static str> {
        [
            self.send.then_some("::core::marker::Send"),
            self.sync.then_some("::core::marker::Sync"),
        ]
        .into_iter()
        .flatten()
    }
}

/// Declared lifetime variance of an opaque handle. Covariance and contravariance
/// are checked by the Rust compiler against the native type before export.
/// Invariance conservatively restricts either native variance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifetimeVariance {
    Covariant,
    Contravariant,
    Invariant,
}

impl LifetimeVariance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Covariant => "covariant",
            Self::Contravariant => "contravariant",
            Self::Invariant => "invariant",
        }
    }
}

/// A struct exported via `#[ffier::export]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportedType {
    /// Rust struct name — key into `type_registry`.
    pub name: String,
    /// FFI destroy function name (e.g. `"ft_widget_destroy"`).
    pub destroy_ffi_name: String,
    /// Compiler-checked guarantees declared on the inherent export.
    #[serde(default, skip_serializing_if = "ThreadSafety::is_empty")]
    pub thread_safety: ThreadSafety,
    pub methods: Vec<Method>,
    /// Conditional compilation predicate gating this type. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

// ---------------------------------------------------------------------------
// Methods
// ---------------------------------------------------------------------------

/// A method. Used in exported types, exported traits, and trait impls.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Method {
    /// Rust method name (e.g. "get_count").
    pub name: String,
    /// Doc comment lines, verbatim. Each entry is one `///` line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doc: Vec<String>,
    pub receiver: Receiver,
    /// Explicit lifetime of a shared or mutable receiver (e.g. `"a"` for `&'a self`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver_lifetime: Option<String>,
    /// Method-level lifetime params with original names (e.g. `["a"]` for `fn foo<'a>(...)`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub method_lifetimes: Vec<String>,
    pub params: Vec<Param>,
    pub ret: Return,
    /// C FFI function name (e.g. `"ft_widget_get_count"`, `"ft_fruit_eat"`).
    /// `None` for a trait method returning an associated type: its return
    /// type depends on the implementor, so no trait dispatch function exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffi_name: Option<String>,
    /// Present only for trait definition methods (from `#[ffier::export]` on a trait).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trait_definition: Option<TraitMethodDefinition>,
    /// Conditional compilation predicate gating this method.
    /// `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

impl Method {
    /// The C function of a method that always has one: a method of an
    /// exported type or of a trait impl.
    pub fn required_ffi_name(&self) -> &str {
        self.ffi_name
            .as_deref()
            .unwrap_or_else(|| panic!("method `{}` has no C function", self.name))
    }
}

/// Extra fields that only exist on trait *definition* methods
/// (from `#[ffier::export]` on a trait), not on concrete impls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraitMethodDefinition {
    /// Vtable slot index.
    pub index: usize,
    /// Whether this method has a default impl in the trait.
    pub has_default: bool,
}

/// How the method receives `self`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    None,
    Ref,
    Mut,
    Value,
}

// ---------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------

/// A method parameter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Param {
    /// Parameter name as written in the source.
    pub name: String,
    /// The type and how it's accessed.
    #[serde(flatten)]
    pub param_type: ParamType,
}

/// The type of a parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "param_kind", rename_all = "snake_case")]
pub enum ParamType {
    /// Normal parameter — one Rust param maps to one C param.
    Regular(TypeRef),
    /// Slice parameter — one Rust `&[T]` param expanded into N C params
    /// (typically pointer + length). The `c_params` field describes exactly
    /// what the bridge generated at the C ABI level.
    Slice {
        /// Element type reference (e.g. `{ type: "str", ref_kind: "shared" }` for `&[&str]`,
        /// or `{ type: "u8" }` for `&[u8]`).
        element: TypeRef,
        /// The C parameters this single Rust param expanded into.
        /// Consumers use these directly without inferring expansion rules.
        c_params: Vec<CParam>,
    },
    /// `impl Trait` parameter.
    ImplTrait {
        /// Trait name — key into `type_registry`.
        trait_name: String,
        /// Lifetime arguments on the trait at this usage site
        /// (e.g. `["a"]` for `impl Snapshot<'a>`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        type_args: Vec<String>,
        /// Bounds on the callback value, distinct from trait arguments.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lifetime_bounds: Vec<String>,
        /// Owned, shared borrowed, or mutable borrowed callback access.
        #[serde(default, skip_serializing_if = "is_ref_none")]
        ref_kind: RefKind,
        /// Lifetime on the reference, not on the callback value or trait.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_lifetime: Option<String>,
    },
    /// Fixed-size array — one Rust `[T; N]`, `&[T; N]` or `&mut [T; N]` param,
    /// one C param.
    ///
    /// The C parameter is declared `T name[N]`, which decays to a plain
    /// `T*` at the ABI. `element.array_len` is `N` and `element.ref_kind` is the
    /// access: `None` for an owned array, whose elements are converted one by
    /// one and move to the callee, `Shared` / `Mut` for a borrowed one,
    /// reinterpreted in place. Both the declarator and the Rust spelling come
    /// from `element`.
    FixedArray {
        /// The element, carrying the array's length and access.
        element: TypeRef,
    },
}

/// A C-level parameter produced by slice expansion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CParam {
    /// C parameter name (e.g. `"tags"`, `"tags_len"`).
    pub name: String,
    /// C type (e.g. `"const FtStr*"`, `"uintptr_t"`).
    pub c_type: String,
}

// ---------------------------------------------------------------------------
// Return types
// ---------------------------------------------------------------------------

/// Return type of a method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "return_kind", rename_all = "snake_case")]
pub enum Return {
    /// Returns nothing.
    Void,
    /// Never returns normally (`-> !` or `-> Never`).
    Never,
    /// Returns a single value.
    Value(TypeRef),
    /// Returns `Option<T>` for an inline value `T`. Presence is the C return
    /// value; the value is written through a `*mut T` out-param only when
    /// present.
    OptionalValue(TypeRef),
    /// Returns `Result<T, E>`.
    Result {
        /// The Ok type. `None` when `Result<(), E>`.
        ok: Option<TypeRef>,
        /// Error type name — key into `type_registry`.
        err_type: String,
        /// The C-level calling convention for this Result return.
        /// Determined by the bridge at schema-emission time.
        c_convention: CResultConvention,
    },
    /// Returns only on error: `Result<Never, E>`. The C ABI returns the
    /// packed result code and an error handle out-param, with no success
    /// value; a zero (success) result violates the contract.
    ResultNeverOk {
        /// Error type name — key into `type_registry`.
        err_type: String,
    },
}

/// C-level calling convention for a `Result<T, E>` return.
///
/// Determined once by the bridge and stored in the schema.
/// All generators read this — no independent convention derivation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CResultConvention {
    /// Return `FfierResult` (packed type_tag + error code), ok value via
    /// out-param (`*mut T`), error handle via out-param (`*mut *mut c_void`).
    /// Used for `Result<PrimitiveType, E>`, `Result<(), E>`.
    OutParam,
    /// Return the ok handle pointer directly (`*mut c_void`), `NULL` on error.
    /// Error handle via out-param (`*mut *mut c_void`).
    /// Used for `Result<HandleType, E>`.
    HandleOrNull,
    /// Return `FfierResult`; the ok type is `Option<T>` for an inline value
    /// `T`. Presence is written through `*mut bool`, the value through
    /// `*mut T` (only when present), and the error handle through
    /// `*mut *mut c_void`. Used for `Result<Option<ValueStruct>, E>`.
    OptionalValueOutParam,
}

/// How a [`Return`] travels through the C ABI, independent of the language
/// a generator renders it in. Produced by [`Return::c_abi`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbiReturn<'a> {
    /// No return value.
    Void,
    /// The value's C representation.
    Value(&'a TypeRef),
    /// Presence flag of an optional value; the value goes through
    /// [`AbiOutParam::Result`].
    Bool,
    /// The ok handle itself, null on error ([`CResultConvention::HandleOrNull`]).
    Handle(Option<&'a TypeRef>),
    /// Packed `FfierResult` status code.
    FfierResult,
}

/// An out-parameter appended after a function's regular parameters, in ABI
/// order. Produced by [`Return::c_abi`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiOutParam {
    /// `result`: pointer to the C representation of the given type.
    Result(TypeRef),
    /// `result_is_some`: pointer to a `bool` presence flag.
    ResultIsSome,
    /// `err_out`: pointer to the error handle.
    ErrOut,
}

impl AbiOutParam {
    /// Parameter name used by the bridge and every generator.
    pub fn name(&self) -> &'static str {
        match self {
            AbiOutParam::Result(_) => "result",
            AbiOutParam::ResultIsSome => "result_is_some",
            AbiOutParam::ErrOut => "err_out",
        }
    }
}

/// Well-known type name for a returned `Self` that replaces the receiver.
pub const SELF_TYPE: &str = "Self";

/// Well-known type name for `*mut core::ffi::c_void` (opaque mutable pointer).
pub const C_VOID_PTR: &str = "*mut core::ffi::c_void";

/// Well-known type name for `*const core::ffi::c_void` (opaque const pointer).
pub const C_VOID_CONST_PTR: &str = "*const core::ffi::c_void";

/// Well-known registry key for `std::path::Path`.
pub const PATH_TYPE: &str = "Path";

/// Check whether a type name refers to a `ReplacesSelf` sentinel in the registry.
fn is_replaces_self(type_name: &str, registry: &BTreeMap<String, TypeEntry>) -> bool {
    registry
        .get(type_name)
        .is_some_and(|e| e.bless == Some(Blessing::ReplacesSelf))
}

impl Return {
    /// Lower this return to its C ABI shape: the C return value and the
    /// out-parameters appended after the regular params.
    ///
    /// [Annotated receiver returns](Self::returns_self) carry no success
    /// value through the C return or an out-parameter.
    pub fn c_abi(
        &self,
        registry: &BTreeMap<String, TypeEntry>,
    ) -> (AbiReturn<'_>, Vec<AbiOutParam>) {
        let returns_self = self.returns_self(registry);
        match self {
            Return::Void | Return::Never => (AbiReturn::Void, vec![]),
            Return::ResultNeverOk { .. } => (AbiReturn::FfierResult, vec![AbiOutParam::ErrOut]),
            Return::Value(_) if returns_self => (AbiReturn::Void, vec![]),
            Return::Value(tr) => (AbiReturn::Value(tr), vec![]),
            // The schema marks inline optional values `optional`, but the
            // out-param holds a bare `T`.
            Return::OptionalValue(tr) => (
                AbiReturn::Bool,
                vec![AbiOutParam::Result(tr.without_optional())],
            ),
            Return::Result {
                ok, c_convention, ..
            } => match c_convention {
                CResultConvention::HandleOrNull => {
                    (AbiReturn::Handle(ok.as_ref()), vec![AbiOutParam::ErrOut])
                }
                CResultConvention::OutParam => {
                    let mut out = Vec::new();
                    if let Some(tr) = ok.as_ref().filter(|_| !returns_self) {
                        out.push(AbiOutParam::Result(tr.clone()));
                    }
                    out.push(AbiOutParam::ErrOut);
                    (AbiReturn::FfierResult, out)
                }
                CResultConvention::OptionalValueOutParam => {
                    let tr = ok
                        .as_ref()
                        .expect("OptionalValueOutParam requires an ok type");
                    (
                        AbiReturn::FfierResult,
                        vec![
                            AbiOutParam::ResultIsSome,
                            AbiOutParam::Result(tr.without_optional()),
                            AbiOutParam::ErrOut,
                        ],
                    )
                }
            },
        }
    }

    /// True for `Result<T, E>` and `Result<Never, E>`: the call can fail
    /// with an error handle.
    pub fn is_fallible(&self) -> bool {
        matches!(self, Return::Result { .. } | Return::ResultNeverOk { .. })
    }

    fn returned_self(&self, registry: &BTreeMap<String, TypeEntry>) -> Option<&TypeRef> {
        let ty = match self {
            Return::Value(ty) | Return::Result { ok: Some(ty), .. } => ty,
            _ => return None,
        };
        is_replaces_self(&ty.type_name, registry).then_some(ty)
    }

    /// True for a return marked by `Blessing::ReplacesSelf`.
    pub fn returns_self(&self, registry: &BTreeMap<String, TypeEntry>) -> bool {
        self.returned_self(registry).is_some()
    }

    /// True if the bridge writes a new owned receiver to the caller's handle slot.
    pub fn replaces_self(&self, registry: &BTreeMap<String, TypeEntry>) -> bool {
        self.returned_self(registry)
            .is_some_and(|ty| ty.ref_kind == RefKind::None)
    }

    /// Reconstruct the Rust return type syntax.
    /// Receiver returns render as `Self` with their reference kind and lifetime.
    pub fn to_rust_type(&self, registry: &BTreeMap<String, TypeEntry>) -> String {
        let rust_type = |ty: &TypeRef| {
            if ty.ref_kind == RefKind::None && is_replaces_self(&ty.type_name, registry) {
                SELF_TYPE.to_string()
            } else {
                ty.to_rust_type()
            }
        };
        match self {
            Return::Void => "()".to_string(),
            Return::Never => "!".to_string(),
            Return::ResultNeverOk { err_type } => {
                format!("Result<core::convert::Infallible, {err_type}>")
            }
            Return::Value(tr) => rust_type(tr),
            Return::OptionalValue(tr) => format!("Option<{}>", tr.to_rust_type()),
            Return::Result { ok, err_type, .. } => {
                let ok_str = match ok {
                    Some(tr) => rust_type(tr),
                    None => "()".to_string(),
                };
                format!("Result<{ok_str}, {err_type}>")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Error types
// ---------------------------------------------------------------------------

/// An error enum exported via `#[derive(FfiError)]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorType {
    /// Rust enum name — key into `type_registry`.
    pub name: String,
    pub variants: Vec<ErrorVariant>,
}

/// A variant of an error enum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorVariant {
    /// Variant name (e.g. "NotFound").
    pub name: String,
    /// C constant name (e.g. "FT_ERROR_TEST_NOT_FOUND").
    pub c_name: String,
    /// Numeric error code from `#[ffier(code = N)]`.
    pub code: u32,
    /// Human-readable message.
    pub message: String,
    /// Native declaration shape, including opaque field positions.
    pub data: ErrorVariantData,
    /// The catch-all that generated clients map unrecognized codes to. Its
    /// fields are all opaque. At most one variant of an error sets this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unknown: bool,
}

/// Distinguishes `Variant` from `Variant(...)`, including `Variant()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "fields", rename_all = "snake_case")]
pub enum ErrorVariantData {
    /// `Variant` — no fields and no parentheses.
    Fieldless,
    /// `Variant(...)` — the vector may be empty.
    Tuple(Vec<ErrorField>),
}

impl ErrorVariantData {
    /// All fields in native declaration order. Opaque fields retain their slots.
    pub fn fields(&self) -> &[ErrorField] {
        match self {
            Self::Fieldless => &[],
            Self::Tuple(fields) => fields,
        }
    }

    /// Marshallable fields paired with their original native field indices.
    pub fn typed_fields(&self) -> impl Iterator<Item = (usize, &TypeRef)> {
        self.fields()
            .iter()
            .enumerate()
            .filter_map(|(index, field)| match field {
                ErrorField::Typed(type_ref) => Some((index, type_ref)),
                ErrorField::Opaque => None,
            })
    }
}

/// A payload field in a data-carrying error variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "type_ref", rename_all = "snake_case")]
pub enum ErrorField {
    /// Field type reference (e.g. `str` for `Box<str>`).
    Typed(TypeRef),
    /// A native field that cannot be marshalled. No Rust type is exposed.
    Opaque,
}

// ---------------------------------------------------------------------------
// Enum constants
// ---------------------------------------------------------------------------

/// A plain enum exported as C `#define` constants.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumType {
    /// Rust enum name — key into `type_registry`.
    pub name: String,
    pub variants: Vec<EnumVariant>,
    /// Conditional compilation predicate gating this enum. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

/// A variant of an enum constant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumVariant {
    /// Variant name (e.g. "Off").
    pub name: String,
    /// C constant name (e.g. "FT_LOG_LEVEL_OFF").
    pub c_name: String,
    /// Numeric discriminant value.
    pub value: u64,
}

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// A `const` item with a literal value, exported as a C `#define` and a Rust
/// `pub const`. Needs no bridge symbol and no type registry entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Constant {
    /// Rust constant name (e.g. "MAX_WIDGETS").
    pub name: String,
    /// C macro name (e.g. "FT_MAX_WIDGETS").
    pub c_name: String,
    /// Doc comment lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doc: Vec<String>,
    pub value: ConstValue,
    /// Conditional compilation predicate gating this constant. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

/// The type and literal value of an exported constant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConstValue {
    /// Signed integer; `rust_type` is `i8`..`i64` or `isize`.
    Int {
        rust_type: String,
        value: i64,
    },
    /// Unsigned integer; `rust_type` is `u8`..`u64` or `usize`.
    Uint {
        rust_type: String,
        value: u64,
    },
    /// Floating point; `rust_type` is `f32` or `f64`.
    Float {
        rust_type: String,
        value: f64,
    },
    Bool {
        value: bool,
    },
    /// UTF-8 string without NUL bytes, typed `&'static str`.
    Str {
        value: String,
    },
}

impl ConstValue {
    /// Spell a float of `rust_type` (`f32` or `f64`) so that C and Rust both
    /// read it back as the same floating-point literal, without a suffix.
    pub fn float_literal(rust_type: &str, value: f64) -> String {
        if rust_type == "f32" {
            format!("{:?}", value as f32)
        } else {
            format!("{value:?}")
        }
    }
}

// ---------------------------------------------------------------------------
// Free functions
// ---------------------------------------------------------------------------

/// A free function exported via `#[ffier::export]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreeFunction {
    /// Rust function name (e.g. "init_log").
    pub name: String,
    /// C FFI function name (e.g. "ft_init_log").
    pub ffi_name: String,
    /// Doc comment lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doc: Vec<String>,
    /// Lifetime parameters declared by the free function.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifetimes: Vec<String>,
    pub params: Vec<Param>,
    pub ret: Return,
    /// Conditional compilation predicate gating this function. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

// ---------------------------------------------------------------------------
// Exported traits
// ---------------------------------------------------------------------------

/// A trait exported via `#[ffier::export]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImplementableTrait {
    /// Trait name — key into `type_registry`.
    pub name: String,
    /// FFI destroy/dispatch function name (e.g. `"ft_fruit_destroy"`).
    pub destroy_ffi_name: String,
    /// C constant name for the vtable handle type tag
    /// (e.g. `"FT_PUSH_STR_TYPE_TAG"`).
    pub type_tag_constant: String,
    /// C vtable struct name (e.g. `"FtFruitVtable"`).
    pub vtable_struct_c_name: String,
    /// C wrapper type name (e.g. `"FtVtableFruit"`).
    pub wrapper_c_name: String,
    /// Rust vtable struct name (e.g. `"FruitVtable"`).
    pub vtable_struct_name: String,
    /// Rust wrapper type name (e.g. `"VtableFruit"`).
    pub wrapper_name: String,

    /// Requirements from explicit `Send`/`Sync` supertraits. Callback
    /// implementations and foreign callers must uphold these guarantees.
    #[serde(default, skip_serializing_if = "ThreadSafety::is_empty")]
    pub thread_safety: ThreadSafety,
    /// Associated types, which methods may return as `Self::{name}`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub associated_types: Vec<AssociatedType>,
    pub methods: Vec<Method>,
    /// Number of methods that belong to this trait (not supertrait methods).
    pub own_method_count: usize,
    /// Number of virtual method slots, including reserved gaps but excluding drop.
    pub num_slots: usize,
    /// If true, no vtable wrapper type exists. C callers cannot implement
    /// this trait — only concrete Rust implementors are dispatched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_vtable: bool,
    /// Conditional compilation predicate gating this trait. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

/// An associated type of an exported trait.
///
/// A C implementation returns it as an owned handle of `bound`, made with
/// `{prefix}_vtable_handle_new` and the bound trait's type tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssociatedType {
    pub name: String,
    /// The exported trait the type implements — key into `type_registry`.
    pub bound: String,
    /// The type is declared `'static`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_static: bool,
    /// Conditional compilation predicate gating this type. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

// ---------------------------------------------------------------------------
// Trait impls
// ---------------------------------------------------------------------------

/// An `impl Trait for Struct` exported via `#[ffier::export]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitImpl {
    /// Trait name — key into `type_registry`.
    pub trait_name: String,
    /// Struct name — key into `type_registry`.
    pub struct_name: String,
    /// Lifetime params on the impl block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifetimes: Vec<String>,
    /// Lifetime args on the trait.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trait_lifetime_args: Vec<String>,
    /// Lifetime args on the struct.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub struct_lifetime_args: Vec<String>,
    /// The type the impl gives each associated type of the trait.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub associated_types: Vec<AssociatedTypeBinding>,
    pub methods: Vec<Method>,
    /// Conditional compilation predicate gating this trait impl. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

/// `type {name} = {type_ref};` in an exported trait impl.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssociatedTypeBinding {
    pub name: String,
    #[serde(flatten)]
    pub type_ref: TypeRef,
    /// Conditional compilation predicate gating this binding. `None` = unconditional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<Cfg>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn is_ref_none(v: &RefKind) -> bool {
    *v == RefKind::None
}

impl Library {
    /// Require the schema version supported by the generators.
    pub fn validate_version(&self) -> Result<(), String> {
        if self.metadata.version == SCHEMA_VERSION {
            Ok(())
        } else {
            Err(format!(
                "unsupported ffier schema version {:?} (expected {SCHEMA_VERSION})",
                self.metadata.version,
            ))
        }
    }

    /// The effective prefix for primitive types (Str, Bytes, Result, etc.).
    /// Falls back to the library prefix if not explicitly set.
    pub fn primitives_prefix(&self) -> &str {
        self.primitives_prefix.as_deref().unwrap_or(&self.prefix)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("failed to serialize library metadata")
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let lib: Self = serde_json::from_str(json)?;
        lib.validate_version().map_err(serde_json::Error::custom)?;
        for (name, entry) in &lib.type_registry {
            for (index, lifetime) in entry.lifetime_params.iter().enumerate() {
                if entry.lifetime_params[..index]
                    .iter()
                    .any(|lt| lt.name == lifetime.name)
                {
                    return Err(serde::de::Error::custom(format!(
                        "type `{name}` repeats lifetime '{}'",
                        lifetime.name
                    )));
                }
                if matches!(entry.kind, TypeKind::Handle { .. }) && lifetime.variance.is_none() {
                    return Err(serde::de::Error::custom(format!(
                        "opaque type `{name}` is missing variance for lifetime '{}'",
                        lifetime.name
                    )));
                }
            }
        }
        Ok(lib)
    }

    /// Look up a type entry by name.
    pub fn type_entry(&self, name: &str) -> Option<&TypeEntry> {
        self.type_registry.get(name)
    }

    /// Get the C type name for a type by its registry key, resolving
    /// through alias/enum chains to the concrete C type.
    /// Panics if the type is not in the registry or if the alias chain
    /// exceeds 16 hops (indicates a cycle).
    pub fn c_type_of(&self, name: &str) -> &str {
        Self::c_type_of_entry(&self.type_registry, name)
    }

    /// [`c_type_of`](Self::c_type_of) against a bare registry, so callers that
    /// are still building the library can resolve a C type.
    pub fn c_type_of_entry<'a>(
        type_registry: &'a BTreeMap<String, TypeEntry>,
        name: &str,
    ) -> &'a str {
        const MAX_DEPTH: usize = 16;
        let mut current = name;
        for _ in 0..MAX_DEPTH {
            let entry = type_registry
                .get(current)
                .unwrap_or_else(|| panic!("type `{current}` not found in type_registry"));
            match &entry.kind {
                TypeKind::Alias { alias_of }
                | TypeKind::Enum { alias_of }
                | TypeKind::Bitflags { alias_of } => {
                    current = alias_of;
                }
                TypeKind::Primitive { c_type } => return c_type,
                TypeKind::String { c_name }
                | TypeKind::Bytes { c_name }
                | TypeKind::Handle { c_name }
                | TypeKind::Error { c_name }
                | TypeKind::Trait { c_name }
                | TypeKind::ValueStruct { c_name } => return c_name,
                TypeKind::ForeignHandle { c_name, .. } => return c_name,
            }
        }
        panic!("alias chain for `{name}` exceeds {MAX_DEPTH} hops — probable cycle");
    }

    /// The value structs, each after the value structs its fields hold, so
    /// a declaration in that order names only structs already declared.
    pub fn value_structs_in_dependency_order(&self) -> Vec<&ValueStruct> {
        fn visit<'a>(
            value: &'a ValueStruct,
            lib: &'a Library,
            visiting: &mut std::collections::HashSet<&'a str>,
            ordered: &mut Vec<&'a ValueStruct>,
        ) {
            if ordered.iter().any(|done| done.name == value.name)
                || !visiting.insert(value.name.as_str())
            {
                return;
            }
            for field in &value.fields {
                if lib.is_value_struct(&field.type_ref.type_name)
                    && let Some(dependency) = (lib.value_structs.iter())
                        .find(|candidate| candidate.name == field.type_ref.type_name)
                {
                    visit(dependency, lib, visiting, ordered);
                }
            }
            visiting.remove(value.name.as_str());
            ordered.push(value);
        }
        let mut ordered = Vec::new();
        for value in &self.value_structs {
            visit(value, self, &mut Default::default(), &mut ordered);
        }
        ordered
    }

    /// True when `name` is a fixed-layout value struct.
    pub fn is_value_struct(&self, name: &str) -> bool {
        self.type_entry(name)
            .is_some_and(|entry| matches!(entry.kind, TypeKind::ValueStruct { .. }))
    }

    /// Resolve the C type at a usage site. References to value structs become
    /// typed pointers to the `#[repr(C)]` layout; other types keep their
    /// registry spelling, because handles are already pointers.
    ///
    /// A fixed-size array resolves to its element type, which is what an
    /// array lowers to at the ABI: a C parameter `T a[N]` is a `T*`, and a
    /// field's `[N]` suffix is added by the header generator, which knows the
    /// declarator name.
    pub fn c_type_of_ref(&self, type_ref: &TypeRef) -> String {
        let base = self.c_type_of(&type_ref.type_name);
        if type_ref.ref_kind == RefKind::Mut
            && self
                .type_entry(&type_ref.type_name)
                .is_some_and(|entry| entry.bless == Some(Blessing::Bytes))
        {
            return format!("{base}Mut");
        }
        if self.is_value_struct(&type_ref.type_name) {
            // An optional borrowed value is a nullable pointer: `Option<&T>`
            // and `&T` share the same C spelling.
            match type_ref.ref_kind {
                RefKind::None => base.to_string(),
                RefKind::Shared => format!("const {base}*"),
                RefKind::Mut => format!("{base}*"),
            }
        } else {
            base.to_string()
        }
    }

    /// A value-struct field declarator: `T name` or `T name[N]`.
    ///
    /// A field cannot be a reference, so the only modifier it can carry is a
    /// fixed array length, and C puts that on the declarator rather than on the
    /// type.
    pub fn c_field_declarator(&self, type_ref: &TypeRef, name: &str) -> String {
        let base = self.c_type_of_ref(type_ref);
        match type_ref.array_len {
            Some(len) => format!("{base} {name}[{len}]"),
            None => format!("{base} {name}"),
        }
    }

    /// A parameter declarator: `T name`, or `T name[N]` for a fixed-size array.
    ///
    /// `T name[N]` and `T* name` are the same ABI; the length documents how
    /// many elements the callee reads. C99's `[static N]` would also let the
    /// compiler check it, but MSVC and C++ reject that spelling.
    pub fn c_param_declarator(&self, type_ref: &TypeRef, name: &str) -> String {
        match type_ref.array_len {
            Some(len) => {
                // The element crosses by value, so the array is spelled from
                // the element alone. Only a mutable borrow lets the callee
                // write the caller's array; otherwise `const` qualifies the
                // element itself, so the parameter decays to a pointer to
                // constant elements: `const int x[N]`, but `void* const x[N]`
                // for a pointer element.
                let element = type_ref.array_element();
                let base = self.c_type_of_ref(&element);
                let base = match type_ref.ref_kind {
                    RefKind::Mut => base,
                    RefKind::None | RefKind::Shared if base.ends_with('*') => {
                        format!("{base} const")
                    }
                    RefKind::None | RefKind::Shared => format!("const {base}"),
                };
                format!("{base} {name}[{len}]")
            }
            None => format!("{} {name}", self.c_type_of_ref(type_ref)),
        }
    }

    /// Collect all type names referenced by methods, params, returns, errors,
    /// enums, and aliases in this library. Used to prune unreferenced types.
    pub fn referenced_types(&self) -> std::collections::HashSet<&str> {
        let mut refs = std::collections::HashSet::new();

        fn collect_from_params<'a>(
            params: &'a [Param],
            refs: &mut std::collections::HashSet<&'a str>,
        ) {
            for p in params {
                match &p.param_type {
                    ParamType::Regular(tr) => {
                        refs.insert(&tr.type_name);
                    }
                    ParamType::Slice { element, .. } => {
                        refs.insert(&element.type_name);
                    }
                    ParamType::FixedArray { element, .. } => {
                        refs.insert(&element.type_name);
                    }
                    ParamType::ImplTrait { trait_name, .. } => {
                        refs.insert(trait_name);
                    }
                }
            }
        }

        fn collect_from_return<'a>(ret: &'a Return, refs: &mut std::collections::HashSet<&'a str>) {
            match ret {
                Return::Void | Return::Never => {}
                Return::ResultNeverOk { err_type } => {
                    refs.insert(err_type);
                }
                Return::Value(tr) => {
                    refs.insert(&tr.type_name);
                }
                Return::OptionalValue(tr) => {
                    refs.insert(&tr.type_name);
                }
                Return::Result { ok, err_type, .. } => {
                    if let Some(tr) = ok {
                        refs.insert(&tr.type_name);
                    }
                    refs.insert(err_type);
                }
            }
        }

        fn collect_from_methods<'a>(
            methods: &'a [Method],
            refs: &mut std::collections::HashSet<&'a str>,
        ) {
            for m in methods {
                collect_from_params(&m.params, refs);
                collect_from_return(&m.ret, refs);
            }
        }

        for ty in &self.exported_types {
            refs.insert(ty.name.as_str());
            collect_from_methods(&ty.methods, &mut refs);
        }
        for value in &self.value_structs {
            refs.insert(value.name.as_str());
            for field in &value.fields {
                refs.insert(field.type_ref.type_name.as_str());
            }
        }
        for err in &self.errors {
            refs.insert(err.name.as_str());
            for variant in &err.variants {
                for (_, type_ref) in variant.data.typed_fields() {
                    refs.insert(type_ref.type_name.as_str());
                }
            }
        }
        for en in &self.enum_constants {
            refs.insert(en.name.as_str());
        }
        for bf in &self.bitflags_constants {
            refs.insert(bf.name.as_str());
        }
        for f in &self.free_functions {
            collect_from_params(&f.params, &mut refs);
            collect_from_return(&f.ret, &mut refs);
        }
        for tr in &self.traits {
            refs.insert(tr.name.as_str());
            refs.extend(tr.associated_types.iter().map(|a| a.bound.as_str()));
            collect_from_methods(&tr.methods, &mut refs);
        }
        for ti in &self.trait_impls {
            refs.insert(ti.trait_name.as_str());
            refs.insert(ti.struct_name.as_str());
            refs.extend(
                ti.associated_types
                    .iter()
                    .map(|a| a.type_ref.type_name.as_str()),
            );
            collect_from_methods(&ti.methods, &mut refs);
        }

        let has_result = self
            .exported_types
            .iter()
            .flat_map(|t| &t.methods)
            .chain(self.traits.iter().flat_map(|t| &t.methods))
            .chain(self.trait_impls.iter().flat_map(|t| &t.methods))
            .any(|m| m.ret.is_fallible())
            || self.free_functions.iter().any(|f| f.ret.is_fallible());

        // Every library exports `{prefix}_vtable_handle_new`, `{prefix}_str_free`
        // and the result utilities, which name these types; a fallible function
        // also reports through the error trait.
        for (name, entry) in &self.type_registry {
            let always = matches!(
                entry.bless,
                Some(Blessing::Object | Blessing::VtableHandle | Blessing::Str | Blessing::Result)
            );
            if always || (has_result && entry.bless == Some(Blessing::ErrorTrait)) {
                refs.insert(name.as_str());
            }
        }

        // Walk alias chains — if X is referenced and X aliases Y, Y is also referenced.
        let mut changed = true;
        while changed {
            changed = false;
            let snapshot: Vec<&str> = refs.iter().copied().collect();
            for name in snapshot {
                if let Some(entry) = self.type_registry.get(name)
                    && let TypeKind::Alias { alias_of }
                    | TypeKind::Enum { alias_of }
                    | TypeKind::Bitflags { alias_of } = &entry.kind
                    && refs.insert(alias_of)
                {
                    changed = true;
                }
            }
        }

        refs
    }

    /// Remove unreferenced types from the registry.
    pub fn prune_unreferenced_types(&mut self) {
        let refs: std::collections::HashSet<String> = self
            .referenced_types()
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        self.type_registry
            .retain(|name, _| refs.contains(name.as_str()));
    }

    /// Find the unique type with the given blessing.
    /// Panics if more than one type carries the same blessing.
    pub fn blessed(&self, tag: Blessing) -> Option<(&str, &TypeEntry)> {
        let mut iter = self
            .type_registry
            .iter()
            .filter(|(_, entry)| entry.bless == Some(tag));
        let result = iter.next();
        if let Some((dup, _)) = iter.next() {
            panic!("multiple types blessed as {tag:?} (duplicate: `{dup}`)");
        }
        result.map(|(name, entry)| (name.as_str(), entry))
    }
}

#[cfg(test)]
mod lifetime_tests {
    use super::*;
    use serde_json::{Value, json};

    fn library_with_lifetimes(params: Value) -> Result<Library, serde_json::Error> {
        Library::from_json(&json!({
            "metadata": {"version": SCHEMA_VERSION},
            "prefix": "test", "exported_types": [], "errors": [], "traits": [], "trait_impls": [],
            "type_registry": {"Opaque": {
                "kind": {"handle": {"c_name": "Opaque"}}, "type_tag": 1, "lifetime_params": params
            }}
        }).to_string())
    }

    #[test]
    fn opaque_schema_rejects_missing_or_duplicate_variance_entries() {
        for (params, message) in [
            (json!([{"name": "a"}]), "missing variance"),
            (
                json!([
                    {"name": "a", "variance": "covariant"},
                    {"name": "a", "variance": "invariant"}
                ]),
                "repeats lifetime",
            ),
        ] {
            assert!(
                library_with_lifetimes(params)
                    .unwrap_err()
                    .to_string()
                    .contains(message)
            );
        }
    }

    #[test]
    fn registration_ignores_names_but_compares_variance() {
        let library =
            library_with_lifetimes(json!([{"name": "a", "variance": "covariant"}])).unwrap();
        let entry = &library.type_registry["Opaque"];
        let mut other = entry.clone();
        other.lifetime_params[0].name = "renamed".into();
        assert!(entry.same_registration(&other));
        other.lifetime_params[0].variance = Some(LifetimeVariance::Invariant);
        assert!(!entry.same_registration(&other));
    }

    #[test]
    fn mutable_byte_references_select_the_writable_c_type() {
        let library = Library::from_json(
            &json!({
                "metadata": {"version": SCHEMA_VERSION},
                "prefix": "test", "exported_types": [], "errors": [], "traits": [], "trait_impls": [],
                "type_registry": {
                    "[u8]": {"kind": {"bytes": {"c_name": "TestBytes"}}, "bless": "bytes"},
                    "Path": {"kind": {"bytes": {"c_name": "TestPath"}}, "bless": "path"}
                }
            })
            .to_string(),
        )
        .unwrap();

        let type_ref = |type_name: &str, ref_kind: RefKind| TypeRef {
            type_name: type_name.to_string(),
            ref_kind,
            ref_lifetime: None,
            type_args: vec![],
            optional: false,
            owned: false,
            array_len: None,
            associated_type: None,
        };

        // Only the type blessed as bytes has a writable C typedef next to it.
        assert_eq!(
            library.c_type_of_ref(&type_ref("[u8]", RefKind::Mut)),
            "TestBytesMut"
        );
        assert_eq!(
            library.c_type_of_ref(&type_ref("[u8]", RefKind::Shared)),
            "TestBytes"
        );
        // Paths share the byte-slice layout but have no writable variant, so a
        // mutable reference keeps the read-only spelling instead of naming a
        // typedef the header never emits.
        assert_eq!(
            library.c_type_of_ref(&type_ref("Path", RefKind::Mut)),
            "TestPath"
        );
    }
}
