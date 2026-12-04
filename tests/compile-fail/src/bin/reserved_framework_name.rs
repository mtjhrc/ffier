//! expected-error: `FfierObject` is a reserved ffier name

mod aliases {
    pub type FfierObject = Box<str>;
}

#[ffier::export]
pub fn take(_object: aliases::FfierObject) {}

ffier::library_definition!("ui", library_tag = 1, fn take);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
