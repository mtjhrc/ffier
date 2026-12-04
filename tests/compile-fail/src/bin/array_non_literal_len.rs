//! expected-error: ffier fixed-size arrays need a literal integer length

const LEN: usize = 4;

#[ffier::export]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bundle {
    pub values: [u32; LEN],
}

ffier::library_definition!("anl", library_tag = 1, value Bundle);
ffier::generate_bridge!(local = __ffier_anl_metadata, schema_output = "/dev/null");

fn main() {}
