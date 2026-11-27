//! expected-error: ffier fixed-size arrays cannot be empty

#[ffier::export]
pub fn sum(values: [u32; 0]) -> u32 {
    values.iter().sum()
}

fn main() {}
