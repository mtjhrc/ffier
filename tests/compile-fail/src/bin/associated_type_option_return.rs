//! expected-error: ffier: `create` must return an associated type as `Self::X` or `Result<Self::X, E>`

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn create(&mut self) -> Option<Self::Instance>;
}
fn main() {}
