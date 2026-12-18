# Changelog

## 0.4.1

### Added

- Accept Windows `OwnedSocket` parameters and return values. Generated C
  headers use Winsock's `SOCKET` and document that ownership of a socket
  parameter transfers to the callee even on failure. Generated Rust clients
  use `std::os::windows::io::OwnedSocket`.

## 0.4.0

### Breaking changes

- Generated JSON schemas require `metadata.version` set to `"0.4.0"`. Both
  generators reject other versions. The Rust client generator's `generate`
  function now returns a `Result`.
- Remove handle slices (`&[&T]` / `&[T]` of handles) and their C and Rust
  support types.
- Reject borrowed handle returns (`&H`, `Result<&H, E>`), aliases included.
- `#[ffier(returns_self)]` selects receiver replacement per method; the
  schema's type-wide flag is removed and `Return::is_builder_self` is renamed
  `Return::replaces_self`.
- The conversion traits live in `ffier`; `library_definition!` no longer
  defines them at the crate root.
- Generated Rust clients expose raw symbols and vtable layouts under `ffi`.
  Symbol loading and configuration move to the generated `ffier` module.
- Generated Rust clients depend directly on `ffier-rt` under its package name.
- Generated Rust clients take and return owned strings as `ffier::OwnedStr`,
  freed through the library, instead of `Box<str>`.
- Exported enums and bitflags defined in a submodule of another crate need
  `#[ffier::reexport]` at that crate's root, like handles.
- Reject exported `unsafe fn`s; `ffier::Error::result` is an `unsafe fn`.
- `FfiError` rejects duplicate codes and messages containing NUL.
- `#[ffier(skip)]` on an inherent method keeps it out of the FFI.
- Generated client error enums are `#[non_exhaustive]`. A variant marked
  `#[ffier(unknown)]` also receives the codes a client does not know.
- Remove the generated client's unconstructible `Vtable{Trait}` types.
- A null, uninitialized or mistyped handle aborts instead of being undefined
  behaviour.
- The schema's `Method.ffi_name` is optional: a trait method returning an
  associated type has no trait dispatch function.

### Added

- Export `const` items with literal values (`bool`, `&str`, integers, `f32`,
  `f64`) through `#[ffier::export]` and a `const Path` entry in
  `library_definition!`. The C header gets a `#define`, the Rust client a
  `pub const`. The schema gains a `constants` section.
- Never-returning functions: `!`, `Never` and `Result<Never, E>`.
- Associated types on exported traits, bounded by another exported trait. A C
  implementation returns a vtable object of the bound trait.
- A callback may report a payload-free error as its result constant alone.
- Accept `Box<Path>`, freed with the new `{prefix}_path_free` (dropping
  `ffier::OwnedPath` in Rust clients), and the Windows builtin
  `ffier::builtins::path_from_wide`.
- Accept slices of value structs, enums and bitflags.
- Accept fixed-size arrays as value-struct fields and as parameters, borrowed
  or owned.
- Accept lifetime parameters on value structs.
- The C header marks consumed handles and moved fds.
- The C header declares its API `extern "C"` for C++ callers.

### Changed

- The C header separates declarations with blank lines, marks sections with
  banners, and keeps consecutive declarations under one guard in one `#if`
  block, with no empty blocks.
- The C header declares Windows handles as `HANDLE` instead of `void *`, and
  includes `<windows.h>` on Windows when a declaration passes one.

### Fixed

- A library without fallible functions or callbacks gets a C header: the schema
  pruned the result, string and vtable handle types that every library's
  utility functions name, and the generator panicked.
- Exported bridges and trait helpers expand in the same order on every build.
- The C header generator rejects a constant, primitives prefix or header guard
  in its `{PREFIX}_CFG_*` guard macro namespace, such as `FT_CFG_FEATURE_X`
  from `CfgFeature::X`; it changed which guarded declarations a consumer saw.
- The C header declares a parameterless function `(void)`; before C23, `()`
  declared no prototype, so a call with arguments compiled.
- The C header appends `_` to a parameter, field or callback slot name that is
  a C or C++ keyword, a likely macro (`stdin`, `linux`, `ERROR`), reserved
  (`_Bool`), or already taken in its declaration (`handle` next to a method's
  receiver, `new` next to `new_`).
- `&self -> Self`, `&mut self -> Self` and `&self -> Result<Self, E>` return
  a new handle; they used to drop it.
- The bridge checks that each type the schema names is the type it uses.
- A callee replacing a `&mut` foreign handle argument aborts instead of
  leaving the caller with a freed handle.
- A `{NULL, 0}` string or byte slice reads as empty.
- An exported trait method taking `self` by value is rejected with a clear
  error instead of a bridge that does not compile.
- A generated client resolves a symbol and boxes its callbacks before it
  releases owned arguments.
- A function returning a value that keeps a foreign handle argument's borrow
  is rejected; the borrow pointed into the bridge's stack.

## 0.3.1

### Added

- Add support for `&mut [u8]` in exported methods and callbacks.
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
