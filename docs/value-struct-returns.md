# Value struct returns

A `#[repr(C)]` struct registered with `value` crosses the ABI by value. It can
also be returned as `Option<T>` or as the success value of a `Result`, which
needs an out-parameter plus a presence signal: `None` has to stay
distinguishable from an output the callee never wrote.

All four shapes are generated from the Rust signature alone, so no annotation
chooses the convention. The struct must derive `Copy`: the ABI treats it as
plain data, so drop glue would be unsound.

## Return shapes

| Rust | C |
| --- | --- |
| `T` | `T` |
| `Result<T, E>` | `MylibResult`, `T* result`, `MylibError* err_out` |
| `Option<T>` | `bool`, `T* result` |
| `Result<Option<T>, E>` | `MylibResult`, `bool* result_is_some`, `T* result`, `MylibError* err_out` |

`T` is the generated C struct type, such as `MylibPacket`. `MylibResult` packs
the library tag and error code; `MylibError` is the opaque error handle.

## By value

```rust
#[ffier::export]
pub fn make_packet(sequence: u32) -> Packet {
    Packet { kind: 1, sequence }
}
```

```c
MylibPacket mylib_make_packet(uint32_t sequence);
```

## Result

The status is the return value; the packet comes back through an out-parameter,
written only on success.

```rust
#[ffier::export]
pub fn checked_packet(sequence: u32) -> Result<Packet, PacketError> {
    if sequence == 0 {
        return Err(PacketError::Bad);
    }
    Ok(Packet { kind: 1, sequence })
}
```

```c
MylibResult mylib_checked_packet(uint32_t sequence,
                                 MylibPacket* result,
                                 MylibError* err_out);
```

## Option

There is no error channel, so the presence flag is the return value itself.

```rust
#[ffier::export]
pub fn maybe_packet(sequence: u32) -> Option<Packet> {
    (sequence > 0).then(|| Packet { kind: 1, sequence })
}
```

```c
bool mylib_maybe_packet(uint32_t sequence, MylibPacket* result);
```

## Result of Option

Presence and failure are separate signals, so both need their own output. This
is a method, so the handle comes first:

```rust
#[ffier::export]
impl Device {
    pub fn next_packet(&mut self) -> Result<Option<Packet>, PacketError> {
        match self.state {
            State::Empty => Ok(None),
            State::Ready(packet) => Ok(Some(packet)),
            State::Broken => Err(PacketError::Bad),
        }
    }
}
```

```c
MylibResult mylib_device_next_packet(MylibDevice handle,
                                     bool* result_is_some,
                                     MylibPacket* result,
                                     MylibError* err_out);
```

The same shape appears in trait vtable slots:

```c
typedef struct {
    uint16_t _num_slots;
    uint16_t _reserved1;
    uint32_t _reserved2;
    void (*drop)(void* self_data);
    MylibResult (*next_packet)(void* self_data, bool* result_is_some,
                               MylibPacket* result, MylibError* err_out);
} MylibSourceVtable;
```

## Borrowed inputs

`&T` and `&mut T` are plain pointers, and `Option<&T>` / `Option<&mut T>` are
nullable ones. The C spelling is identical because C has no separate optional
pointer:

| Rust | C |
| --- | --- |
| `&T` | `const T*` |
| `&mut T` | `T*` |
| `Option<&T>` | `const T*` (null means `None`) |
| `Option<&mut T>` | `T*` (null means `None`) |

```rust
#[ffier::export]
pub fn bump_payload(sample: Option<&mut Packet>) {
    if let Some(sample) = sample {
        sample.sequence += 1;
    }
}
```

```c
void mylib_bump_payload(MylibPacket* sample); /* NULL is fine */
```

Optional value *parameters* by value (`Option<T>`) are not supported.

## Slices and arrays

A value struct's Rust layout is its C layout, so an element crosses by value in
a C array. The same holds for scalars, enums, bitflags, and borrow types that
are `#[repr(transparent)]` over their C form, such as `BorrowedFd`:

| Rust | C |
| --- | --- |
| `&[T]` | `const T* x, size_t x_len` |
| `&[T; N]` | `const T x[N]` |
| `&mut [T; N]` | `T x[N]` |
| `[T; N]` | `const T x[N]` |
| field `[T; N]` | `T field[N]` |

A slice, a borrowed array, and a field are reinterpreted in place: nothing is
converted per element. An enum element must therefore hold a declared
discriminant.

An array taken by value is converted element by element instead, so `T` only
needs a C representation, and an owning element moves to the callee:
`[Option<OwnedFd>; 4]` is `const int fds[4]` with `-1` for none, and the
callee owns every fd passed, whether it succeeds or fails. The caller's array is
only read during the call.

`T x[N]` decays to `T*`, the same ABI as a plain pointer; the callee reads
exactly `N` elements, so a shorter array is undefined behaviour. (C99's
`[static N]` would let the compiler check that, but MSVC and C++ reject it.) A
null array aborts.

Slices and arrays of handles stay rejected: a borrow per element cannot be
represented, and C cannot own the pointees of `&[T]` of a handle.

An array cannot be returned, since C cannot return one. Wrap it in a value
struct and return that.

## Lifetimes

A value struct may declare lifetime parameters, which lets it borrow:

```rust
#[ffier::export]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Planes<'a> {
    pub fds: [BorrowedFd<'a>; 4],
    pub count: u32,
}
```

```c
typedef struct {
    int fds[4];
    uint32_t count;
} MylibPlanes;
```

The lifetime is the caller's borrow contract, not a wire representation: C sees
the same bytes for every `'a`. A field cannot be a reference (`&'a u32`), since
only a `#[repr(transparent)]` borrow type has a layout identical to its C form.

## Caller contract

The value out-parameter is written only when a value is present. Read the
signals in this order:

1. For a `Result` form, check the status. A non-success status means the value
   and presence outputs are untouched; read `err_out` and stop.
2. For an optional form, check the presence flag. Absent means `*result` was
   left untouched and still holds whatever the caller put there.
3. Only then read the value.

In the `Result` forms `err_out` may be null when the caller does not care why
the call failed. The status code still reports the failure. The error is then
dropped inside the library without allocating a handle, so passing null leaks
nothing. The generated code never writes through a null `err_out`.

Leaving success outputs untouched means a caller can pass a sentinel-filled
buffer and distinguish "not written" from a real zero value. It does not mean
the buffer is read; never rely on a stale value being meaningful.
