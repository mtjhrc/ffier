//! A wrapper resolves its symbol before it gives up ownership of anything, so
//! a symbol that is not loaded panics while the caller still owns every
//! argument. Its own test binary, since the load policy is set once per process.
#![cfg(all(unix, feature = "ffier-dynlookup", not(feature = "ffier-strong")))]

use std::io::Write;
use std::os::fd::OwnedFd;

use ffier_test_lib_via_cdylib::{Widget, ffier};

#[test]
fn an_unloaded_symbol_leaves_owned_arguments_with_the_caller() {
    ffier::set_load_policy(ffier::LoadPolicy::Explicit).unwrap();
    ffier::require(&[ffier::Symbol::FtWidgetNew, ffier::Symbol::FtWidgetDestroy]).unwrap();
    let widget = Widget::new();

    let (reader, mut writer) = std::io::pipe().unwrap();
    let fd: OwnedFd = reader.into();
    // `ft_widget_count_planes` was never required, so the call panics.
    let call = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = widget.count_planes([Some(fd), None, None, None]);
    }));
    assert!(call.is_err());

    // The fd was dropped by the unwinding caller, not leaked into the call:
    // its read end is closed.
    let error = writer.write(b"x").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
}
