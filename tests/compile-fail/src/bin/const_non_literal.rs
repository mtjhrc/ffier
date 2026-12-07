//! expected-error: exported constants must be initialized with a literal of the declared type

#[ffier::export]
pub const SUM: u32 = 1 + 2;

ffier::library_definition!("cf", library_tag = 1, const SUM);
ffier::generate_bridge!(local = __ffier_cf_metadata, schema_output = "/dev/null");

fn main() {}
