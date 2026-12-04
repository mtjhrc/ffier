//! expected-error: a bitflags type must have the layout of its integer

#[allow(non_camel_case_types)]
type u16 = u64;

ffier::export_bitflags! {
    bitflags::bitflags! {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct Flags: u16 {
            const A = 1;
        }
    }
}

#[ffier::export]
pub fn flags() -> Flags {
    Flags::A
}

ffier::library_definition!("ui", library_tag = 1, bitflags Flags, fn flags);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
