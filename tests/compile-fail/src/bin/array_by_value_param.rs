//! expected-error: a fixed-size array must be borrowed

#[ffier::export]
pub fn sum(values: [i32; 2]) -> i32 {
    values[0] + values[1]
}

ffier::library_definition!("abv", library_tag = 1, fn sum);
ffier::generate_bridge!(local = __ffier_abv_metadata, schema_output = "/dev/null");

fn main() {}
