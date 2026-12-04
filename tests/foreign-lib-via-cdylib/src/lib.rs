// FIXME(generator-dead-code): generator emits error_payload unconditionally
// even when unused. Remove once the generator is fixed.
#![allow(dead_code)]

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
include!("../../load_dll.rs");

#[cfg(test)]
mod tests {
    use super::ForeignError;

    #[test]
    fn fieldless_display_uses_variant_name_when_static_message_is_omitted() {
        assert_eq!(ForeignError::Invalid().to_string(), "Invalid");
    }

    #[test]
    #[should_panic(expected = "unknown ForeignError error code 999")]
    fn unknown_error_code_panics_without_opt_in() {
        let tag = ::ffier_rt::compose_tag(2, 1);
        unsafe {
            ForeignError::from_ffi(::ffier_rt::ffier_result(tag, 999), core::ptr::null_mut());
        }
    }
}

/// Explicit initialization for the shared client test harnesses.
pub fn init_for_tests() {
    #[cfg(all(windows, not(feature = "ffier-strong")))]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| unsafe {
            ffier::set_library_handle(Some(load_test_dll("ffier_test_foreign_lib"))).unwrap();
        });
    }
}
