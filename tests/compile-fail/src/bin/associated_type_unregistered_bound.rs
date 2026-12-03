//! expected-error: ffier: `Factory::Instance` is bound by `Screen`, which must be an exported trait with a vtable registered as `trait Screen` in library_definition!

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}

ffier::library_definition!("ui", library_tag = 1, trait Factory = 2);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
