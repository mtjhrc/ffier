//! expected-error: mismatched types

pub struct Gadget;
pub struct OtherGadget;

#[ffier::export]
impl Gadget {}

#[ffier::export]
impl OtherGadget {}

mod aliases {
    pub type Gadget = super::OtherGadget;
}

#[ffier::export]
pub fn read_gadget(_gadget: &aliases::Gadget) {}

ffier::library_definition!("ui", library_tag = 1, Gadget = 1, OtherGadget = 2, fn read_gadget);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
