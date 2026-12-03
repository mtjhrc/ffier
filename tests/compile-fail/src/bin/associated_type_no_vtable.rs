//! expected-error: ffier: associated types need a vtable trait; remove no_vtable

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export(no_vtable)]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}
fn main() {}
