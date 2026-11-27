//! expected-error: cannot cross the ffier ABI as a plain value

// A `Copy` handle: size and alignment both match its C representation, which is
// a pointer, so only the `FfiTransparent` contract can refuse it.
#[derive(Clone, Copy)]
pub struct Gadget(*const ());

#[ffier::export]
impl Gadget {
    pub fn get(&self) -> i32 {
        0
    }
}

#[ffier::export]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Packet {
    pub kind: Gadget,
}

ffier::library_definition!("ui", library_tag = 1, Gadget = 1, value Packet);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
