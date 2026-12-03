//! expected-error: ffier: associated type `Factory::Instance` supports one exported trait bound, plus Send, Sync and 'static

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen + Clone;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}
fn main() {}
