//! expected-error: argument requires that borrow lasts for `'static`
//! features: receiver-escapes

use ffier_test_foreign_lib_via_cdylib::ForeignItem;

/// Keeps the borrow of the foreign wrapper the bridge builds for the call.
pub struct Retained<'a>(#[allow(dead_code)] &'a mut ForeignItem);

#[ffier::export(invariant('a))]
impl<'a> Retained<'a> {}

/// The returned handle would point at the bridge's stack once the call ends.
#[ffier::export]
pub fn retain<'a>(
    #[ffier(foreign = ::ffier_test_foreign_lib_via_cdylib, c_name = "FlForeignItem")]
    item: &'a mut ForeignItem,
) -> Retained<'a> {
    Retained(item)
}

ffier::library_definition!("ui", library_tag = 3, Retained = 1, fn retain);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
