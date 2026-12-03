//! expected-error: ffier: associated type `Factory::Instance` cannot add Send or Sync; declare Send/Sync on the bound trait

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen + Send;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}
fn main() {}
