# Associated types

An exported trait can declare associated types. Each one must be bounded by
exactly one other exported trait, optionally plus `'static`. The bound trait
must have a vtable and be registered in the same `library_definition!`.
`Send` and `Sync` are declared as supertraits of the bound trait, as for
`impl Trait` parameters; adding them to the associated type is rejected.
A returned value lives as long as the callback that returned it, so when the
bound trait has an associated type bounded by `'static`, the associated type
bounded by it must be `'static` too. A `#[cfg]`-gated associated type applies
only where it is compiled in, but an associated type cannot be declared twice
as alternatives under different `#[cfg]`s, and an impl cannot bind one twice.

```rust
#[cfg_attr(feature = "ffi", ffier::export)]
pub trait DisplayBackend {
    #[cfg_attr(feature = "ffi", ffier(index = 0))]
    fn present(&mut self, frame: u32);
}

#[cfg_attr(feature = "ffi", ffier::export)]
pub trait DisplayBackendFactory: Send {
    type Instance: DisplayBackend;

    #[cfg_attr(feature = "ffi", ffier(index = 0))]
    fn create(&mut self) -> Result<Self::Instance, DisplayError>;
}
```

An exported impl binds each associated type to an exported type that
implements the bound, which may be the implementing type itself
(`type Instance = Self;`). The trait itself must be exported: a generated
client cannot rebuild an unexported trait from its impls.

A method can return an associated type as `Self::X` or `Result<Self::X, E>`.
An associated type in a parameter, in an `Option`, or with a default method
body is rejected at compile time, as are generic associated types and
defaults.

## C implementations

The C slot returns an owned handle of the bound trait, which the library
takes. Create it with `{prefix}_vtable_handle_new` and the bound trait's type
tag:

```c
static FtDisplayBackend factory_create(void* self_data, FtError* err_out) {
    Backend* backend = backend_new(self_data); /* freed by backend_vtable.drop */
    return ft_vtable_handle_new(FT_DISPLAY_BACKEND_TYPE_TAG, &backend_vtable, backend);
}
```

The library uses the returned object as `VtableDisplayBackend`, the
associated type of `VtableDisplayBackendFactory`, with no further boxing.
Any other handle, including a library type implementing the bound trait,
aborts. When the bound trait is `Send` or `Sync`, the returned object must be
too; the header states it on the slot.

The library exports no trait dispatch function (`ft_display_backend_factory_create`)
for such a method: its return type depends on the implementor. Library types
implementing the trait keep their own functions, such as
`ft_board_create` for `impl DisplayBackendFactory for Board`.

## Library parameters

A parameter `impl DisplayBackendFactory` must use concrete dispatch, because
`dyn DisplayBackendFactory` would have to name `Instance`. Automatic dispatch
picks concrete dispatch for it, also beside other automatically dispatched
parameters; `#[ffier(dispatch = vtable)]` is rejected.

## Rust clients

The generated client trait keeps the associated type with the client bound,
`type Instance: DisplayBackend;`. A Rust implementation returns any type
implementing the client trait, including a library handle. The client moves
the value into a vtable object of the bound trait.
