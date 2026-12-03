//! expected-error: ffier: associated type `Factory::Instance` is declared twice; ffier does not support alternative declarations under #[cfg]

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    #[cfg(unix)]
    type Instance: Screen;
    #[cfg(not(unix))]
    type Instance: Screen + 'static;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}

fn main() {}
