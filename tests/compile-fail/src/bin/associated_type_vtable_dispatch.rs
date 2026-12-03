//! expected-error: ffier: param `factory` needs vtable dispatch, but trait `Factory` has associated types; use `#[ffier(dispatch = concrete)]`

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

#[ffier::export]
pub fn run(#[ffier(dispatch = vtable)] mut factory: impl Factory) {
    factory.create().draw();
}

ffier::library_definition!("ui", library_tag = 1, trait Screen = 1, trait Factory = 2, fn run);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
