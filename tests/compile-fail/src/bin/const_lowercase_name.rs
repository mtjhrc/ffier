//! expected-error: exported constant names must be UPPER_SNAKE_CASE

#[ffier::export]
pub const status: i32 = 1;

ffier::library_definition!("cf", library_tag = 1, const status);
ffier::generate_bridge!(local = __ffier_cf_metadata, schema_output = "/dev/null");

fn main() {}
