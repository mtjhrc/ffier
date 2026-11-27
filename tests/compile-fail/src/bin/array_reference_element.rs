//! expected-error: a fixed-size array of references is not supported

#[ffier::export]
pub fn total_len(names: [&str; 2]) -> usize {
    names.iter().map(|name| name.len()).sum()
}

fn main() {}
