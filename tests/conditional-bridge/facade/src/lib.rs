//! Forward Widget's metadata and helpers through a crate with no registration.

#[ffier::reexport]
pub use conditional_provider::Mode;
#[ffier::reexport]
pub use conditional_provider::Widget;

#[ffier::export(cfg = "feature = \"a_feature\"")]
pub trait Backend {
    #[ffier(index = 0)]
    fn get(&self) -> u32;
}
