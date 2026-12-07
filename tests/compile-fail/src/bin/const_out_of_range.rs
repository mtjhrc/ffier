//! expected-error: does not fit in `u8`

#[ffier::export]
pub const BIG: u8 = 300;

ffier::library_definition!("cf", library_tag = 1, const BIG);
ffier::generate_bridge!(local = __ffier_cf_metadata, schema_output = "/dev/null");

fn main() {}
