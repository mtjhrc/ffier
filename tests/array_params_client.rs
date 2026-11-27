// Fixed-size array parameters. Compile unchanged against native, strong, and
// weak clients.

#[test]
fn array_of_scalars_is_passed_by_value() {
    init();
    assert_eq!(api::sum_triple([1, 2, 39]), 42);
}

#[test]
fn array_types_from_macro_captures() {
    init();
    assert_eq!(api::sum_captured_elements([1, 2]), 3);
    assert_eq!(api::sum_captured_array([3, 4]), 7);
    assert_eq!(
        api::captured_array_sum(api::CapturedArray { values: [5, 6] }),
        11
    );
}

/// A pipe whose read end is handed over. Once every copy of the read end is
/// closed, writing fails with `BrokenPipe`; while one is open the byte is
/// buffered. Either way the check never blocks.
#[cfg(unix)]
fn fd_probe() -> (std::io::PipeWriter, std::os::fd::OwnedFd) {
    let (reader, writer) = std::io::pipe().unwrap();
    (writer, reader.into())
}

#[cfg(unix)]
fn probe_closed(writer: &mut std::io::PipeWriter) -> bool {
    use std::io::Write;
    match writer.write(b"x") {
        Ok(_) => false,
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => true,
        Err(error) => panic!("unexpected pipe error: {error}"),
    }
}

#[test]
#[cfg(unix)]
fn owned_fds_move_into_the_call() {
    init();
    let widget = api::Widget::new();
    let (mut a, a_fd) = fd_probe();
    let (mut b, b_fd) = fd_probe();
    assert_eq!(widget.count_planes([Some(a_fd), None, Some(b_fd), None]).unwrap(), 2);
    assert!(probe_closed(&mut a));
    assert!(probe_closed(&mut b));
}

/// Only the receiver closes: the fds survive the call while the library holds
/// them, so the caller released them without closing, and they close exactly
/// when the library drops them.
#[test]
#[cfg(unix)]
fn the_library_alone_closes_fds_it_keeps() {
    init();
    let mut keeper = api::FdKeeper::new();
    let (mut a, a_fd) = fd_probe();
    let (mut b, b_fd) = fd_probe();
    assert_eq!(keeper.adopt([Some(a_fd), None, Some(b_fd), None]), 2);
    assert!(!probe_closed(&mut a));
    assert!(!probe_closed(&mut b));
    drop(keeper);
    assert!(probe_closed(&mut a));
    assert!(probe_closed(&mut b));
}

#[test]
#[cfg(unix)]
fn owned_fds_move_into_a_failing_call() {
    init();
    let widget = api::Widget::new();
    let (mut a, a_fd) = fd_probe();
    assert!(widget.count_planes([None, Some(a_fd), None, None]).is_err());
    assert!(probe_closed(&mut a));
}

#[test]
#[cfg(unix)]
fn owned_fds_move_into_a_trait_method() {
    use api::FdSink as _;

    init();
    let mut widget = api::Widget::new();
    let before = widget.get_count();
    let (mut a, a_fd) = fd_probe();
    assert_eq!(widget.accept([None, Some(a_fd)]).unwrap(), 1);
    assert_eq!(widget.get_count(), before + 1);
    assert!(probe_closed(&mut a));
    assert!(widget.accept([None, None]).is_err());
}

#[test]
#[cfg(unix)]
fn owned_fds_move_into_a_rust_callback() {
    use std::cell::RefCell;
    use std::os::fd::OwnedFd;
    use std::rc::Rc;

    /// Keeps the fds it receives, proving they arrive owned and open.
    struct KeepFds(Rc<RefCell<Vec<OwnedFd>>>);

    impl api::FdSink for KeepFds {
        fn accept(&mut self, fds: [Option<OwnedFd>; 2]) -> Result<u32, api::TestError> {
            let mut kept = self.0.borrow_mut();
            let before = kept.len();
            kept.extend(fds.into_iter().flatten());
            Ok((kept.len() - before) as u32)
        }
    }

    init();
    let kept = Rc::new(RefCell::new(Vec::new()));
    let (mut a, a_fd) = fd_probe();
    assert_eq!(api::feed_fd_sink(KeepFds(kept.clone()), [Some(a_fd), None]).unwrap(), 1);
    assert_eq!(kept.borrow().len(), 1);
    assert!(!probe_closed(&mut a), "the callback owns the fd, so it stays open");
    kept.borrow_mut().clear();
    assert!(probe_closed(&mut a));
}

/// Borrowed arrays and a slice of borrowed fds reach a Rust callback, and a
/// mutable array slot writes back to the library's array.
#[test]
#[cfg(unix)]
fn borrowed_arrays_reach_a_rust_callback() {
    use std::os::fd::{AsRawFd, BorrowedFd};

    struct Sink;
    impl api::ArraySink for Sink {
        fn sum_shared(&self, values: &[i32; 2]) -> i32 {
            values[0] + values[1]
        }
        fn double_mut(&mut self, values: &mut [i32; 2]) {
            values[0] *= 2;
            values[1] *= 2;
        }
        fn first_fd<'a>(&self, fds: &[BorrowedFd<'a>; 2]) -> i32 {
            fds[0].as_raw_fd()
        }
        fn count_fds<'a>(&self, fds: &[BorrowedFd<'a>]) -> u32 {
            fds.len() as u32
        }
    }

    init();
    assert_eq!(api::drive_array_sink(Sink), 3 + 14 + 0 + 2);
}

/// Owned strings this library returned move into it in an array taken by
/// value.
#[test]
fn owned_strings_move_in_an_array() {
    init();
    let joined = api::str_join([api::str_owned("plane"), api::str_owned("s")]);
    assert_eq!(&*joined, "planes");
}

/// A value struct borrowing the library's local fd reaches a Rust callback by
/// value, by reference, in a slice and in an array, and is written back through
/// mutable references.
#[test]
#[cfg(unix)]
fn lifetime_bearing_value_structs_reach_a_rust_callback() {
    use std::os::fd::AsRawFd;

    struct Sink;
    impl api::BundleSink for Sink {
        fn by_value<'a>(&self, bundle: api::BorrowedFdBundle<'a>) -> u32 {
            assert_eq!(bundle.fds[0].as_raw_fd(), 0);
            bundle.count
        }
        fn by_ref<'a>(&self, bundle: &api::BorrowedFdBundle<'a>) -> u32 {
            bundle.count
        }
        fn in_slice<'a>(&self, bundles: &[api::BorrowedFdBundle<'a>]) -> u32 {
            bundles.iter().map(|bundle| bundle.count).sum()
        }
        fn in_array<'a>(&self, bundles: &[api::BorrowedFdBundle<'a>; 2]) -> u32 {
            bundles.iter().map(|bundle| bundle.count).sum()
        }
        fn bump<'a>(&self, bundle: &mut api::BorrowedFdBundle<'a>) {
            bundle.count += 1;
        }
        fn bump_array<'a>(&self, bundles: &mut [api::BorrowedFdBundle<'a>; 2]) {
            for bundle in bundles {
                bundle.count += 1;
            }
        }
    }

    init();
    assert_eq!(api::drive_bundle_sink(Sink), 1046633);
}

/// Arrays of a value struct borrowing a local fd, so the lifetime is not
/// `'static`, in every access mode.
#[test]
#[cfg(unix)]
fn arrays_of_lifetime_bearing_value_structs() {
    use std::os::fd::AsFd;

    init();
    let stdin = std::io::stdin();
    let fd = stdin.as_fd();
    let bundle = api::BorrowedFdBundle {
        fds: [fd; 4],
        count: 2,
    };
    assert_eq!(api::borrowed_fd_bundle_array_total(&[bundle, bundle]), 4);
    assert_eq!(api::borrowed_fd_bundle_array_take([bundle, bundle]), 4);
    let mut bundles = [bundle, bundle];
    api::borrowed_fd_bundle_array_bump(&mut bundles);
    assert_eq!(bundles[0].count + bundles[1].count, 6);
}
