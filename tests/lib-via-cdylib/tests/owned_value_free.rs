//! `require` loads the free functions an owned string or path calls when
//! dropped, so dropping one never looks a symbol up and cannot leak it. Its
//! own test binary, since the load policy is set once per process.
#![cfg(all(unix, feature = "ffier-dynlookup", not(feature = "ffier-strong")))]

use ffier_test_lib_via_cdylib::{ffier, path_owned, str_owned};

#[test]
fn owned_values_drop_without_naming_their_free_functions() {
    ffier::set_load_policy(ffier::LoadPolicy::Explicit).unwrap();
    // Neither `ft_str_free` nor `ft_path_free` is named.
    ffier::require(&[ffier::Symbol::FtStrOwned, ffier::Symbol::FtPathOwned]).unwrap();
    drop(str_owned("plane"));
    drop(path_owned("/dev/dri/card0"));
}
