//! expected-error: ffier: `create` returns an associated type, so it cannot have a default body

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance {
        unimplemented!()
    }
}
fn main() {}
