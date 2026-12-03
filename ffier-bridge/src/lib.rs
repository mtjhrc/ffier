//! Handle allocation and destruction.
//!
//! These functions own the memory side of handles: allocate one, consume it,
//! or drop it. They live in their own crate rather than in `ffier-rt` because
//! they decide which allocator is used, and a binding must allocate in the
//! same place it frees. `ffier-rt` keeps the layout, the metadata bits, and
//! the read-only accessors, so a crate that only needs to inspect or borrow a
//! handle does not pull in allocation. The `ffier` facade re-exports these, so
//! generated code keeps naming `ffier::`.
//!
//! Every function here assumes the caller is the library that allocates the
//! handle, or code running inside it. A caller on the other side of the FFI
//! boundary cannot know which allocator owns a handle and must go through the
//! generated C functions instead.

use core::ffi::c_void;

use ffier_rt::{
    FfiError, FfiHandle, FfiType, FfierBorrowedHandle, FfierHandle, FfierResult, FromC,
    METADATA_DROP_VALUE, METADATA_FFIER_ALLOCATED, METADATA_INDIRECT, ffier_result,
    ffier_result_code, ffier_result_type_tag,
};

/// Allocate a new owned handle on the heap and return a raw pointer.
///
/// Sets [`METADATA_FFIER_ALLOCATED`] and [`METADATA_DROP_VALUE`] —
/// [`ffier_handle_drop`] will run `T::drop` and deallocate. The returned
/// pointer must eventually be passed to [`ffier_handle_drop`] or
/// [`ffier_handle_consume`] to avoid leaking.
#[inline]
pub fn ffier_handle_new<T>(tag: u32, value: T) -> *mut c_void {
    debug_assert!(tag != 0, "type tag must be nonzero");
    let handle = Box::new(FfierHandle {
        type_tag: tag,
        metadata: METADATA_FFIER_ALLOCATED | METADATA_DROP_VALUE,
        value,
    });
    Box::into_raw(handle) as *mut c_void
}

/// Allocate an indirect handle: stores a raw pointer to the real `T` in
/// a 16-byte `FfierBorrowedHandle` (same header layout as `FfierHandle`).
///
/// The returned handle has a valid type_tag so it can be passed to methods
/// that type-check the handle. The value is NOT copied — the pointer is stored
/// directly. On destroy, the 16-byte handle is deallocated without touching
/// the pointed-to value.
///
/// # Safety
/// - `value` must point to a valid, aligned `T`.
/// - The caller must ensure the source `T` outlives all uses of this handle.
#[inline]
pub unsafe fn ffier_handle_new_borrowed<T>(tag: u32, value: *const T) -> *mut c_void {
    debug_assert!(tag != 0, "type tag must be nonzero");
    let handle = Box::new(FfierBorrowedHandle {
        type_tag: tag,
        metadata: METADATA_FFIER_ALLOCATED | METADATA_INDIRECT,
        ptr: value as *const c_void,
    });
    Box::into_raw(handle) as *mut c_void
}

/// Consume a handle: move the value out and free the allocation.
///
/// Only valid for inline handles that ffier allocated with `type_tag`, the
/// tag of `T`. Aborts in all builds when the handle is null, uninitialized,
/// of another type, indirect, or foreign: reading another type's value as
/// `T` is type confusion, an indirect value is owned elsewhere, and a foreign
/// handle may have been allocated anywhere, so freeing either through Rust's
/// allocator would be unsound. A panic would not do: where a C callback
/// returned the handle, it could unwind into library code that catches it,
/// leaving a handle that nothing can free.
///
/// # Safety
/// - `handle` must point to a valid, heap-allocated `FfierHandle<T>` created
///   by ffier (so [`METADATA_FFIER_ALLOCATED`] is set, [`METADATA_INDIRECT`]
///   is clear, and the allocation came from Rust's allocator).
/// - After this call the handle pointer is dangling.
#[inline]
pub unsafe fn ffier_handle_consume<T>(handle: *mut c_void, type_tag: u32) -> T {
    if handle.is_null() {
        abort_consume(format_args!("consuming null handle"));
    }
    let actual = unsafe { ffier_rt::handle_type_tag(handle) };
    if actual == 0 {
        abort_consume(format_args!("consuming uninitialized handle"));
    }
    if actual != type_tag {
        abort_consume(format_args!(
            "consuming a handle of type tag {actual:#x} as type tag {type_tag:#x}"
        ));
    }
    let meta = unsafe { ffier_rt::handle_metadata(handle) };
    if meta & METADATA_INDIRECT != 0 {
        abort_consume(format_args!(
            "cannot consume an indirect handle: its value is owned elsewhere"
        ));
    }
    if meta & METADATA_FFIER_ALLOCATED == 0 {
        abort_consume(format_args!(
            "cannot consume a foreign handle: only handles allocated by ffier \
             may be consumed, and freeing foreign memory through Rust's \
             allocator would be unsound"
        ));
    }
    let boxed = unsafe { Box::from_raw(handle as *mut FfierHandle<T>) };
    boxed.value
}

#[cold]
fn abort_consume(reason: core::fmt::Arguments<'_>) -> ! {
    // Best effort: `eprintln!` would panic when stderr fails.
    let _ = std::io::Write::write_fmt(&mut std::io::stderr(), format_args!("ffier: {reason}\n"));
    std::process::abort()
}

/// Drop a handle and free its allocation.
///
/// Requires [`METADATA_FFIER_ALLOCATED`]: only a handle ffier allocated may be
/// destroyed. A caller-owned handle panics, because freeing it here would be
/// unsound.
///
/// With the allocation bit set, [`METADATA_DROP_VALUE`] decides whether the
/// value's destructor runs:
///
/// - set: frees the `Box<FfierHandle<T>>`, dropping the inline value.
/// - clear: frees the 16-byte `Box<FfierBorrowedHandle>` and leaves the
///   pointee alone.
///
/// NOTE: an indirect handle that sets [`METADATA_DROP_VALUE`] would describe a
/// pointee ffier owns. No constructor produces it, so this function asserts
/// rather than freeing the handle and leaking the pointee. Supporting it means
/// dropping through the pointer before freeing the handle; the payload layout
/// alone does not decide destruction.
///
/// # Safety
/// - `handle` must point to a valid, Box-allocated `FfierHandle<T>` or
///   `FfierBorrowedHandle`, or be null (no-op).
#[inline]
pub unsafe fn ffier_handle_drop<T>(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    debug_assert!(
        unsafe { ffier_rt::handle_type_tag(handle) } != 0,
        "dropping uninitialized handle"
    );
    let meta = unsafe { ffier_rt::handle_metadata(handle) };
    assert!(
        meta & METADATA_FFIER_ALLOCATED != 0,
        "cannot destroy a handle ffier did not allocate — a caller-owned \
         handle must not be destroyed"
    );
    // Dropping an indirect handle while claiming its value must be dropped
    // would free the 16-byte handle and never reach the pointee. No producer
    // sets that pair yet, so treat it as a contract violation rather than
    // leaking silently. Supporting it means dropping the pointee through the
    // pointer before freeing the handle.
    assert!(
        meta & METADATA_INDIRECT == 0 || meta & METADATA_DROP_VALUE == 0,
        "cannot drop an indirect handle whose pointee ffier owns: dropping the \
         value behind the pointer is not implemented"
    );
    if meta & METADATA_DROP_VALUE != 0 {
        // The handle owns its value: run the destructor with the allocation.
        drop(unsafe { Box::from_raw(handle as *mut FfierHandle<T>) });
    } else {
        // Borrowed: dealloc the 16-byte handle and leave the pointee alone.
        drop(unsafe { Box::from_raw(handle as *mut FfierBorrowedHandle) });
    }
}

/// Lift the error a C callback reported: its result `r` (`None` when it
/// signals failure by returning a null handle) and the handle it stored in
/// `err_out`.
///
/// A payload-free error may come back as its code alone, with `err_out`
/// left null, as callers of library functions may also leave it null.
/// Otherwise `err` is consumed as `E`, which checks its type, and is
/// returned. Its code should match `r`; debug builds check it.
/// `callback` names the callback in panic messages.
///
/// # Panics
/// When `err` is null and `r` is not a payload-free code of `E`.
///
/// # Safety
/// `err` must be null or an owned handle allocated by this library.
pub unsafe fn ffier_callback_error<Tok, E>(
    callback: &str,
    r: Option<FfierResult>,
    err: *mut c_void,
) -> E
where
    E: FfiError + FfiHandle<Tok> + FromC<Tok> + FfiType<Tok, CRepr = *mut c_void>,
{
    let type_tag = <E as FfiHandle<Tok>>::TYPE_TAG;
    let name = <E as FfiHandle<Tok>>::C_HANDLE_NAME;
    if err.is_null() {
        let Some(r) = r else {
            panic!("callback `{callback}` failed without storing a {name} in err_out");
        };
        if ffier_result_type_tag(r) == type_tag
            && let Some(error) = E::from_code(ffier_result_code(r))
        {
            return error;
        }
        panic!(
            "callback `{callback}` returned {r:#x} without storing a {name} in err_out; \
             only a payload-free {name} code may leave it null"
        );
    }
    let error = unsafe { <E as FromC<Tok>>::from_c(err) };
    if let Some(r) = r {
        let stored = ffier_result(type_tag, error.code());
        debug_assert!(
            stored == r,
            "callback `{callback}` returned {r:#x} but stored an error for {stored:#x} in err_out"
        );
    }
    error
}

/// Debug-check that a C callback reporting success left `err_out` null.
pub fn ffier_callback_success(callback: &str, err: *mut c_void) {
    debug_assert!(
        err.is_null(),
        "callback `{callback}` returned success but stored an error in err_out"
    );
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Counts its drops, so freeing a shell that dropped its pointee shows up.
    struct Counted<'a>(&'a Cell<u32>);

    impl Drop for Counted<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn a_borrowed_shell_is_freed_without_dropping_its_pointee() {
        let drops = Cell::new(0);
        let value = Counted(&drops);
        unsafe {
            let shell = ffier_handle_new_borrowed(7, &value);
            ffier_handle_drop::<Counted>(shell);
        }
        assert_eq!(drops.get(), 0);
        drop(value);
        assert_eq!(drops.get(), 1);
    }
}
