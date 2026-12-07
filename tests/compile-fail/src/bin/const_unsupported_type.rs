//! expected-error: exported constants must have type

#[ffier::export]
pub const NAME: String = String::new();

ffier::library_definition!("cf", library_tag = 1, const NAME);
ffier::generate_bridge!(local = __ffier_cf_metadata, schema_output = "/dev/null");

fn main() {}
