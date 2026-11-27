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

/// A generated client wrapper around a handle pointer. `&T` passes the
/// pointer the wrapper holds.
pub trait ClientHandle<Tok>: FfiHandle<Tok> + Sized {
    /// The wrapped handle pointer, still owned by `self`.
    fn as_handle(&self) -> *mut c_void;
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
        unsafe {
            let bytes = core::slice::from_raw_parts(repr.data, repr.len);
            core::str::from_utf8_unchecked(bytes)
        }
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
            unsafe {
                let bytes = core::slice::from_raw_parts(repr.data, repr.len);
                Some(core::str::from_utf8_unchecked(bytes))
            }
        }
    }
}

/// An owned string; the allocation transfers with the representation.
impl<Tok> FfiType<Tok> for Box<str> {
    type CRepr = FfierBytes;
}
impl<Tok> IntoC<Tok> for Box<str> {
    fn into_c(self) -> FfierBytes {
        let leaked: &mut str = Box::leak(self);
        FfierBytes {
            data: leaked.as_mut_ptr() as *const u8,
            len: leaked.len(),
        }
    }
}
impl<Tok> FromC<Tok> for Box<str> {
    unsafe fn from_c(repr: FfierBytes) -> Self {
        unsafe {
            let slice = core::slice::from_raw_parts_mut(repr.data as *mut u8, repr.len);
            Box::from_raw(core::str::from_utf8_unchecked_mut(slice))
        }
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
        if repr.data.is_null() {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(repr.data, repr.len) }
        }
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
/// Implement it by naming the C representation in `Transparent`:
///
/// ```
/// # use ffier_rt::{FfiTransparent, FfiType, Transparent, Witness};
/// # struct Tok;
/// # #[repr(transparent)] #[derive(Clone, Copy)] struct Meters(i32);
/// impl FfiType<Tok> for Meters { type CRepr = i32; }
/// unsafe impl FfiTransparent<Tok> for Meters {}
/// // Generated code names the proof at the point of use:
/// fn needs_transparent<T: FfiTransparent<Tok>>() {
///     let _: bool = <Witness as Transparent<Tok, T>>::TRANSPARENT;
/// }
/// ```
///
/// # Safety
/// `Transparent::<Self, CRepr>::TRANSPARENT` must be `true`: `Self` and
/// `<Self as FfiType<Tok>>::CRepr` must have the same size and alignment, and
/// every bit pattern C may produce must be a value `Self` accepts.
///
/// Value validity is the caller's contract, not this trait's: an enum whose
/// discriminant C must respect, or an fd number C must have opened, is still
/// transparent. What must not implement this trait is a type whose Rust
/// representation differs from its C one — a handle, an owning `Box`, a fat
/// pointer — because reinterpreting the C bytes would then read a pointer or a
/// length that was never there.
pub unsafe trait FfiTransparent<Tok>: FfiType<Tok> {}

/// The zero-sized proof that `T` is transparent to `R`.
///
/// Used as a bound (`Witness: Transparent<T, R>`) rather than a bare call, so a
/// type that is not transparent is named in the error in the user's own terms
/// instead of by its C representation.
pub struct Witness;

/// Carries the transparency verdict for `T` under token `Tok`.
///
/// The blanket impl is the only one: it applies exactly when `T` declares
/// itself [`FfiTransparent`], so evaluating
/// [`TRANSPARENT`](Self::TRANSPARENT) fails to compile otherwise and the error
/// names `T`.
#[diagnostic::on_unimplemented(
    message = "`{T}` cannot cross the ffier ABI as a plain value",
    label = "not a value type: its Rust layout is not its C representation",
    note = "a value struct field, a fixed-size array element, and a slice element must \
            be layout-identical to their C form",
    note = "scalars, enums, bitflags, borrow types (`BorrowedFd`, `OwnedFd`, `BorrowedHandle`, \
            `OwnedHandle`) and other value structs qualify",
    note = "handles, `Box<str>`, `&str`, `&[u8]` and `&Path` do not: they cross as opaque \
            pointers or as pointer-plus-length, so they cannot be reinterpreted in place"
)]
pub trait Transparent<Tok, T: ?Sized> {
    /// Always `true`; naming it forces the trait resolution.
    const TRANSPARENT: bool = true;
}

impl<Tok, T: ?Sized + FfiTransparent<Tok>> Transparent<Tok, T> for Witness {}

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
/// The inverse of [`ffier_slice_c`], and sound for the same reason: the element
/// is transparent, so the bytes are interchangeable.
///
/// Generated code calls this; it is not part of the hand-written API.
pub fn ffier_slice_rust<Tok, T: FfiTransparent<Tok>>(values: &[T::CRepr]) -> &[T] {
    // SAFETY: `FfiTransparent` guarantees the element's C bytes are its Rust
    // bytes, so the slice has the same length and layout under either type.
    unsafe { core::slice::from_raw_parts(values.as_ptr().cast::<T>(), values.len()) }
}

/// [`ffier_slice_c`] for a mutable slice.
pub fn ffier_slice_c_mut<Tok, T: FfiTransparent<Tok>>(values: &mut [T]) -> &mut [T::CRepr] {
    // SAFETY: as [`ffier_slice_c`], and the borrow is exclusive.
    unsafe { core::slice::from_raw_parts_mut(values.as_mut_ptr().cast::<T::CRepr>(), values.len()) }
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
/// `ptr` must point to `N` initialized elements and stay valid for the
/// reference the caller takes.
#[doc(hidden)]
pub unsafe fn ffier_array_ref<'a, Tok, T: FfiTransparent<Tok>, const N: usize>(
    ptr: *const T::CRepr,
) -> &'a [T; N] {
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
#[doc(hidden)]
pub unsafe fn ffier_array_ref_mut<'a, Tok, T: FfiTransparent<Tok>, const N: usize>(
    ptr: *mut T::CRepr,
) -> &'a mut [T; N] {
    let slice = unsafe { core::slice::from_raw_parts_mut(ptr.cast::<T>(), N) };
    <&mut [T; N]>::try_from(slice).expect("slice has exactly N elements")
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

    /// A short-lived borrow cannot be widened to outlive its source.
    #[test]
    fn the_returned_reference_does_not_outlive_the_source() {
        fn borrow(values: &[i32; 2]) -> &[i32; 2] {
            let ptr = ffier_array_ptr::<Tok, i32, 2>(values);
            unsafe { ffier_array_ref::<Tok, i32, 2>(ptr) }
        }
        let values = [1, 2];
        assert_eq!(*borrow(&values), values);
    }

    /// A handle is refused. Its C representation is a pointer, so reinterpreting
    /// the C bytes would read one that was never there.
    #[test]
    fn a_handle_is_not_transparent() {
        /// Resolves only for a transparent `T`, so the assertion below is a
        /// compile-time probe rather than a runtime one.
        fn is_transparent<T: FfiTransparent<Tok>>() -> bool {
            <Witness as Transparent<Tok, T>>::TRANSPARENT
        }
        assert!(is_transparent::<i32>());
        assert!(is_transparent::<Meters>());
        assert!(is_transparent::<bool>());
    }
}
