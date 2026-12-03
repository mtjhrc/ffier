//! Exported traits with associated types.
//!
//! Fixture API for tests/associated_types_client.rs: a factory trait whose
//! instances implement another exported trait, native implementations of
//! both, and a compositor that runs a factory on a worker thread through
//! concrete dispatch.

use crate::TestError;

/// Draws a value. Not Send: an instance stays on the thread that made it.
#[cfg_attr(feature = "ffi", ffier::export)]
pub trait Screen {
    #[cfg_attr(feature = "ffi", ffier(index = 0))]
    fn draw(&mut self, value: i32) -> i32;
}

/// Makes screens. Send, so a compositor can move it to a worker thread.
#[cfg_attr(feature = "ffi", ffier::export)]
pub trait ScreenFactory: Send {
    type Instance: Screen;

    #[cfg_attr(feature = "ffi", ffier(index = 0))]
    fn screen_count(&self) -> u32;

    #[cfg_attr(feature = "ffi", ffier(index = 1))]
    fn create(&mut self, index: u32) -> Result<Self::Instance, TestError>;

    #[cfg_attr(feature = "ffi", ffier(index = 2))]
    fn primary(&mut self) -> Self::Instance;
}

/// A native screen that scales what it draws.
pub struct Panel {
    scale: i32,
}

#[cfg_attr(feature = "ffi", ffier::export)]
impl Panel {
    pub fn new(scale: i32) -> Self {
        Self { scale }
    }
}

#[cfg_attr(feature = "ffi", ffier::export)]
impl Screen for Panel {
    fn draw(&mut self, value: i32) -> i32 {
        value * self.scale
    }
}

/// A native factory of panels; panel `index` scales by `scale + index`.
pub struct Board {
    count: u32,
    scale: i32,
}

#[cfg_attr(feature = "ffi", ffier::export(send))]
impl Board {
    pub fn new(count: u32, scale: i32) -> Self {
        Self { count, scale }
    }
}

#[cfg_attr(feature = "ffi", ffier::export)]
impl ScreenFactory for Board {
    type Instance = Panel;

    fn screen_count(&self) -> u32 {
        self.count
    }

    fn create(&mut self, index: u32) -> Result<Self::Instance, TestError> {
        if index >= self.count {
            return Err(TestError::InvalidInput());
        }
        Ok(Panel::new(self.scale + index as i32))
    }

    fn primary(&mut self) -> Self::Instance {
        Panel::new(self.scale)
    }
}

/// Draws through every screen a factory makes.
pub struct Compositor {
    renders: u32,
}

#[cfg_attr(feature = "ffi", ffier::export)]
impl Compositor {
    pub fn new() -> Self {
        Self { renders: 0 }
    }

    pub fn renders(&self) -> u32 {
        self.renders
    }

    /// On a worker thread, draw `value` on each of the factory's screens and
    /// on its primary screen, and return the sum.
    pub fn render(
        &mut self,
        factory: impl ScreenFactory + 'static,
        value: i32,
    ) -> Result<i32, TestError> {
        self.renders += 1;
        std::thread::spawn(move || {
            let mut factory = factory;
            let mut total = factory.primary().draw(value);
            for index in 0..factory.screen_count() {
                total += factory.create(index)?.draw(value);
            }
            Ok(total)
        })
        .join()
        .expect("compositor worker panicked")
    }

    /// Ask the factory for a screen past its last one.
    pub fn create_past_end(
        &mut self,
        mut factory: impl ScreenFactory + 'static,
    ) -> Result<i32, TestError> {
        let index = factory.screen_count();
        Ok(factory.create(index)?.draw(1))
    }
}

impl Default for Compositor {
    fn default() -> Self {
        Self::new()
    }
}
