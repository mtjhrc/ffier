//! expected-error: exported string constants cannot contain NUL bytes

#[ffier::export]
pub const TEXT: &str = "a\0b";

ffier::library_definition!("cf", library_tag = 1, const TEXT);
ffier::generate_bridge!(local = __ffier_cf_metadata, schema_output = "/dev/null");

fn main() {}
