//! expected-error: exported trait method `finish` cannot take `self` by value

#[ffier::export(no_vtable)]
pub trait Job {
    #[ffier(index = 0)]
    fn finish(self) -> u32;
}

fn main() {}
