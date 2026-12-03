//! expected-error: ffier: `Factory for Board` sets `Instance` to `Plain`, which must be an exported type with an exported `impl Screen for Plain`

#[ffier::export]
pub trait Screen {
    #[ffier(index = 0)]
    fn draw(&mut self);
}

#[ffier::export]
pub trait Factory {
    type Instance: Screen;

    #[ffier(index = 0)]
    fn count(&self) -> u32;

    #[ffier(index = 1)]
    fn create(&mut self) -> Self::Instance;
}

pub struct Plain;

impl Screen for Plain {
    fn draw(&mut self) {}
}

pub struct Board;

#[ffier::export]
impl Board {
    pub fn new() -> Self {
        Board
    }
}

#[ffier::export]
impl Factory for Board {
    type Instance = Plain;

    fn count(&self) -> u32 {
        1
    }

    #[ffier(skip)]
    fn create(&mut self) -> Plain {
        Plain
    }
}

ffier::library_definition!(
    "ui",
    library_tag = 1,
    trait Screen = 1,
    trait Factory = 2,
    Board = 3,
    Factory for Board,
);
ffier::generate_bridge!(local = __ffier_ui_metadata, schema_output = "/dev/null");

fn main() {}
