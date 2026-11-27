//! expected-error: handles cannot be array elements

pub struct Gadget;

#[ffier::export]
impl Gadget {
    pub fn new() -> Self {
        Gadget
    }
}

#[ffier::export]
pub fn count_gadgets(gadgets: [Gadget; 2]) -> usize {
    gadgets.len()
}

ffier::library_definition!("ui", library_tag = 1, Gadget = 1, fn count_gadgets);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
