//! expected-error: ffier: `impl Inventory for Board` binds associated types, so `Inventory` must be exported with #[ffier::export] and registered in library_definition!

pub trait Inventory {
    type Count;

    fn total(&self) -> Self::Count;
}

pub struct Board;

#[ffier::export]
impl Board {
    pub fn new() -> Self {
        Board
    }
}

#[ffier::export]
impl Inventory for Board {
    type Count = u32;

    fn total(&self) -> u32 {
        1
    }
}

ffier::library_definition!("ui", library_tag = 1, Board = 2, Inventory for Board);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
