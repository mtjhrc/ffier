//! Conversions between Rust types and their C representations.
//!
//! Every trait takes a token type parameter `Tok`. Each generated crate (a
//! library defined with `library_definition!`, or a generated Rust client)
//! defines its own `__FfierLocalToken` and implements these traits with it.
//! Because the token is local to that crate, the orphan rule lets the crate
//! implement the traits for types defined in other crates, such as a library
//! exporting an enum from a dependency.
//!
//! The built-in conversions below are implemented for every token, so
//! generated code passes its own token for every type without having to know
//! which types are built-in.

use core::ffi::c_void;
use std::path::Path;

use crate::{FfierBytes, FfierMutBytes, ffier_handle_borrow, ffier_handle_borrow_mut};

/// A Rust type with a C representation.
pub trait FfiType<Tok> {
    /// The C ABI representation.
    type CRepr;
    /// Crosses the ABI as an opaque handle pointer.
    const IS_HANDLE: bool = false;
    /// A borrowed handle (`&H` / `&mut H`), which cannot be returned.
    const IS_BORROWED_HANDLE: bool = false;
}

/// Convert a Rust value into its C representation.
pub trait IntoC<Tok>: FfiType<Tok> {
    fn into_c(self) -> Self::CRepr;
}

/// Reconstruct a Rust value from its C representation.
pub trait FromC<Tok>: FfiType<Tok> {
    /// # Safety
    /// `repr` must be a valid C representation of this type; for handle
    /// types it must be a valid handle pointer.
    unsafe fn from_c(repr: Self::CRepr) -> Self;
}

/// Produce a C representation from `&self` without consuming it.
///
/// Used by error payload getters to borrow data from an error handle.
/// Only implemented for types that can appear as error payload fields.
pub trait FfiBorrow<Tok>: FfiType<Tok> {
    fn borrow_as_c(&self) -> Self::CRepr;
}

/// An opaque handle type.
pub trait FfiHandle<Tok> {
    /// The handle's name, for diagnostics and foreign-type checks.
    const C_HANDLE_NAME: &'static str;
    /// The library-qualified type tag stored in every handle.
    const TYPE_TAG: u32;
}

/// A handle whose Rust value lives inside the handle allocation (the
/// library side). A C handle pointer can be borrowed as `&T`.
pub trait NativeHandle<Tok>: FfiHandle<Tok> {}

/// A `&mut` foreign handle argument, held in a local slot for the call.
///
/// C passes the handle itself, as for a local `&mut` handle, so the caller
/// keeps using the same pointer afterwards. A callee that replaces the
/// wrapper (`*item = ..`, `mem::swap`) has already dropped the caller's handle
/// and cannot hand the new one back. Dropping the slot after the call panics
/// then, which aborts at the C boundary before the caller sees the freed
/// handle.
#[doc(hidden)]
pub struct FfierForeignMutSlot {
    slot: *mut c_void,
    original: *mut c_void,
}

impl FfierForeignMutSlot {
    pub fn new(handle: *mut c_void) -> Self {
        Self {
            slot: handle,
            original: handle,
        }
    }

    /// Borrow the handle as its client wrapper for the call.
    ///
    /// # Safety
    /// As [`ClientHandle::borrow_handle_mut`]: the handle must be a valid,
    /// uniquely owned handle of `T` for every lifetime of `T`.
    pub unsafe fn borrow_mut<Tok, T: ClientHandle<Tok>>(&mut self) -> &mut T {
        unsafe { T::borrow_handle_mut(&mut self.slot) }
    }
}

impl Drop for FfierForeignMutSlot {
    fn drop(&mut self) {
        assert!(
            self.slot == self.original,
            "ffier: the callee replaced a `&mut` foreign handle argument; C passes \
             the handle itself, so the replacement cannot reach the caller"
        );
    }
}

/// A generated client wrapper around a handle pointer. `&T` passes the
/// pointer the wrapper holds.
///
/// # Safety
/// Implementations must wrap handles of the provider and type identified by
/// `FfiHandle` and destroy owned handles through that provider. `Self` must
/// have the layout of the handle pointer it wraps, since `borrow_handle` and
/// `borrow_handle_mut` view a pointer slot as `Self`.
pub unsafe trait ClientHandle<Tok>: FfiHandle<Tok> + Sized {
    /// The wrapped handle pointer, still owned by `self`.
    fn as_handle(&self) -> *mut c_void;

    /// Borrow a handle from its pointer slot without taking ownership.
    ///
    /// # Safety
    /// The slot must hold a valid handle of this type for the borrow and every
    /// lifetime of `Self`. Access to the handle must respect the shared borrow.
    unsafe fn borrow_handle(slot: &*mut c_void) -> &Self;

    /// Borrow a handle from its pointer slot as `&mut Self`.
    ///
    /// # Safety
    /// The slot must hold a valid, uniquely owned handle of this type for
    /// every lifetime of `Self`. Access must respect the exclusive borrow.
    /// The `&mut Self` may replace the wrapper, writing another handle into
    /// the slot and dropping the original: the caller owns whatever the slot
    /// holds after the borrow.
    unsafe fn borrow_handle_mut(slot: &mut *mut c_void) -> &mut Self;

    /// Release the handle pointer without destroying it.
    fn into_raw(self) -> *mut c_void;
    /// Take ownership of a handle pointer.
    ///
    /// # Safety
    /// The handle must be valid, uniquely owned, and valid for every
    /// lifetime of `Self`.
    unsafe fn from_raw(handle: *mut c_void) -> Self;
}

/// Error payload access for an exported error type.
///
/// Implemented by `derive(FfiError)` in the error's defining crate, for every
/// token whose field conversions exist.
pub trait FfiErrorPayload<Tok> {
    /// Shallow-copy the indexed payload field's CRepr into `out_buf`.
    /// The written CRepr borrows from `&self`; the caller must not let it
    /// outlive the error value. Indices refer to native tuple positions,
    /// including opaque fields.
    ///
    /// # Panics
    /// Panics if the index is out of bounds, the field is opaque, or the
    /// buffer is too small.
    ///
    /// # Safety
    /// `out_buf` must be valid and aligned for the selected field's CRepr,
    /// with at least `buf_size` bytes.
    unsafe fn payload(&self, index: usize, out_buf: *mut c_void, buf_size: usize);
}

// ---------------------------------------------------------------------------
// Borrowed handles
// ---------------------------------------------------------------------------

impl<Tok, T: FfiHandle<Tok> + 'static> FfiType<Tok> for &T {
    type CRepr = *mut c_void;
    const IS_HANDLE: bool = true;
    const IS_BORROWED_HANDLE: bool = true;
}

impl<Tok, T: FfiHandle<Tok> + 'static> FfiType<Tok> for &mut T {
    type CRepr = *mut c_void;
    const IS_HANDLE: bool = true;
    const IS_BORROWED_HANDLE: bool = true;
}

impl<Tok, T: NativeHandle<Tok> + 'static> FromC<Tok> for &T {
    unsafe fn from_c(repr: *mut c_void) -> Self {
        unsafe { ffier_handle_borrow::<T>(repr, <T as FfiHandle<Tok>>::TYPE_TAG) }
    }
}

impl<Tok, T: NativeHandle<Tok> + 'static> FromC<Tok> for &mut T {
    unsafe fn from_c(repr: *mut c_void) -> Self {
        unsafe { ffier_handle_borrow_mut::<T>(repr, <T as FfiHandle<Tok>>::TYPE_TAG) }
    }
}

impl<Tok, T: ClientHandle<Tok> + 'static> IntoC<Tok> for &T {
    fn into_c(self) -> *mut c_void {
        self.as_handle()
    }
}

impl<Tok, T: ClientHandle<Tok> + 'static> IntoC<Tok> for &mut T {
    fn into_c(self) -> *mut c_void {
        self.as_handle()
    }
}

// ---------------------------------------------------------------------------
// Built-in types
// ---------------------------------------------------------------------------

/// Types whose Rust value is their own C representation.
macro_rules! impl_identity {
    ($($ty:ty),* $(,)?) => {$(
        impl<Tok> FfiType<Tok> for $ty {
            type CRepr = $ty;
        }
        impl<Tok> IntoC<Tok> for $ty {
            fn into_c(self) -> $ty { self }
        }
        impl<Tok> FromC<Tok> for $ty {
            unsafe fn from_c(repr: $ty) -> $ty { repr }
        }
    )*};
}

impl_identity!(
    i8,
    i16,
    i32,
    i64,
    u8,
    u16,
    u32,
    u64,
    isize,
    usize,
    bool,
    f32,
    f64,
    *mut c_void,
    *const c_void,
);

/// Primitives that can appear as error payload fields.
macro_rules! impl_identity_borrow {
    ($($ty:ty),* $(,)?) => {$(
        impl<Tok> FfiBorrow<Tok> for $ty {
            fn borrow_as_c(&self) -> $ty { *self }
        }
    )*};
}

impl_identity_borrow!(
    i8, i16, i32, i64, u8, u16, u32, u64, isize, usize, bool, f32, f64,
);

impl<Tok> FfiType<Tok> for &str {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for &str {
    fn into_c(self) -> FfierBytes {
        unsafe { FfierBytes::from_str(self) }
    }
}
impl<Tok> FromC<Tok> for &str {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        unsafe { core::str::from_utf8_unchecked(repr.into_bytes()) }
    }
}
impl<Tok> FfiBorrow<Tok> for &str {
    fn borrow_as_c(&self) -> FfierBytes {
        unsafe { FfierBytes::from_str(self) }
    }
}

/// `None` encodes as `FfierBytes::EMPTY` (null data pointer).
impl<Tok> FfiType<Tok> for Option<&str> {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for Option<&str> {
    fn into_c(self) -> FfierBytes {
        match self {
            Some(s) => unsafe { FfierBytes::from_str(s) },
            None => FfierBytes::EMPTY,
        }
    }
}
impl<Tok> FromC<Tok> for Option<&str> {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        if repr.data.is_null() {
            None
        } else {
            unsafe { Some(core::str::from_utf8_unchecked(repr.into_bytes())) }
        }
    }
}

/// An owned string; the allocation transfers with the representation.
impl<Tok> FfiType<Tok> for Box<str> {
    type CRepr = FfierBytes;
}
// Owned strings and paths cross as one allocation, a leaked `Box<[u8]>`, which
// only the library that allocated it may take back: the generated
// `{prefix}_str_free` / `{prefix}_path_free` do, as does passing the value back
// into one of that library's functions.

/// Hand an owned byte allocation to C.
fn leak_bytes(bytes: Box<[u8]>) -> FfierBytes {
    let len = bytes.len();
    FfierBytes {
        data: Box::into_raw(bytes) as *const u8,
        len,
    }
}

/// Take back an allocation [`leak_bytes`] handed out.
///
/// # Safety
/// `repr` must come from [`leak_bytes`] in this library, and not have been
/// taken back before.
unsafe fn reclaim_bytes(repr: FfierBytes) -> Box<[u8]> {
    assert!(
        !repr.data.is_null(),
        "ffier: an owned string or path must not be null"
    );
    unsafe {
        Box::from_raw(core::ptr::slice_from_raw_parts_mut(
            repr.data as *mut u8,
            repr.len,
        ))
    }
}

/// Free an owned string or path this library handed to C. Null is a no-op.
///
/// Generated `{prefix}_str_free` / `{prefix}_path_free` call this; it is not
/// part of the hand-written API.
///
/// # Safety
/// As for taking the value back: `repr` must be null or an owned string or
/// path this library returned and nothing has freed or passed back since.
#[doc(hidden)]
pub unsafe fn ffier_free_bytes(repr: FfierBytes) {
    if !repr.data.is_null() {
        drop(unsafe { reclaim_bytes(repr) });
    }
}

impl<Tok> IntoC<Tok> for Box<str> {
    fn into_c(self) -> FfierBytes {
        leak_bytes(self.into_boxed_bytes())
    }
}
/// The string must have been returned by this library: it is freed with this
/// library's allocator.
impl<Tok> FromC<Tok> for Box<str> {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        // SAFETY: the caller passes back a string this library leaked, which
        // was valid UTF-8 then.
        unsafe { std::str::from_boxed_utf8_unchecked(reclaim_bytes(repr)) }
    }
}
impl<Tok> FfiBorrow<Tok> for Box<str> {
    fn borrow_as_c(&self) -> FfierBytes {
        FfierBytes {
            data: self.as_ptr(),
            len: self.len(),
        }
    }
}

impl<Tok> FfiType<Tok> for &[u8] {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for &[u8] {
    fn into_c(self) -> FfierBytes {
        unsafe { FfierBytes::from_bytes(self) }
    }
}
impl<Tok> FromC<Tok> for &[u8] {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        unsafe { repr.into_bytes() }
    }
}

impl<Tok> FfiType<Tok> for &mut [u8] {
    type CRepr = FfierMutBytes;
}
impl<Tok> IntoC<Tok> for &mut [u8] {
    fn into_c(self) -> FfierMutBytes {
        unsafe { FfierMutBytes::from_bytes(self) }
    }
}
impl<Tok> FromC<Tok> for &mut [u8] {
    unsafe fn from_c(repr: FfierMutBytes) -> Self {
        unsafe { repr.into_bytes() }
    }
}

// ---------------------------------------------------------------------------
// Fixed-size arrays
// ---------------------------------------------------------------------------
//
// `&[T; N]` crosses as a pointer to the element's C representation, which is
// what the C parameter `T a[N]` decays to. The elements are reinterpreted
// rather than converted, so `T`'s Rust layout must be identical to its `CRepr`.
//
// That property cannot be inferred from size and alignment alone: a `u8` and a
// `bool` agree on both yet only one is valid for every bit pattern. It is
// therefore declared by the [`FfiTransparent`] marker trait, which is implemented for
// exactly the set of types that may appear as a value-struct field — the same
// layout guarantee is needed in both positions. A type without the impl (a
// handle, a `Box<str>`, a path) fails to compile where it is used, naming the
// requirement, instead of being reinterpreted.
//
// The helpers are free functions rather than `FfiType` impls: an `impl` for
// `&[T; N]` would overlap the blanket `impl` for `&T where T: FfiHandle`.
// Slices take the same route — `&[u32]` has no `FfiType` impl either, since a
// slice needs the pointer *and* a length parameter.

/// Whether a type's Rust layout is identical to its C representation.
///
/// This is the property a value-struct field, a fixed-size array element, and a
/// slice element all need: the Rust bytes *are* the C bytes, so no conversion
/// happens between them. The name mirrors `#[repr(transparent)]` without
/// requiring it — a scalar is transparent in this sense on its own, and a value
/// struct is one because every field is.
///
/// ```
/// # use ffier_rt::{FfiTransparent, FfiType};
/// # struct Tok;
/// # #[repr(transparent)] #[derive(Clone, Copy)] struct Meters(i32);
/// impl FfiType<Tok> for Meters { type CRepr = i32; }
/// unsafe impl FfiTransparent<Tok> for Meters {}
/// ```
///
/// # Safety
/// `Self` and `<Self as FfiType<Tok>>::CRepr` must have the same size,
/// alignment and layout, so the C bytes can be read as `Self` in place.
///
/// Value validity is the C caller's contract, not this trait's: an enum
/// discriminant, or an fd number (never `-1` for `BorrowedFd` / `OwnedFd`), is
/// only valid if C produced a valid one. What must not implement this trait is
/// a type whose Rust representation differs from its C one — a handle, an
/// owning `Box`, a fat pointer — because reinterpreting the C bytes would then
/// read a pointer or a length that was never there.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot cross the ffier ABI as a plain value",
    label = "not a value type: its Rust layout is not its C representation",
    note = "a value struct field, a fixed-size array element, and a slice element must \
            be layout-identical to their C form",
    note = "scalars, enums, bitflags, borrow types (`BorrowedFd`, `OwnedFd`, `BorrowedHandle`, \
            `OwnedHandle`) and other value structs qualify",
    note = "handles, `Box<str>`, `&str`, `&[u8]` and `&Path` do not: they cross as opaque \
            pointers or as pointer-plus-length, so they cannot be reinterpreted in place"
)]
pub unsafe trait FfiTransparent<Tok>: FfiType<Tok> {}

/// Compiles only for an [`FfiTransparent`] `T`. Generated code names it to
/// check a value-struct field, so the check cannot be satisfied without the
/// unsafe impl.
#[doc(hidden)]
pub fn ffier_assert_transparent<Tok, T: FfiTransparent<Tok>>() {}

/// The scalars, whose Rust value is their own C representation.
macro_rules! impl_transparent {
    ($($ty:ty),* $(,)?) => {$(
        unsafe impl<Tok> FfiTransparent<Tok> for $ty {}
    )*};
}

impl_transparent!(
    i8, i16, i32, i64, u8, u16, u32, u64, isize, usize, f32, f64, bool,
);

/// File descriptors are `#[repr(transparent)]` over the integer C sees.
#[cfg(unix)]
mod fd_transparent {
    use std::os::fd::{BorrowedFd, OwnedFd};

    use super::FfiTransparent;

    unsafe impl<Tok> FfiTransparent<Tok> for BorrowedFd<'_> {}
    unsafe impl<Tok> FfiTransparent<Tok> for OwnedFd {}
}

/// Windows handles are `#[repr(transparent)]` over the pointer C sees.
#[cfg(windows)]
mod handle_transparent {
    use std::os::windows::io::{BorrowedHandle, OwnedHandle};

    use super::FfiTransparent;

    unsafe impl<Tok> FfiTransparent<Tok> for BorrowedHandle<'_> {}
    unsafe impl<Tok> FfiTransparent<Tok> for OwnedHandle {}
}

/// Reinterpret `value` as `U`, a type that differs from `T` only in its
/// lifetimes.
///
/// The Rust type of a vtable slot spells every lifetime `'static`, which is
/// what lets one type serve every call. An argument borrowing from the caller,
/// such as a value struct holding a `BorrowedFd<'a>`, does not meet that. The
/// callback only uses it during the call, so it is passed with its lifetimes
/// erased: lifetimes never change a type's layout.
///
/// Generated code calls this; it is not part of the hand-written API.
///
/// # Safety
/// `U` must be `T` with only lifetimes changed, and the receiver must not keep
/// any borrow it holds past the call.
#[doc(hidden)]
#[inline(always)]
pub unsafe fn ffier_erase_lifetimes<T, U>(value: T) -> U {
    const {
        assert!(
            size_of::<T>() == size_of::<U>() && align_of::<T>() == align_of::<U>(),
            "ffier: a lifetime erasure must not change the layout"
        )
    };
    let value = core::mem::ManuallyDrop::new(value);
    // SAFETY: the caller guarantees `U` is `T` up to lifetimes, so the bytes
    // are a valid `U`; `value` is not dropped, so ownership moves once.
    unsafe { core::ptr::read((&raw const *value).cast::<U>()) }
}

/// View a Rust slice of values as the C slice C expects.
///
/// The elements are not converted: the returned slice is a reinterpretation of
/// the same bytes at the element's C representation, so `FfiTransparent` is what
/// makes it sound. Only the pointer type changes, which is the whole of the
/// conversion — the length is unchanged because the element size is.
///
/// Generated code calls this; it is not part of the hand-written API.
pub fn ffier_slice_c<Tok, T: FfiTransparent<Tok>>(values: &[T]) -> &[T::CRepr] {
    // SAFETY: `FfiTransparent` guarantees the element's Rust bytes are its C
    // bytes, so the slice has the same length and layout under either type.
    unsafe { core::slice::from_raw_parts(values.as_ptr().cast::<T::CRepr>(), values.len()) }
}

/// View a C slice of an element's representation as the Rust slice it stands
/// for.
///
/// The inverse of [`ffier_slice_c`]. `FfiTransparent` makes the layouts agree,
/// but a C value is not necessarily a valid `T`: an enum discriminant or an fd
/// number is only valid if C produced a valid one.
///
/// Generated code calls this; it is not part of the hand-written API.
///
/// # Safety
/// Every element of `values` must be a valid `T`.
#[doc(hidden)]
pub unsafe fn ffier_slice_rust<Tok, T: FfiTransparent<Tok>>(values: &[T::CRepr]) -> &[T] {
    // SAFETY: `FfiTransparent` guarantees the element's C bytes have the Rust
    // layout, and the caller guarantees each one is a valid `T`.
    unsafe { core::slice::from_raw_parts(values.as_ptr().cast::<T>(), values.len()) }
}

/// A fixed-size array of values is itself a value: its layout is `N` copies of
/// the element's, and its C representation is the same array.
impl<Tok, T: FfiTransparent<Tok>, const N: usize> FfiType<Tok> for [T; N] {
    type CRepr = [T::CRepr; N];
}

// SAFETY: the array's layout is `N` elements of `T`, each of which is layout
// identical to its C representation, so the whole array is too.
unsafe impl<Tok, T: FfiTransparent<Tok>, const N: usize> FfiTransparent<Tok> for [T; N] {}

/// Lend a borrowed fixed-size array to C as a pointer to the element's C
/// representation.
///
/// The cast is the ABI: a C parameter declared `T a[N]` decays to `T*`. The
/// `FfiTransparent` bound is what makes reinterpreting the elements sound, so an
/// element that does not declare it fails to compile here.
pub fn ffier_array_ptr<Tok, T: FfiTransparent<Tok>, const N: usize>(
    array: &[T; N],
) -> *const T::CRepr {
    array.as_ptr().cast::<T::CRepr>()
}

/// [`ffier_array_ptr`] for a mutable borrow.
pub fn ffier_array_ptr_mut<Tok, T: FfiTransparent<Tok>, const N: usize>(
    array: &mut [T; N],
) -> *mut T::CRepr {
    array.as_mut_ptr().cast::<T::CRepr>()
}

/// Borrow a C array of `N` elements as `&[T; N]`.
///
/// Generated code calls this; it is not part of the hand-written API.
///
/// # Safety
/// `ptr` must point to `N` elements that are each a valid `T`, and stay valid
/// for the reference the caller takes.
///
/// # Panics
/// If `ptr` is null.
#[doc(hidden)]
pub unsafe fn ffier_array_ref<'a, Tok, T: FfiTransparent<Tok>, const N: usize>(
    ptr: *const T::CRepr,
) -> &'a [T; N] {
    assert!(!ptr.is_null(), "ffier: an array argument must not be null");
    // Going through the slice establishes the element count rather than
    // asserting it, so `try_from` cannot fail: the length is checked by
    // construction.
    let slice = unsafe { core::slice::from_raw_parts(ptr.cast::<T>(), N) };
    <&[T; N]>::try_from(slice).expect("slice has exactly N elements")
}

/// [`ffier_array_ref`] for a mutable borrow.
///
/// Generated code calls this; it is not part of the hand-written API.
///
/// # Safety
/// As [`ffier_array_ref`], plus exclusive access for the reference's lifetime.
///
/// # Panics
/// If `ptr` is null.
#[doc(hidden)]
pub unsafe fn ffier_array_ref_mut<'a, Tok, T: FfiTransparent<Tok>, const N: usize>(
    ptr: *mut T::CRepr,
) -> &'a mut [T; N] {
    assert!(!ptr.is_null(), "ffier: an array argument must not be null");
    let slice = unsafe { core::slice::from_raw_parts_mut(ptr.cast::<T>(), N) };
    <&mut [T; N]>::try_from(slice).expect("slice has exactly N elements")
}

/// Convert each element of an owned array to its C representation.
///
/// An array taken by value crosses as a pointer to `N` elements, which is what
/// a C parameter `T a[N]` decays to. Unlike a borrowed array, its elements are
/// converted one by one rather than reinterpreted, so `T`'s Rust and C layouts
/// may differ (`Option<OwnedFd>` is an `int` with `-1` for `None`), and an
/// owning element moves: every element is consumed into the returned array.
/// Pass it to C with `.as_ptr()`, keeping it alive for the call.
///
/// Generated code calls this; it is not part of the hand-written API.
#[doc(hidden)]
pub fn ffier_array_into_c<Tok, T: IntoC<Tok>, const N: usize>(values: [T; N]) -> [T::CRepr; N] {
    const { assert!(!T::IS_HANDLE, "ffier: handles cannot be array elements") };
    values.map(IntoC::into_c)
}

/// Take an owned array of `N` elements from C, converting each one.
///
/// The inverse of [`ffier_array_into_c`]. The memory behind `ptr` stays the
/// caller's and is only read; ownership of what each element stands for (an
/// fd, say) moves into the returned array.
///
/// Generated code calls this; it is not part of the hand-written API.
///
/// # Safety
/// `ptr` must point to `N` initialized elements, each valid for
/// [`FromC::from_c`]. The caller must not use what the elements own afterwards.
///
/// # Panics
/// If `ptr` is null.
#[doc(hidden)]
pub unsafe fn ffier_array_from_c<Tok, T: FromC<Tok>, const N: usize>(ptr: *const T::CRepr) -> [T; N]
where
    T::CRepr: Copy,
{
    const { assert!(!T::IS_HANDLE, "ffier: handles cannot be array elements") };
    assert!(!ptr.is_null(), "ffier: an array argument must not be null");
    // SAFETY: the caller guarantees `N` initialized elements at `ptr`, which is
    // aligned like any C array of `T::CRepr`; `[C; N]` is `N` consecutive `C`,
    // and `C: Copy` makes the read a plain copy.
    let raw: [T::CRepr; N] = unsafe { ptr.cast::<[T::CRepr; N]>().read() };
    // SAFETY: each element is valid for `from_c` (caller).
    raw.map(|repr| unsafe { T::from_c(repr) })
}

/// An owned path crosses as its encoded `OsStr` bytes in their own allocation.
impl<Tok> FfiType<Tok> for Box<Path> {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for Box<Path> {
    fn into_c(self) -> FfierBytes {
        let bytes = self.into_path_buf().into_os_string().into_encoded_bytes();
        leak_bytes(bytes.into_boxed_slice())
    }
}
/// The path must have been returned by this library: it is freed with this
/// library's allocator.
impl<Tok> FromC<Tok> for Box<Path> {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        let bytes = unsafe { reclaim_bytes(repr) }.into_vec();
        // SAFETY: the bytes are `into_encoded_bytes` output from this library,
        // so the same Rust version and target.
        let os = unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(bytes) };
        std::path::PathBuf::from(os).into_boxed_path()
    }
}

/// OS paths reuse the byte representation of the platform `OsStr`.
impl<Tok> FfiType<Tok> for &Path {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for &Path {
    fn into_c(self) -> FfierBytes {
        unsafe { FfierBytes::from_path(self) }
    }
}
impl<Tok> FromC<Tok> for &Path {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        unsafe { repr.as_path() }
    }
}

/// `None` encodes as `FfierBytes::EMPTY` (null data pointer).
impl<Tok> FfiType<Tok> for Option<&Path> {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for Option<&Path> {
    fn into_c(self) -> FfierBytes {
        match self {
            Some(p) => unsafe { FfierBytes::from_path(p) },
            None => FfierBytes::EMPTY,
        }
    }
}
impl<Tok> FromC<Tok> for Option<&Path> {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        if repr.data.is_null() {
            None
        } else {
            unsafe { Some(repr.as_path()) }
        }
    }
}

/// File descriptors cross as `int`; `None` is `-1`.
#[cfg(unix)]
mod fd {
    use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};

    use super::{FfiType, FromC, IntoC};

    impl<Tok> FfiType<Tok> for OwnedFd {
        type CRepr = RawFd;
    }
    impl<Tok> IntoC<Tok> for OwnedFd {
        fn into_c(self) -> RawFd {
            self.into_raw_fd()
        }
    }
    impl<Tok> FromC<Tok> for OwnedFd {
        unsafe fn from_c(fd: RawFd) -> Self {
            unsafe { OwnedFd::from_raw_fd(fd) }
        }
    }

    impl<Tok> FfiType<Tok> for Option<OwnedFd> {
        type CRepr = RawFd;
    }
    impl<Tok> IntoC<Tok> for Option<OwnedFd> {
        fn into_c(self) -> RawFd {
            self.map_or(-1, IntoRawFd::into_raw_fd)
        }
    }
    impl<Tok> FromC<Tok> for Option<OwnedFd> {
        unsafe fn from_c(fd: RawFd) -> Self {
            if fd < 0 {
                None
            } else {
                Some(unsafe { OwnedFd::from_raw_fd(fd) })
            }
        }
    }

    impl<Tok> FfiType<Tok> for BorrowedFd<'_> {
        type CRepr = RawFd;
    }
    impl<Tok> IntoC<Tok> for BorrowedFd<'_> {
        fn into_c(self) -> RawFd {
            self.as_raw_fd()
        }
    }
    impl<Tok> FromC<Tok> for BorrowedFd<'_> {
        unsafe fn from_c(fd: RawFd) -> Self {
            unsafe { BorrowedFd::borrow_raw(fd) }
        }
    }

    impl<Tok> FfiType<Tok> for Option<BorrowedFd<'_>> {
        type CRepr = RawFd;
    }
    impl<Tok> IntoC<Tok> for Option<BorrowedFd<'_>> {
        fn into_c(self) -> RawFd {
            self.map_or(-1, |fd| fd.as_raw_fd())
        }
    }
    impl<Tok> FromC<Tok> for Option<BorrowedFd<'_>> {
        unsafe fn from_c(fd: RawFd) -> Self {
            if fd < 0 {
                None
            } else {
                Some(unsafe { BorrowedFd::borrow_raw(fd) })
            }
        }
    }
}

/// Windows handles cross as `void *`; `None` is null.
#[cfg(windows)]
mod windows_handle {
    use std::os::windows::io::{
        AsRawHandle, BorrowedHandle, FromRawHandle, IntoRawHandle, OwnedHandle, RawHandle,
    };

    use super::{FfiType, FromC, IntoC};

    impl<Tok> FfiType<Tok> for OwnedHandle {
        type CRepr = RawHandle;
    }
    impl<Tok> IntoC<Tok> for OwnedHandle {
        fn into_c(self) -> RawHandle {
            self.into_raw_handle()
        }
    }
    impl<Tok> FromC<Tok> for OwnedHandle {
        unsafe fn from_c(handle: RawHandle) -> Self {
            unsafe { OwnedHandle::from_raw_handle(handle) }
        }
    }

    impl<Tok> FfiType<Tok> for Option<OwnedHandle> {
        type CRepr = RawHandle;
    }
    impl<Tok> IntoC<Tok> for Option<OwnedHandle> {
        fn into_c(self) -> RawHandle {
            self.map_or(core::ptr::null_mut(), IntoRawHandle::into_raw_handle)
        }
    }
    impl<Tok> FromC<Tok> for Option<OwnedHandle> {
        unsafe fn from_c(handle: RawHandle) -> Self {
            if handle.is_null() {
                None
            } else {
                Some(unsafe { OwnedHandle::from_raw_handle(handle) })
            }
        }
    }

    impl<Tok> FfiType<Tok> for BorrowedHandle<'_> {
        type CRepr = RawHandle;
    }
    impl<Tok> IntoC<Tok> for BorrowedHandle<'_> {
        fn into_c(self) -> RawHandle {
            self.as_raw_handle()
        }
    }
    impl<Tok> FromC<Tok> for BorrowedHandle<'_> {
        unsafe fn from_c(handle: RawHandle) -> Self {
            unsafe { BorrowedHandle::borrow_raw(handle) }
        }
    }

    impl<Tok> FfiType<Tok> for Option<BorrowedHandle<'_>> {
        type CRepr = RawHandle;
    }
    impl<Tok> IntoC<Tok> for Option<BorrowedHandle<'_>> {
        fn into_c(self) -> RawHandle {
            self.map_or(core::ptr::null_mut(), |handle| handle.as_raw_handle())
        }
    }
    impl<Tok> FromC<Tok> for Option<BorrowedHandle<'_>> {
        unsafe fn from_c(handle: RawHandle) -> Self {
            if handle.is_null() {
                None
            } else {
                Some(unsafe { BorrowedHandle::borrow_raw(handle) })
            }
        }
    }
}

#[cfg(test)]
mod bytes_tests {
    use super::*;

    struct Tok;

    #[test]
    fn owned_strings_and_paths_round_trip_through_one_allocation() {
        let text: Box<str> = "plane".into();
        let back: Box<str> =
            unsafe { <Box<str> as FromC<Tok>>::from_c(IntoC::<Tok>::into_c(text)) };
        assert_eq!(&*back, "plane");

        let path: Box<Path> = Path::new("/dev/dri/card0").into();
        let repr = IntoC::<Tok>::into_c(path);
        let back: Box<Path> = unsafe { <Box<Path> as FromC<Tok>>::from_c(repr) };
        assert_eq!(&*back, Path::new("/dev/dri/card0"));

        let empty: Box<str> = "".into();
        unsafe { ffier_free_bytes(IntoC::<Tok>::into_c(empty)) };
        unsafe { ffier_free_bytes(FfierBytes::EMPTY) };
    }

    /// C may pass `{NULL, 0}` (what `PREFIX_STR(NULL)` builds) for an empty
    /// string; it must not reach `from_raw_parts` with a null pointer.
    #[test]
    fn a_null_empty_string_is_empty() {
        let empty: &str = unsafe { <&str as FromC<Tok>>::from_c(FfierBytes::EMPTY) };
        assert_eq!(empty, "");
        let bytes: &[u8] = unsafe { <&[u8] as FromC<Tok>>::from_c(FfierBytes::EMPTY) };
        assert!(bytes.is_empty());
    }

    #[test]
    #[should_panic(expected = "must not be null")]
    fn null_bytes_with_a_length_are_rejected() {
        let bytes = FfierBytes {
            data: core::ptr::null(),
            len: 3,
        };
        let _ = unsafe { <&str as FromC<Tok>>::from_c(bytes) };
    }

    #[test]
    #[should_panic(expected = "must not be null")]
    fn null_mutable_bytes_with_a_length_are_rejected() {
        let bytes = FfierMutBytes {
            data: core::ptr::null_mut(),
            len: 3,
        };
        let _ = unsafe { <&mut [u8] as FromC<Tok>>::from_c(bytes) };
    }
}

#[cfg(test)]
mod array_tests {
    use super::*;

    struct Tok;

    /// A layout-identical newtype, as a macro-exported type would be.
    #[repr(transparent)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Meters(i32);

    impl FfiType<Tok> for Meters {
        type CRepr = i32;
    }
    unsafe impl FfiTransparent<Tok> for Meters {}

    #[test]
    fn borrowed_array_round_trips_through_the_pointer() {
        let values = [3i32, 4, 5, 6];
        let ptr = ffier_array_ptr::<Tok, i32, 4>(&values);
        let borrowed: &[i32; 4] = unsafe { ffier_array_ref::<Tok, i32, 4>(ptr) };
        assert_eq!(*borrowed, values);
    }

    #[test]
    fn mutable_borrow_writes_through() {
        let mut values = [1i32, 2];
        let ptr = ffier_array_ptr_mut::<Tok, i32, 2>(&mut values);
        let borrowed: &mut [i32; 2] = unsafe { ffier_array_ref_mut::<Tok, i32, 2>(ptr) };
        borrowed[0] = 9;
        assert_eq!(values, [9, 2]);
    }

    /// The layout-identical type crosses as its own bytes, and the reference
    /// comes back with the lifetime the caller asked for rather than `'static`.
    #[test]
    fn a_transparent_newtype_is_reinterpreted_not_converted() {
        let values = [Meters(7), Meters(8)];
        let ptr = ffier_array_ptr::<Tok, Meters, 2>(&values);
        let borrowed: &[Meters; 2] = unsafe { ffier_array_ref::<Tok, Meters, 2>(ptr) };
        assert_eq!(*borrowed, values);
    }

    /// Scalars and a declared newtype resolve the proof. (A handle has no impl,
    /// which the compile-fail fixtures check.)
    #[test]
    fn scalars_and_declared_newtypes_are_transparent() {
        ffier_assert_transparent::<Tok, i32>();
        ffier_assert_transparent::<Tok, Meters>();
        ffier_assert_transparent::<Tok, bool>();
    }

    #[test]
    #[should_panic(expected = "must not be null")]
    fn a_null_borrowed_array_is_rejected() {
        let _ = unsafe { ffier_array_ref::<Tok, i32, 2>(core::ptr::null()) };
    }

    /// An owned array converts each element, so an owning element moves: the
    /// fds come back as the same numbers, and `None` crosses as `-1`.
    #[cfg(unix)]
    #[test]
    fn owned_array_moves_each_element() {
        use std::os::fd::{AsRawFd, OwnedFd};

        let (read, write) = std::io::pipe().unwrap();
        let fds: [Option<OwnedFd>; 3] = [Some(read.into()), None, Some(write.into())];
        let raw_read = fds[0].as_ref().unwrap().as_raw_fd();
        let raw_write = fds[2].as_ref().unwrap().as_raw_fd();

        let c = ffier_array_into_c::<Tok, _, 3>(fds);
        assert_eq!(c, [raw_read, -1, raw_write]);

        let back: [Option<OwnedFd>; 3] = unsafe { ffier_array_from_c::<Tok, _, 3>(c.as_ptr()) };
        assert_eq!(back[0].as_ref().map(AsRawFd::as_raw_fd), Some(raw_read));
        assert!(back[1].is_none());
        assert_eq!(back[2].as_ref().map(AsRawFd::as_raw_fd), Some(raw_write));
    }

    #[test]
    #[should_panic(expected = "must not be null")]
    fn a_null_owned_array_is_rejected() {
        let _: [i32; 2] = unsafe { ffier_array_from_c::<Tok, _, 2>(core::ptr::null()) };
    }
}
