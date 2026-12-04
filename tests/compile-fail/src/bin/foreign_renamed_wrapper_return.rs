//! expected-error: mismatched types
//! features: receiver-escapes

use ffier_test_foreign_lib_via_cdylib::ForeignItem as ForeignConfig;

#[ffier::export]
#[ffier(foreign_return = ::ffier_test_foreign_lib_via_cdylib, c_name = "FlForeignItem")]
pub fn make_item() -> ForeignConfig {
    ForeignConfig::new("item", 0)
}

ffier::library_definition!("ui", library_tag = 3, fn make_item);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
