# ffier

Rust FFI code generator. Annotate Rust types/traits with proc macros, generate C headers and Rust client bindings from a JSON schema.

## Stability

The library API, ABI, and JSON schema are **not stable**. Breaking changes to any of these are expected and acceptable.

## Architecture

```
ffier              lib — re-exports ffier-impl + ffier-rt + ffier-bridge + ffier-builtins
ffier-impl         proc-macro crate — all codegen
  src/lib.rs         #[export], #[derive(FfiError)], library_definition!, etc.
  src/meta.rs        metadata types (MetaMethod, etc.) + syn::Parse impls
  src/bridge/        extern "C" bridge generation + JSON schema emission
ffier-rt           handle layout, metadata bits, read-only accessors — no allocation
ffier-bridge       handle allocation and destruction (Box::new / Box::from_raw)
ffier-builtins     pre-annotated PushStr + Error traits
ffier-schema       JSON schema types (serde) — read by generators
ffier-gen-c-header     reads JSON → C header
ffier-gen-rust-client  reads JSON → Rust client bindings
```

Handle metadata bits and the runtime invariants they encode are documented in
`docs/handle-metadata.md`.

### Conditional FFI

Users gate FFI annotations behind a Cargo feature using standard `cfg_attr`:

```rust
#[cfg_attr(feature = "ffi", ffier::export)]
impl Widget { ... }

#[cfg_attr(feature = "ffi", ffier::export)]
pub trait Processor {
    #[cfg_attr(feature = "ffi", ffier(index = 0))]
    fn process(&self, input: i32) -> i32;
}

#[cfg_attr(feature = "ffi", ffier::export(reserved(1, 3), foreign))]
pub trait ExternalTrait { ... }

#[cfg(feature = "ffi")]
ffier::library_definition!("ft", library_tag = 1, Widget = 2, ...);
```

When the feature is off, all annotations are stripped by `cfg_attr` and
the crate compiles as pure Rust with no FFI overhead. The proc macro
understands `cfg_attr`-wrapped `#[ffier(...)]` attributes and unwraps
them during expansion.

`export_bitflags!` always defines the type (via `bitflags!`); FFI metadata
is unconditionally emitted but only referenced by `library_definition!`
which the user gates behind `#[cfg]`.

### Bridge generation

`library_definition!` emits a `__ffier_{prefix}_metadata!` macro
that drives a chain of metadata macros through each registered type,
accumulating metadata blobs. The chain's base case calls
`ffier::__generate_bridge` (a proc macro in ffier-impl) which produces
all `extern "C"` bridge functions and writes the JSON schema.

The bridge is generated via `ffier::generate_bridge!`:
```rust
// From the same crate as library_definition! (local):
ffier::generate_bridge!(local = __ffier_ft_metadata,
    schema_output = "../../target/ffier-ft.json");

// From a separate cdylib crate (external):
ffier::generate_bridge!(external = mylib::__ffier_ft_metadata,
    schema_output = "../../target/ffier-ft.json");
```

`schema_output` is relative to `CARGO_MANIFEST_DIR` (the crate calling the macro).

### Method kinds

Methods in the proc-macro token stream carry an explicit `method_kind` tag:

- `method_kind = definition` — trait definition method. Carries `index`, `has_default`, `raw_handle`.
- `method_kind = impl` — concrete method (struct impl or trait impl). Carries `ffi_name`, `returns_self`.

## Ownership across the boundary

Freeing memory on the wrong side of the boundary is the most common bug class
in this project. **The Rust library and the generated Rust client have
different allocators, even though both are Rust** (the library is a separate
cdylib with its own global allocator; the same holds for C callers). So
whichever side allocates a value must also free it: by its own drop, or
through a function it exports (`{prefix}_str_free`, `{prefix}_path_free`,
`{prefix}_error_destroy`, a vtable's `drop`). Never rebuild a `Box`, `String`
or `Vec` from memory the other side allocated. The client once did exactly
that with a library's `Box<str>`.

In every change and review, for each value crossing the boundary (params,
returns, out-params, errors, callbacks, slices, arrays, value structs,
aliases), check:

- the side that frees it is the side that allocated it;
- ownership moves exactly once on every path (errors, panics, early returns,
  a missing dynamic symbol), with no double free and no leak;
- the contract is stated where the caller reads it (C header, generated Rust
  signature, docs).

## Testing

```sh
cargo test          # runs all tests (170+)
cargo build         # full workspace build
```

You must run `just check` (fmt + clippy + tests) before every commit and ensure it passes.

## Git: AI Attribution

You must include an `Assisted-by` trailer identifying the tool and model used — e.g. `Assisted-by: OpenCode:claude-opus-4.6`. The trailer should appear before `Signed-off-by`.
