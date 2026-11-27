//! expected-error: a fixed-size array cannot be returned

#[ffier::export]
pub fn make() -> [i32; 2] {
    [1, 2]
}

ffier::library_definition!("art", library_tag = 1, fn make);
ffier::generate_bridge!(local = __ffier_art_metadata, schema_output = "/dev/null");

fn main() {}
