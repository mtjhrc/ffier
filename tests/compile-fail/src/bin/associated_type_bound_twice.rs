//! expected-error: ffier: `Instance` is bound twice; ffier does not support alternative bindings under #[cfg]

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

pub struct Panel;

#[ffier::export]
impl Screen for Panel {
    fn draw(&mut self) {}
}

pub struct Board;

#[ffier::export]
impl Factory for Board {
    #[cfg(unix)]
    type Instance = Panel;
    #[cfg(not(unix))]
    type Instance = Panel;

    fn create(&mut self) -> Panel {
        Panel
    }
}

fn main() {}
