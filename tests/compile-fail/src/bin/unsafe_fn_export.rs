//! expected-error: ffier cannot export `unsafe fn read`

#[ffier::export]
pub unsafe fn read(pointer: *const core::ffi::c_void) -> u32 {
    unsafe { *(pointer as *const u32) }
}

fn main() {}
