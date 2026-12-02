//! Library-level helpers for freeing owned strings and paths.

use proc_macro2::TokenStream as TokenStream2;
use quote::{format_ident, quote};

/// Generate `{prefix}_str_free` and `{prefix}_path_free`, which take back an
/// owned string or path this library returned. Each library frees its own
/// allocations, so they carry the library prefix.
pub(super) fn generate_owned_free(prefix: &str) -> TokenStream2 {
    let str_free_fn = format_ident!("{prefix}_str_free");
    let path_free_fn = format_ident!("{prefix}_path_free");

    quote! {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn #str_free_fn(s: ffier::FfierBytes) {
            unsafe { ffier::ffier_free_bytes(s) }
        }

        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn #path_free_fn(p: ffier::FfierBytes) {
            unsafe { ffier::ffier_free_bytes(p) }
        }
    }
}
