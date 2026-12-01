//! expected-error: an exported impl cannot export a raw_handle method

#[ffier::export]
pub trait Probe {
    #[ffier(index = 0, raw_handle)]
    unsafe fn tag(handle: *const ffier::FfierHandle<Self>) -> u64
    where
        Self: Sized,
    {
        handle as u64
    }
}

pub struct Thing;

#[ffier::export]
impl Thing {}

#[ffier::export]
impl Probe for Thing {
    #[ffier(raw_handle)]
    unsafe fn tag(_handle: *const ffier::FfierHandle<Self>) -> u64 {
        7
    }
}

ffier::library_definition!("ui", library_tag = 1, Thing = 1, trait Probe = 2, Probe for Thing);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
