//! expected-error: cannot cross the ffier ABI as a plain value

pub struct Gadget;

#[ffier::export]
impl Gadget {
    pub fn get(&self) -> i32 {
        0
    }

    pub fn sum_others(&self, others: &[Gadget]) -> i32 {
        others.len() as i32
    }
}

ffier::library_definition!("hsv", library_tag = 1, Gadget = 1);
ffier::generate_bridge!(local = __ffier_hsv_metadata, schema_output = "/dev/null");

fn main() {}
