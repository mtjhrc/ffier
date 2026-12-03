// Compile unchanged against native Rust and generated strong/weak bindings.
//
// Exercises an exported trait with an associated type: a factory whose
// `Instance` implements another exported trait. A library factory, a Rust
// factory and a Rust factory of library instances all run on the
// compositor's worker thread through concrete dispatch.
//
// The harness including this file must define `fn init()` and expose the
// library surface as `api`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use api::{Screen, ScreenFactory};

/// A Rust screen that doubles what it draws.
struct Doubler {
    drops: Arc<AtomicUsize>,
}

impl Screen for Doubler {
    fn draw(&mut self, value: i32) -> i32 {
        value * 2
    }
}

impl Drop for Doubler {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

/// A Rust factory of Rust screens.
struct DoublerFactory {
    count: u32,
    drops: Arc<AtomicUsize>,
}

impl ScreenFactory for DoublerFactory {
    type Instance = Doubler;

    fn screen_count(&self) -> u32 {
        self.count
    }

    fn create(&mut self, index: u32) -> Result<Doubler, api::TestError> {
        if index >= self.count {
            return Err(api::TestError::InvalidInput());
        }
        Ok(self.primary())
    }

    fn primary(&mut self) -> Doubler {
        Doubler {
            drops: self.drops.clone(),
        }
    }
}

/// A Rust factory of library screens.
struct PanelFactory {
    scale: i32,
}

impl ScreenFactory for PanelFactory {
    type Instance = api::Panel;

    fn screen_count(&self) -> u32 {
        1
    }

    fn create(&mut self, _index: u32) -> Result<api::Panel, api::TestError> {
        Ok(api::Panel::new(self.scale))
    }

    fn primary(&mut self) -> api::Panel {
        api::Panel::new(1)
    }
}

#[test]
fn library_factory_makes_library_screens() {
    init();
    let mut board = api::Board::new(2, 3);
    assert_eq!(board.screen_count(), 2);
    assert_eq!(board.primary().draw(5), 15);
    assert_eq!(board.create(1).unwrap().draw(5), 20);
    assert!(matches!(board.create(2), Err(api::TestError::InvalidInput())));
}

#[test]
fn factory_can_be_its_own_instance() {
    init();
    let total = api::Compositor::new()
        .render(api::Mirror::new(4), 1)
        .unwrap();
    assert_eq!(total, 5);
}

#[test]
fn library_factory_renders_through_concrete_dispatch() {
    init();
    let mut compositor = api::Compositor::new();
    // primary 5 * 3, then screens 5 * 3 and 5 * 4.
    assert_eq!(compositor.render(api::Board::new(2, 3), 5).unwrap(), 50);
    assert_eq!(compositor.renders(), 1);
}

#[test]
fn factory_beside_a_vtable_param_gets_concrete_dispatch() {
    init();
    let drops = Arc::new(AtomicUsize::new(0));
    let screen = Doubler {
        drops: drops.clone(),
    };
    let total = api::Compositor::new().draw_mixed(screen, api::Panel::new(3), api::Board::new(1, 5));
    assert_eq!(total, 2 + 6 + 15);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn rust_factory_returns_rust_screens() {
    init();
    let drops = Arc::new(AtomicUsize::new(0));
    let factory = DoublerFactory {
        count: 2,
        drops: drops.clone(),
    };
    let mut compositor = api::Compositor::new();
    assert_eq!(compositor.render(factory, 5).unwrap(), 30);
    assert_eq!(drops.load(Ordering::SeqCst), 3);
}

#[test]
fn rust_factory_error_reaches_the_library() {
    init();
    let factory = DoublerFactory {
        count: 1,
        drops: Arc::new(AtomicUsize::new(0)),
    };
    let result = api::Compositor::new().create_past_end(factory);
    assert!(matches!(result, Err(api::TestError::InvalidInput())));
}

#[test]
fn rust_factory_returns_library_screens() {
    init();
    let mut compositor = api::Compositor::new();
    // primary 5 * 1, then one screen 5 * 4.
    assert_eq!(
        compositor.render(PanelFactory { scale: 4 }, 5).unwrap(),
        25
    );
}
