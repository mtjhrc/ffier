//! expected-error: ffier: generic associated type `Factory::Instance` is unsupported

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance<'a>: Screen;

    #[ffier(index = 0)]
    fn count(&self) -> u32;
}
fn main() {}
