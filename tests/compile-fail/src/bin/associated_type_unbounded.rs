//! expected-error: ffier: associated type `Factory::Instance` needs an exported trait bound

#[ffier::export]
pub trait Factory {
    type Instance;

    #[ffier(index = 0)]
    fn create(&mut self) -> Self::Instance;
}
fn main() {}
