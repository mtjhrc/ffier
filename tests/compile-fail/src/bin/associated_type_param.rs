//! expected-error: ffier: `recycle` takes an associated type, which is unsupported

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn recycle(&mut self, screen: Self::Instance);
}
fn main() {}
