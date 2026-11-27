# Changelog

## Unreleased

### Breaking changes

- Remove handle slices. Exported functions can no longer take or return
  `&[&T]` / `&[T]` of handle (or other non-primitive) types. Borrowed
  handle-slice returns could not preserve their source lifetimes. Such
  signatures are now rejected with a compile error. This removes
  `FfierObjectArray`, `ffier_object_array_get`, `ffier_object_array_free`, the
  `{prefix}_free_object_array` symbol, the C `ObjectArray` /
  `ObjectArrayEntry` typedefs and `*_OBJECT_ARRAY_GET` macro, the generated
  Rust `ForeignSlice`, and the schema's `Return::ObjectArray` and
  `Blessing::ObjectArray`. `&[&str]`, `&[u8]` and primitive slices are
  unaffected.
- Reject borrowed handle returns: `&H`, `&mut H` and `Result<&H, E>` of a
  local or foreign handle (including `&Self`), from methods, free functions
  and trait methods, are a compile error. Neither C nor generated clients
  could keep the returned handle tied to its owner: the Rust client turned
  it into an owned wrapper with no lifetime, and trait forwarders panicked.
  Return an owned handle, a value, or a lifetime-bearing view handle
  instead. The check is type-level as well, so a type alias of a borrowed
  handle is rejected too. A matching receiver reference can be discarded
  with `#[ffier(returns_self)]`.
- `#[ffier(returns_self)]` selects handle replacement for an individual
  `self -> Self` or `self -> Result<Self, E>` method. Other consuming methods
  receive the handle directly. On `&self -> &Self`, `&mut self -> &mut Self`,
  and their `Result` forms, the C ABI discards the reference. Generated
  Rust returns its receiver for chaining.
- Remove the type-wide receiver replacement flag from the schema. Rename
  `Return::is_builder_self` to `Return::replaces_self`.
- `library_definition!` no longer defines `FfiType`, `FfiHandle` and
  `FfiBorrow` at the library crate root; the conversion traits now live in
  `ffier`. Remove imports such as `use crate::{FfiBorrow, FfiType};` from
  modules that define errors with typed payload fields; they are no longer
  needed.

### Fixed

- `&self -> Self`, `&mut self -> Self` and `&self -> Result<Self, E>` are
  ordinary owned returns: C gets a new handle. They used to be taken for
  chaining, so the C function returned `void` and dropped the new object, and
  the generated Rust client did not compile.

## 0.3.1

### Added

- Add support for `&mut [u8]` in exported methods and callbacks.
- Accept fixed-size arrays in value structs, and `&[T; N]` / `&mut [T; N]`
  parameters. A field is `T name[N]` in C and a parameter is
  `T name[static N]`, which decays to the element pointer the extern declares.
  Elements are reinterpreted, not converted: the Rust and C layouts must match,
  which is checked at compile time per instantiation. `[T; N]` by value and
  array returns stay rejected, since C decays an array argument and cannot
  return one while Rust passes a bare array as an aggregate.
- Accept slices of value structs (`&[T]`). The elements cross by value in a C
  array, the same pointer-plus-length shape as a primitive slice, so no
  separate path is needed.
- Accept lifetime parameters on value structs, so a field may hold a
  `#[repr(transparent)]` borrow type such as `BorrowedFd<'a>`. The lifetime is
  the caller's borrow contract; C sees the same bytes for every `'a`.
- Accept `&Path` on every platform.
- Accept `Option<&Path>`; `None` encodes as `FfierBytes::EMPTY`.

### Fixed

- Resolve `macro_rules!` `$t:ty` captures through their invisible group, so a
  capture nested under `&` no longer becomes an unresolvable type name.
- Resolve standard OS types through definition-site aliases, so an exported
  trait mentioning `BorrowedFd` compiles without the crate importing it.
- Reject a type with no schema representation with a proper error message
  instead of generating a broken type-registry key and failing later.

## 0.3.0

### Breaking changes

- Generate one Unix Rust client supporting `ffier-dynlookup` runtime symbol
  loading and feature-selected `ffier-strong` linker calls. `ffier-strong` takes
  precedence when Cargo unifies both features. Neither mode is a default
  feature. Client crates declare an optional `libloading` dependency; pure
  link-only builds need no loader. Remove generator `Options`,
  `generate_with_options`, `generate_from_file_with_options`, and CLI `--weak`.
  Two one-time setters configure the client: unsafe `set_library_handle(handle)`
  fixes the lookup source and `set_load_policy(LoadPolicy)` chooses explicit or
  lazy loading of unloaded symbols, defaulting to `LoadPolicy::Lazy`. Reject
  reconfiguration of either so explicit and lazy loads cannot mix library
  handles. Clients with any exported vtable load one shared handle allocator
  through explicit or lazy loading.
  `require(symbols)` returns the shared `LoadError`; `Symbol::is_available()`
  probes the configured source. Without a setter, the first lookup fixes the
  process namespace.
  `ffier-strong` builds retain the shared API as no-ops. Schema conditions
  restrict the `ffier-strong` API while runtime lookup clients retain optional
  symbol discovery.

- Place generated Rust clients' symbol loading and library configuration API in
  an inline public `ffi` module: `ffi::require`, `ffi::Symbol`,
  `ffi::set_library_handle`, `ffi::set_load_policy`, `ffi::LoadPolicy`,
  `ffi::LoadError`, and `ffi::SetLibraryError`. Library types and functions
  remain at the client root.

- Add independent `send`/`sync` annotations for opaque handles and preserve
  ordinary Send/Sync supertraits on exported callback traits. Rust checks native
  guarantees and generated trait implementations. Traits used in callback
  signatures require registered exported definitions to retain their contracts.
  Declare callback Send/Sync requirements on traits; extra use-site marker
  bounds are unsupported.
- Rename the C `PREFIX_VTABLE_HANDLE` macro to `PREFIX_TEMP_OBJ` and require
  owned vtable handles to come from the generated `PREFIX_vtable_handle_new`
  function. The macro builds a borrowed, call-scoped object that must only be
  passed to borrowed parameters; consuming an unowned handle now aborts at
  runtime instead of freeing foreign memory. Callers that hand-allocated a
  handle for an owned parameter, or relied on their allocator matching Rust's,
  must switch to the constructor. Generated Rust client bindings already do.
- Rename the handle metadata constants to state one fact each:
  `METADATA_OWNED` becomes `METADATA_FFIER_ALLOCATED` (who allocated the
  handle) and `METADATA_BORROWED` becomes `METADATA_INDIRECT` (payload is a
  pointer to a value owned elsewhere). `METADATA_ARRAY_ELEMENT` is removed;
  an object-array element is now `METADATA_INDIRECT` without
  `METADATA_FFIER_ALLOCATED`. A new `METADATA_DROP_VALUE` bit records whether
  the value's destructor is meaningful, so freeing the handle and dropping the
  value are separate decisions instead of one inferred from `METADATA_INDIRECT`.
  `METADATA_DEFAULT_DISPATCH` moves to bit 3 so its method index field starts
  at bit 4. Code reading the raw metadata field must use the new constants.
- Bound vtable method indices to `u16`, matching the `u16` slot count in the
  vtable header. `#[ffier(index = N)]` rejects larger values at compile time
  instead of truncating the generated slot count and the metadata index field.
  The default-dispatch metadata field is a `u16` index starting at bit 4, one
  bit above the default-dispatch flag.
- Move handle allocation and destruction out of `ffier-rt` into a new
  `ffier-bridge` crate. `ffier_rt` now holds only layouts, metadata bits, and
  read-only accessors, so it cannot allocate and cannot choose a mismatched
  allocator. `ffier-bridge` provides `ffier_handle_new`,
  `ffier_handle_new_borrowed`, `ffier_handle_consume`, `ffier_handle_drop`,
  and `ffier_object_array_free`; the `ffier` facade re-exports them, so
  `ffier::` call sites keep working, but `ffier_rt::` paths no longer resolve.
  `FfierObjectArray` gains `items`, `len`, and `is_empty` accessors for readers
  that must not free.
- Require explicit `covariant`, `contravariant`, or `invariant` annotations
  for every exported opaque lifetime. Rust verifies claimed covariance and
  contravariance against the native type. Schema `lifetime_params` now contains
  ordered objects with `name` and `variance`; old name-only lists are rejected.
  Regenerate schemas and Rust clients together. C ABI does not change for
  variance representation.
- Reject conflicting FFI type names during bridge generation instead of
  silently overwriting schema entries. Exported types and traits must have
  unique names within a library, including names from other modules or crates
  and framework types. Users with an error enum named `Error` must rename it
  if their library also registers the built-in `ffier_builtins::Error` trait.
- Require absolute crate paths starting with `::` in `foreign` and
  `foreign_return` annotations, for example `foreign = ::other_lib`. Users must
  update relative annotation paths to avoid module shadowing and ambiguous
  registry comparisons.
- Move vtable length from each handle into an 8-byte vtable header:
  `_num_slots: u16`, `_reserved1: u16`, and `_reserved2: u32`. Count virtual
  method slots, including reserved gaps but excluding drop, rather than bytes.
  Drop remains present even when slot count is zero.
  Handle payloads now contain only the vtable and user-data pointers. Regenerate
  bindings and use the generated C `PREFIX_VTABLE(Type, ...)` macro to initialize
  slot count from the caller's compiled vtable type and zero the reserved fields.
- Reject all exported function and method names starting with `_`, including
  raw identifiers, with a compile-time diagnostic. This prefix is reserved for
  generated code. Users must rename affected functions and methods, including
  methods on traits exported with `no_vtable`.
- Replace trait schema field `max_vtable_slot` with `num_slots`. Users reading
  trait metadata must use the method-slot count directly instead of adding one
  to a highest index.
- Generated Rust fieldless error variants now preserve native `Variant` or
  `Variant()` syntax instead of storing an error handle. Imported fieldless
  errors destroy their native handle immediately; callback returns create
  native errors to transfer to the caller. Fieldless `Display` uses static
  metadata instead of native formatting and creates no native handle. Rebuild
  bridges and regenerate schemas, headers, and bindings together for the new
  `error_new` symbol and variant metadata. Payload errors retain their native
  handles in `VariantData` wrappers.
- The C `{prefix}_error_payload` getter now accepts a field index after the
  error handle. Rust `FfiError::payload` also accepts an index; update manual
  implementations and calls. Rebuild callers with regenerated declarations.
  JSON error variants now use explicit `Fieldless`/`Tuple` data and
  `Typed`/`Opaque` fields instead of flags and a filtered field list.
  Accessing an opaque field, an out-of-bounds index, or a fieldless variant
  panics instead of silently leaving the output untouched. At the C ABI
  boundary, these panics abort the process.
- `result_name` and `result_name_cstr` now always return the raw variant name,
  without message overrides or payload suffixes. Use `result_message` for
  human-readable static text. Keep fieldless static messages and native
  `Display` consistent. Otherwise, native and generated callers show
  different text for the same error.

### Added

- Construct fieldless errors directly in generated Rust clients, including
  callback implementations shared with native Rust. `FfiError` derives accept
  unit variants and implement `from_code`; the native `{prefix}_error_new`
  factory rejects payload variants and unknown error types or codes.
- Inspect payload fields by native tuple index, including fields beside an
  opaque field. Field-level `#[ffier(opaque)]` hides one field; variant-level
  opacity applies it to every field. Generated Rust getters keep native indices.
- Look up static error messages through `{prefix}_result_message`, returning
  `FtStr` without an error handle or allocation. Generated fieldless `Display`
  writes this string directly; payload errors keep native formatting.
- Preserve explicit shared and mutable receiver lifetimes in metadata,
  schema, and native and generated method signatures. Retained local and
  foreign handles and returned values tie to the receiver borrow, and callback
  trampoline receivers must outlive their named borrows (`__T: Trait + 'lt`).
- `#[ffier(skip)]` on a trait-definition method excludes it from FFI plumbing.
  A skipped method needs no `#[ffier(index = N)]`, keeps its native signature
  and default body, and is omitted from default helpers and dynamic
  forwarding. This allows Rust-only methods with non-FFI-able signatures, such
  as `self: Box<Self>` receivers or non-exported return types, on registered
  `no_vtable` callback traits.

### Fixed

- Generate empty trait vtables with zero virtual method slots and only header
  plus drop callback. Native, C, and Rust generators use the same slot count;
  explicitly reserved slots still count when no methods remain.
- Retain registry types referenced only by typed error payload fields during
  schema pruning, including their alias, enum, and bitflags dependencies.
- Forward native error handles from generated Rust callbacks instead of boxing
  client wrappers as native handles. Preserve error type tags, variant codes,
  and ownership when returning library errors through callbacks.
- Preserve declared, compiler-verified variance for opaque client lifetimes.
  Invariant native lifetimes cannot shorten through shared client references
  and install shorter-lived borrows through interior-mutable native types.
- Preserve receiver mutability and the receiver tie of elided output
  lifetimes in extracted trait default helpers. `&mut self` defaults now
  extract to `__self: &'lt mut (impl Trait + ?Sized)` and elided returns
  borrow from the receiver, not from other parameters.

### Changed

- Exported traits keep only their `Send`/`Sync` supertraits in the schema and
  generated clients, so another supertrait cannot be reproduced. Reject such a
  trait everywhere instead of only when it also declares a thread guarantee; a
  `no_vtable` trait is exempt because concrete-only dispatch means nobody can
  implement it through the ABI. Previously `trait T: Debug` was accepted with
  `Debug` silently dropped while `trait T: Send + Debug` was rejected, so the
  declaration of a thread guarantee made an existing hole visible.
- Reject typed `self` parameters (`self: &Self`), `'static` receivers on
  vtable traits (use a named method lifetime or `no_vtable`), lifetime bounds
  and where clauses other than `Self: Sized`, and named reference lifetimes on
  non-byte slice parameters. These contracts cannot be represented in the
  schema; they now fail at the macro instead of silently weakening generated
  client signatures. `Self: Sized` is accepted on any exported method: it only
  relaxes object safety and imposes nothing on callers.

## 0.2.0
