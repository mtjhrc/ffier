//! Boxing a callback resolves the destructor its handle calls when dropped.
//! Otherwise a boxed callback dropped while a later argument's conversion
//! unwinds would look the destructor up during cleanup, panic again, and
//! abort. Its own test binary, since the load policy is set once per process.
#![cfg(all(unix, feature = "ffier-dynlookup", not(feature = "ffier-strong")))]

use ffier_test_lib_via_cdylib::{Fruit, Mixer, TestError, ffier};

struct Plain;

impl Fruit for Plain {
    fn value(&self) -> i32 {
        1
    }
    fn try_count(&self, input: i32) -> Result<i32, TestError> {
        Ok(input)
    }
    fn count_tags(&self, tags: &[&str]) -> i32 {
        tags.len() as i32
    }
}

struct PanicsWhenBoxed;

impl Fruit for PanicsWhenBoxed {
    fn value(&self) -> i32 {
        2
    }
    fn try_count(&self, input: i32) -> Result<i32, TestError> {
        Ok(input)
    }
    fn count_tags(&self, tags: &[&str]) -> i32 {
        tags.len() as i32
    }

    fn __into_callback_handle(self) -> ::ffier_rt::CallbackHandle<Box<Self>> {
        panic!("boxing failed")
    }
}

#[test]
fn an_unloaded_callback_destructor_panics_before_the_callback_is_boxed() {
    ffier::set_load_policy(ffier::LoadPolicy::Explicit).unwrap();
    // `ft_fruit_destroy` is left unloaded.
    ffier::require(&[
        ffier::Symbol::FtMixerNew,
        ffier::Symbol::FtMixerDestroy,
        ffier::Symbol::FtMixerBlendDynamic,
    ])
    .unwrap();
    let mut mixer = Mixer::new();
    let call = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        mixer.blend_dynamic(Plain, PanicsWhenBoxed)
    }));
    // The process is still alive: the unwind did not abort in cleanup.
    assert!(call.is_err());
}
