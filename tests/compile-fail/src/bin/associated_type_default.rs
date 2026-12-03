//! expected-error: ffier: associated type `Factory::Instance` cannot have a default

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

pub struct Panel;

#[ffier::export]
pub trait Factory {
    type Instance: Screen = Panel;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}
fn main() {}
