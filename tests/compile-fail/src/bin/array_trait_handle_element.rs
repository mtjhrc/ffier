//! expected-error: handles cannot be array elements

pub struct Gadget;

#[ffier::export]
impl Gadget {
    pub fn new() -> Self {
        Gadget
    }
}

#[ffier::export]
pub trait Sink {
    #[ffier(index = 0)]
    fn take(&mut self, gadgets: [Gadget; 2]) -> u32;
}

ffier::library_definition!("ui", library_tag = 1, Gadget = 1, trait Sink = 2);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
