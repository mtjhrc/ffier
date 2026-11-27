//! expected-error: ffier fixed-size arrays need a literal integer length

const PLANES: usize = 4;

#[ffier::export]
pub fn sum(values: [u32; PLANES]) -> u32 {
    values.iter().sum()
}

fn main() {}
