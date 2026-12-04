//! expected-error: mismatched types

pub struct Gadget;

#[ffier::export]
impl Gadget {}

mod aliases {
    pub type Gadget = Box<str>;
}

#[ffier::export]
pub fn gadget() -> aliases::Gadget {
    "gadget".into()
}

ffier::library_definition!("ui", library_tag = 1, Gadget = 1, fn gadget);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
