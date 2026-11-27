//! expected-error: #[ffier(foreign = ...)] does not apply to array parameters

pub mod other_lib {
    pub struct Foreign;
}

#[ffier::export]
pub fn count(
    #[ffier(foreign = ::other_lib, c_name = "OtherForeign")] values: [other_lib::Foreign; 2],
) -> usize {
    values.len()
}

fn main() {}
