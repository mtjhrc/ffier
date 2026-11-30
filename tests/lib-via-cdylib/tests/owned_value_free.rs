//! `require` loads the free function an owned string calls when dropped, so
//! dropping one never looks a symbol up and cannot leak it. Its own test
//! binary, since the load policy is set once per process.
#![cfg(all(unix, feature = "ffier-dynlookup", not(feature = "ffier-strong")))]

use ffier_test_lib_via_cdylib::{ffi, str_owned};

#[test]
fn owned_values_drop_without_naming_their_free_functions() {
    ffi::set_load_policy(ffi::LoadPolicy::Explicit).unwrap();
    // `ft_str_free` is not named.
    ffi::require(&[ffi::Symbol::FtStrOwned]).unwrap();
    drop(str_owned("plane"));
}
