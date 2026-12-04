//! expected-error: ffier: `Factory::Instance` must be bounded by `Screen + 'static`, because `Screen` has an associated type bounded by `'static`

#[ffier::export]
pub trait Leaf {
    #[ffier(index = 0)]
    fn touch(&mut self);
}

#[ffier::export]
pub trait Screen {
    type Layer: Leaf + 'static;

    #[ffier(index = 0)]
    fn layer(&mut self) -> Self::Layer;
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}

ffier::library_definition!("ui", library_tag = 1, trait Leaf = 2, trait Screen = 3, trait Factory = 4);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
