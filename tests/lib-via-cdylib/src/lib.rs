// FFI client bindings — safe Rust wrappers calling through C ABI.
// These types mirror the original ffier-test-lib API but link dynamically
// via the cdylib (linked by build.rs).
//
// The bindings below are generated source code, NOT macro invocations.
// build.rs regenerates them from the library's JSON schema on every build.
#![allow(clippy::should_implement_trait)]

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
include!("../../load_dll.rs");

#[cfg(test)]
mod thread_tests {
    use super as api;

    use super::init;

    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../thread_client.rs"));
}

// Manual extern for the hand-written debug bridge function.
unsafe extern "C" {
    pub fn ft_debug_fruit_dispatch_kind(handle: *mut core::ffi::c_void) -> ffier::FfierBytes;
}

#[cfg(test)]
fn init() {
    #[cfg(all(windows, not(feature = "ffier-strong")))]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| unsafe {
            ffi::set_library_handle(Some(load_test_dll("ffier_test_lib"))).unwrap();
        });
    }
    ffier_test_foreign_lib_via_cdylib::init_for_tests();
}

#[cfg(test)]
mod never_tests;

#[cfg(test)]
mod callback_errors {
    use super as api;
    use super::init;
    include!("callback_errors.rs");
}

#[cfg(test)]
mod array_param_tests {
    use super as api;

    use super::init;

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../array_params_client.rs"
    ));
}

#[cfg(test)]
mod receiver_default_tests {
    use super as api;

    use super::init;

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../receiver_defaults.rs"
    ));
}

#[cfg(test)]
mod returns_self_tests {
    use super as api;

    use super::init;

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../returns_self_client.rs"
    ));
}

#[cfg(test)]
mod variance_tests {
    use super as api;

    use super::init;

    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../variance_client.rs"
    ));
}

#[cfg(test)]
mod unloaded_fieldless_errors {
    #[cfg(feature = "ffier-strong")]
    use crate as api;

    #[cfg(not(feature = "ffier-strong"))]
    #[allow(dead_code)]
    mod api {
        include!(concat!(env!("OUT_DIR"), "/generated.rs"));
    }

    #[test]
    fn fieldless_values_need_no_symbols_and_display_only_needs_result_message() {
        #[cfg(all(windows, not(feature = "ffier-strong")))]
        unsafe {
            api::ffi::set_library_handle(Some(crate::load_test_dll("ffier_test_lib"))).unwrap();
        }
        let custom = api::TestError::CustomMessage;
        let invalid = api::TestError::InvalidInput();
        assert!(matches!(custom, api::TestError::CustomMessage));
        assert!(matches!(invalid, api::TestError::InvalidInput()));
        drop(custom);
        drop(invalid);

        use api::ffi::Symbol;
        api::ffi::require(&[Symbol::FtResultMessage, Symbol::FtTestErrorDropCount]).unwrap();
        let before = api::test_error_drop_count();
        assert_eq!(
            api::TestError::CustomMessage.to_string(),
            "custom error message"
        );
        assert_eq!(api::TestError::InvalidInput().to_string(), "invalid input");
        assert_eq!(api::test_error_drop_count(), before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "ffier-strong")]
    fn generated_empty_trait_vtable_has_no_method_slots() {
        init();
        use std::cell::Cell;
        use std::mem::size_of;
        use std::rc::Rc;

        unsafe extern "C" {
            fn ft_empty_trait_destroy(handle: *mut core::ffi::c_void);
            fn ft_retired_trait_destroy(handle: *mut core::ffi::c_void);
        }

        struct Marker(Rc<Cell<usize>>);
        impl EmptyTrait for Marker {}
        impl RetiredTrait for Marker {}
        impl Drop for Marker {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }

        let slot_size = size_of::<Option<unsafe extern "C" fn()>>();
        let header_size = size_of::<ffier::VtableHeader>();
        let empty = __ffier_vtable_EmptyTrait::<Marker>();
        assert_eq!(empty._num_slots, 0);
        assert_eq!(size_of::<EmptyTraitVtable>(), header_size + slot_size);
        let retired = __ffier_vtable_RetiredTrait::<Marker>();
        assert_eq!(retired._num_slots, 3);
        assert_eq!(size_of::<RetiredTraitVtable>(), header_size + 4 * slot_size);
        assert!(retired.__reserved_0.is_none());
        assert!(retired.__reserved_1.is_none());
        assert!(retired.__reserved_2.is_none());

        let drops = Rc::new(Cell::new(0));
        unsafe {
            ft_empty_trait_destroy(EmptyTrait::__into_raw_handle(Marker(drops.clone())));
        }
        assert_eq!(drops.get(), 1);
        unsafe {
            ft_retired_trait_destroy(RetiredTrait::__into_raw_handle(Marker(drops.clone())));
        }
        assert_eq!(drops.get(), 2);
    }

    #[cfg(any(not(feature = "ffier-strong"), feature = "optional-entry"))]
    #[test]
    fn optional_api_is_discoverable_without_its_schema_feature() {
        init();
        use ffi::Symbol;

        ffi::require(&[
            Symbol::FtOptionalWidgetNew,
            Symbol::FtOptionalWidgetDestroy,
            Symbol::FtOptionalWidgetBase,
            Symbol::FtOptionalWidgetAmplify,
            Symbol::FtOptionalApply,
            Symbol::FtOptionalModeName,
            Symbol::FtOptionalMergeFlags,
            Symbol::FtOptionalSample,
        ])
        .unwrap();
        assert!(Symbol::FtOptionalWidgetNew.is_available());
        let widget = OptionalWidget::new(7);
        assert_eq!(widget.base(), 7);
        assert_eq!(widget.amplify(6), 42);
        assert_eq!(optional_apply(widget, 6), 42);
        assert_eq!(optional_mode_name(OptionalMode::Advanced), "advanced");
        assert_eq!(
            optional_merge_flags(OptionalFlags::READ, OptionalFlags::WRITE).bits(),
            3
        );
        let sample = OptionalSample {
            mode: OptionalMode::Advanced,
            flags: OptionalFlags::READ,
        };
        assert_eq!(optional_sample(sample), 3);
    }

    // ================================================================
    // Constructors
    // ================================================================

    #[test]
    fn static_method_returning_self() {
        init();
        let w = Widget::new();
        assert_eq!(w.get_count(), 0);
    }

    #[test]
    fn static_method_returning_self_with_str_param() {
        init();
        let w = Widget::with_name("hello");
        assert_eq!(w.name(), "hello");
    }

    // ================================================================
    // Receiver patterns
    // ================================================================

    #[test]
    fn immutable_ref_method_returning_primitive() {
        init();
        let w = Widget::new();
        assert_eq!(w.get_count(), 0);
    }

    #[test]
    fn mutable_ref_method_void_return() {
        init();
        let mut w = Widget::new();
        w.set_count(42);
        assert_eq!(w.get_count(), 42);
    }

    #[test]
    fn by_value_method_void_return() {
        init();
        let w = Widget::new();
        w.consume();
    }

    // ================================================================
    // Primitive param/return types
    // ================================================================

    #[test]
    fn method_returning_bool() {
        init();
        let w = Widget::new();
        assert!(w.is_active());
    }

    #[test]
    fn method_with_i64_param_returning_i64() {
        init();
        let w = Widget::new();
        assert_eq!(w.negate(42), -42);
        assert_eq!(w.negate(-100), 100);
        assert_eq!(w.negate(0), 0);
    }

    // ================================================================
    // String/bytes returns
    // ================================================================

    #[test]
    fn method_returning_str() {
        init();
        let w = Widget::new();
        assert_eq!(w.name(), "widget");
    }

    #[test]
    fn method_returning_bytes() {
        init();
        let w = Widget::with_name("abc");
        assert_eq!(w.data(), b"abc");
    }

    #[test]
    fn method_with_str_param_returning_str() {
        init();
        let w = Widget::new();
        assert_eq!(w.echo("ping"), "ping");
    }

    #[test]
    fn method_with_path_param() {
        init();
        let w = Widget::new();
        assert_eq!(w.describe_path(std::path::Path::new("/tmp/x")), 6);
        assert_eq!(w.describe_path(std::path::Path::new("")), 0);
    }

    #[test]
    fn method_with_optional_path_param() {
        init();
        let w = Widget::new();
        assert_eq!(
            w.describe_optional_path(Some(std::path::Path::new("/tmp/x"))),
            6
        );
        assert_eq!(w.describe_optional_path(None), usize::MAX);
    }

    #[test]
    fn method_with_mutable_bytes_param() {
        init();
        let w = Widget::new();
        let mut buffer = [0xa5; 4];
        assert_eq!(w.fill_bytes(&mut buffer), [1, 2, 3]);
        assert_eq!(buffer, [1, 2, 3, 0xa5]);
        assert!(w.fill_bytes(&mut []).is_empty());

        let mut counted = [0xa5; 4];
        assert_eq!(w.fill_bytes_count(&mut counted).unwrap(), 3);
        assert_eq!(counted, [1, 2, 3, 0xa5]);
    }

    // ================================================================
    // Str slice param
    // ================================================================

    #[test]
    fn method_with_str_slice_param() {
        init();
        let mut w = Widget::new();
        w.set_tags(&["alpha", "beta", "gamma"]);
        assert_eq!(w.tags_joined(), "alpha,beta,gamma");

        let apple = Apple::new(42);
        let count_tags = __ffier_vtable_Fruit::<Apple>().count_tags.unwrap();
        let user_data = core::ptr::from_ref(&apple).cast_mut().cast();
        assert_eq!(unsafe { count_tags(user_data, core::ptr::null(), 0) }, 42);
    }

    // ================================================================
    // Result return patterns
    // ================================================================

    #[test]
    fn method_returning_result_void_ok() {
        init();
        let w = Widget::new();
        assert!(w.validate().is_ok());
    }

    #[test]
    fn method_returning_result_void_err() {
        init();
        let w = Widget::new();
        let err = w.fail_always().unwrap_err();
        assert!(matches!(err, TestError::CustomMessage));
    }

    #[test]
    fn method_returning_result_value_ok() {
        init();
        let w = Widget::new();
        assert_eq!(w.parse_count("hello").unwrap(), 5);
    }

    #[test]
    fn method_returning_result_value_err() {
        init();
        let w = Widget::new();
        let err = w.parse_count("error").unwrap_err();
        assert!(matches!(err, TestError::NotFound(..)));
    }

    #[test]
    fn method_returning_result_str_ok() {
        init();
        let w = Widget::new();
        assert_eq!(w.describe(0).unwrap(), "zero");
        assert_eq!(w.describe(1).unwrap(), "one");
    }

    #[test]
    fn method_returning_result_str_err() {
        init();
        let w = Widget::new();
        let err = w.describe(99).unwrap_err();
        assert!(matches!(err, TestError::NotFound(..)));
    }

    #[test]
    fn method_returning_result_handle_ok() {
        init();
        let mut w = Widget::new();
        w.set_count(7);
        let g = w.try_create_gadget(true).unwrap();
        assert_eq!(g.get(), 7);
    }

    #[test]
    fn method_returning_result_handle_err() {
        init();
        let w = Widget::new();
        let err = w.try_create_gadget(false).unwrap_err();
        assert!(matches!(err, TestError::NotFound(..)));
    }

    #[test]
    fn method_returning_result_fail_with_value() {
        init();
        let w = Widget::new();
        let err = w.fail_with_value().unwrap_err();
        assert!(matches!(err, TestError::InvalidInput(..)));
    }

    // ================================================================
    // Handle as parameter
    // ================================================================

    #[test]
    fn method_with_borrowed_handle_param() {
        init();
        let mut w = Widget::new();
        w.set_count(10);
        let g = w.create_gadget();
        assert_eq!(w.read_gadget(&g), 10);
    }

    #[test]
    fn method_with_mutable_handle_param() {
        init();
        let w = Widget::new();
        let mut g = w.create_gadget();
        assert_eq!(g.get(), 0);
        w.update_gadget(&mut g, 99);
        assert_eq!(g.get(), 99);
    }

    #[test]
    fn method_returning_handle() {
        init();
        let mut w = Widget::new();
        w.set_count(33);
        let g = w.create_gadget();
        assert_eq!(g.get(), 33);
    }

    /// A `$t:ty` capture reaches the proc macro as an invisible delimiter
    /// group. The generated client must still name the real handle type, both
    /// for a capture standing for the whole parameter type and for one nested
    /// under a reference.
    #[test]
    fn macro_generated_export_takes_handle_by_value() {
        init();
        let mut w = Widget::new();
        w.set_count(21);
        let g = w.create_gadget();
        // Consumes the handle, so it is not used again.
        assert_eq!(gadget_value(g), 21);
    }

    #[test]
    fn macro_generated_export_takes_handle_by_reference() {
        init();
        let mut w = Widget::new();
        w.set_count(34);
        let g = w.create_gadget();
        assert_eq!(gadget_ref_value(&g), 34);
        // Borrowed: still usable afterwards.
        assert_eq!(g.get(), 34);
    }

    // ================================================================
    // Builder pattern (by-value self -> Self)
    // ================================================================

    #[test]
    fn builder_method_returning_self() {
        init();
        let c = Config::new().set_name("myconfig").set_size(42);
        assert_eq!(c.get_name(), "myconfig");
        assert_eq!(c.get_size(), 42);
    }

    #[test]
    fn builder_method_returning_result_self_ok() {
        init();
        let c = Config::new().set_name("valid").validated().unwrap();
        assert_eq!(c.get_name(), "valid");
    }

    #[test]
    fn builder_method_returning_result_self_err() {
        init();
        let err = Config::new().validated().unwrap_err();
        assert!(matches!(err, TestError::InvalidInput(..)));
    }

    #[test]
    fn builder_consuming_self_returning_other_handle() {
        init();
        let mut b = GizmoBuilder::new();
        b.set_name("mygizmo");
        b.set_size(100);
        let g = b.build();
        assert_eq!(g.name(), "mygizmo");
        assert_eq!(g.size(), 100);
    }

    #[test]
    fn builder_consuming_self_returning_result_handle_ok() {
        init();
        let mut b = GizmoBuilder::new();
        b.set_name("valid");
        b.set_size(50);
        let g = b.try_build().unwrap();
        assert_eq!(g.name(), "valid");
        assert_eq!(g.size(), 50);
    }

    #[test]
    fn builder_consuming_self_returning_result_handle_err() {
        init();
        let b = GizmoBuilder::new();
        // name empty — try_build() should fail
        let err = b.try_build().unwrap_err();
        assert!(matches!(err, TestError::InvalidInput(..)));
    }

    // ================================================================
    // Error type
    // ================================================================

    #[test]
    fn error_display() {
        init();
        // Payloads use native Display; fieldless variants use static ABI messages.
        let w = Widget::new();
        // describe(99) → NotFound("code 99")
        let err = w.describe(99).unwrap_err();
        assert_eq!(format!("{err}"), "not found: code 99");
        // fail_always() → CustomMessage
        let err = w.fail_always().unwrap_err();
        assert_eq!(format!("{err}"), "custom error message");
        // fail_with_value() → InvalidInput
        let err = w.fail_with_value().unwrap_err();
        assert_eq!(format!("{err}"), "invalid input");
    }

    // ================================================================
    // Lifetime-parameterized types
    // ================================================================

    #[test]
    fn lifetime_type_borrowing_handle() {
        init();
        let mut w = Widget::new();
        w.set_count(77);
        let v = View::create(&w);
        assert_eq!(v.source_count(), 77);
    }

    #[test]
    fn lifetime_type_str_methods() {
        init();
        let w = Widget::new();
        let mut v = View::create(&w);
        assert_eq!(v.label(), "default");
        v.set_label("custom");
        assert_eq!(v.label(), "custom");
    }

    // ================================================================
    // Lifetime-parameterized trait impl
    // ================================================================

    #[test]
    fn lifetime_trait_impl_compiles() {
        init();
        let w = Widget::new();
        let v = View::create(&w);
        // Verifies impl<'a> Snapshot<'a> for View<'a> generated correctly
        let _: &dyn Snapshot = &v;
        // Verifies impl Snapshot<'static> for Widget generated correctly
        let _: &dyn Snapshot = &w;
    }

    // ================================================================
    // `where Self: Sized` on exported trait methods
    // ================================================================

    #[test]
    fn sized_where_clause_trait_method_calls_through_client() {
        init();
        use super::{Apple, Categorizable, Orange};
        assert_eq!(Apple::new(7).category(), 7);
        assert_eq!(Orange::new(13).category(), 13);
    }

    // ================================================================
    // Vtable / exported traits
    // TODO: VtableProcessor needs `impl Processor` from the generator
    //       before these tests can work. See generated.rs.
    // ================================================================

    // use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    //
    // static LAST_NOTIFY_CODE: AtomicI32 = AtomicI32::new(-1);
    // static DROP_CALLED: AtomicBool = AtomicBool::new(false);
    //
    // unsafe extern "C" fn test_process(_self_data: *mut core::ffi::c_void, input: i32) -> i32 {
    //     input * 2
    // }
    //
    // unsafe extern "C" fn test_processor_name(
    //     _self_data: *mut core::ffi::c_void,
    // ) -> ffier::FfierBytes {
    //     ffier::FfierBytes::from_str("test_proc")
    // }
    //
    // unsafe extern "C" fn test_on_notify(_self_data: *mut core::ffi::c_void, code: i32) {
    //     LAST_NOTIFY_CODE.store(code, Ordering::SeqCst);
    // }
    //
    // unsafe extern "C" fn test_drop(_self_data: *mut core::ffi::c_void) {
    //     DROP_CALLED.store(true, Ordering::SeqCst);
    // }
    //
    // fn make_vtable() -> ProcessorVtable {
    //     ProcessorVtable {
    //         process: test_process,
    //         name: test_processor_name,
    //         on_notify: test_on_notify,
    //         drop: Some(test_drop),
    //     }
    // }
    //
    // #[test]
    // fn vtable_dyn_dispatch_process() {
    //     let mut p = Pipeline::new();
    //     LAST_NOTIFY_CODE.store(-1, Ordering::SeqCst);
    //     let vtable = make_vtable();
    //     let proc = VtableProcessor::new(std::ptr::null_mut(), &vtable);
    //     p.run(proc, 21);
    //     assert_eq!(LAST_NOTIFY_CODE.load(Ordering::SeqCst), 42);
    //     assert_eq!(p.result_count(), 1);
    //     assert_eq!(p.last_result().unwrap(), 42);
    // }
    //
    // #[test]
    // fn vtable_drop_callback() {
    //     DROP_CALLED.store(false, Ordering::SeqCst);
    //     let mut p = Pipeline::new();
    //     let vtable = make_vtable();
    //     let proc = VtableProcessor::new(std::ptr::null_mut(), &vtable);
    //     p.run(proc, 1);
    //     assert!(DROP_CALLED.load(Ordering::SeqCst));
    // }

    // ================================================================
    // Free functions with fd types
    // ================================================================

    #[test]
    #[cfg(unix)]
    fn free_fn_clone_fd_via_rust_bindings() {
        init();
        use std::os::unix::io::{AsFd, AsRawFd};
        let stdout = std::io::stdout();
        let cloned = clone_fd(stdout.as_fd()).unwrap();
        assert!(cloned.as_raw_fd() >= 0);
        assert_ne!(cloned.as_raw_fd(), stdout.as_raw_fd());
    }

    // ================================================================
    // Destroy (implicit via Drop)
    // ================================================================

    #[test]
    fn destroy_via_drop() {
        init();
        let _w = Widget::new();
        // Drop runs ft_widget_destroy automatically
    }

    // ================================================================
    // Foreign handle types (cross-library FFI)
    // ================================================================

    #[test]
    fn foreign_apply_config() {
        init();
        let mut w = Widget::new();
        let config = ffier_test_foreign_lib_via_cdylib::ForeignConfig::new("imported", 99);
        apply_foreign_config(&mut w, &config);
        assert_eq!(w.name(), "imported");
        assert_eq!(w.get_count(), 99);
    }

    #[test]
    fn foreign_read_item_score() {
        init();
        let item = ffier_test_foreign_lib_via_cdylib::ForeignItem::new("test", 42);
        assert_eq!(read_foreign_item_score(&item), 42);
    }

    #[test]
    fn foreign_create_item() {
        init();
        let item = create_foreign_item("created", 7);
        assert_eq!(item.label(), "created");
        assert_eq!(item.score(), 7);
    }

    #[test]
    fn foreign_create_config_checked_ok() {
        init();
        let config = create_foreign_config_checked("valid", 55).unwrap();
        assert_eq!(config.name(), "valid");
        assert_eq!(config.value(), 55);
    }

    #[test]
    fn foreign_create_config_checked_err() {
        init();
        let err = create_foreign_config_checked("", 0).unwrap_err();
        assert!(matches!(err, TestError::NotFound(_)));
    }

    #[test]
    fn foreign_mut_param() {
        init();
        let mut item = ffier_test_foreign_lib_via_cdylib::ForeignItem::new("test", 10);
        double_foreign_item_score(&mut item);
        assert_eq!(item.score(), 20);
    }

    #[test]
    fn foreign_by_value_param() {
        init();
        let item = ffier_test_foreign_lib_via_cdylib::ForeignItem::new("consumed", 33);
        let score = consume_foreign_item(item);
        assert_eq!(score, 33);
        // `item` has been consumed — it's moved into the function
    }

    #[test]
    fn foreign_param_on_method() {
        init();
        let mut w = Widget::new();
        let config = ffier_test_foreign_lib_via_cdylib::ForeignConfig::new("method", 77);
        w.apply_config(&config);
        assert_eq!(w.name(), "method");
        assert_eq!(w.get_count(), 77);
    }

    #[test]
    fn foreign_lifetime_handle_param() {
        init();
        let text = String::from("borrowed");
        let value = ffier_test_foreign_lib_via_cdylib::ForeignBorrowed::new(&text);
        let w = Widget::new();
        assert_eq!(w.read_foreign_borrowed(&value), text.len() as i32);
    }

    #[test]
    fn value_struct_inline_and_by_pointer() {
        init();
        let mut event = event_make(LogLevel::Warn, 42);
        assert_eq!(event.sequence, 42);
        assert_eq!(event.level, LogLevel::Warn);
        assert_eq!(event.payload.code, 0);

        assert_eq!(event_sequence(event), 42);
        assert_eq!(event_payload_code(&event), 0);

        event_bump_payload_code(&mut event);
        assert_eq!(event_payload_code(&event), 1);
    }

    #[test]
    fn value_struct_nested_and_result() {
        init();
        let payload = event_checked(7).unwrap();
        assert_eq!(payload.code, 7);

        let err = event_checked(0).unwrap_err();
        assert!(matches!(err, TestError::InvalidInput()));
    }

    /// Owned strings the library allocated: dropped through the library, or
    /// passed back to it.
    #[test]
    fn owned_strings_round_trip() {
        init();
        let longer = str_append(str_owned("plane"), "s");
        assert_eq!(&*longer, "planes");
        assert_eq!(longer.to_string(), "planes");
    }

    /// A code these bindings do not know (a newer library's variant) lands in
    /// the catch-all with its code, displayed through the library, and dropped
    /// without a handle.
    #[test]
    fn unknown_error_code_is_preserved() {
        init();
        let tag = ffier::compose_tag(1, 1);
        let err =
            unsafe { TestError::from_ffi(ffier::ffier_result(tag, 999), core::ptr::null_mut()) };
        match &err {
            TestError::Fatal(fatal) => assert_eq!(fatal.code(), 999),
            other => panic!("expected the catch-all, got {other:?}"),
        }
        assert_eq!(err.to_string(), "unknown test error error");

        // A recognized payload variant reads its fields through the handle, so
        // importing one without a handle panics instead of building it.
        let null_payload = std::panic::catch_unwind(|| unsafe {
            TestError::from_ffi((u64::from(tag) << 32) | 1, core::ptr::null_mut())
        });
        assert!(null_payload.is_err());

        // The catch-all's own code still arrives as itself.
        match Widget::new().fail_with_opaque(false).unwrap_err() {
            TestError::Fatal(fatal) => assert_eq!(fatal.code(), 5),
            other => panic!("expected Fatal, got {other:?}"),
        }
    }

    #[test]
    fn fixed_array_and_value_slice_round_trip() {
        init();

        // `&[T; N]` lowered to the element pointer, and `&mut` written through.
        let values = [3, 4];
        assert_eq!(array_sum_fixed(&values), 7);
        let mut doubled = [1, 1];
        array_double_fixed(&mut doubled);
        assert_eq!(doubled, [2, 2]);

        // Array fields of a value struct, by value both ways.
        let bundle = array_bundle_make(10, 20);
        assert_eq!(bundle.values, [10, 20]);
        assert_eq!(bundle.tag, 7);
        assert_eq!(bundle.name, [1, 2, 3]);
        assert_eq!(array_bundle_sum(bundle), 37);

        // A slice of value structs, and a slice element that is itself nested.
        let events = [
            event_make(LogLevel::Warn, 11),
            event_make(LogLevel::Info, 31),
        ];
        assert_eq!(slider_event_sequence_sum(&events), 42);
        let payloads = [
            EventPayload {
                code: 5,
                weight: 1.0,
            },
            EventPayload {
                code: 9,
                weight: 2.0,
            },
        ];
        assert_eq!(slider_payload_code_sum(&payloads), 14);

        // A slice of a value struct with an array field.
        let pair = payload_pair_make(5, 9);
        assert_eq!(pair.count, 2);
        assert_eq!(payload_pair_sum(&pair), 16);

        // Slices of an enum and of bitflags cross as their integer form.
        let levels = [LogLevel::Off, LogLevel::Warn, LogLevel::Trace];
        assert_eq!(count_enabled_levels(&levels), 2);
        let flags = [Permissions::READ, Permissions::WRITE | Permissions::DELETE];
        assert_eq!(
            union_permissions(&flags),
            Permissions::READ | Permissions::WRITE | Permissions::DELETE
        );
    }

    /// A value slice handed to a Rust callback: lowered by the client, lifted
    /// by the library, lowered again for the vtable slot, lifted by the
    /// trampoline.
    #[test]
    fn value_slice_reaches_a_rust_callback() {
        init();
        struct Sum;
        impl LevelSink for Sum {
            fn take_levels(&mut self, levels: &[LogLevel]) -> u32 {
                levels.iter().map(|level| *level as u32).sum()
            }
        }
        assert_eq!(feed_levels(Sum, &[LogLevel::Warn, LogLevel::Trace]), 2 + 5);
        assert_eq!(feed_levels(Sum, &[]), 0);
    }

    /// The client's copy of a value struct must be the same layout as the
    /// library's, which is what lets it be passed and returned by value.
    #[test]
    fn value_struct_layout_matches_the_library() {
        init();
        use std::mem::{align_of, size_of};
        assert_eq!(size_of::<ArrayBundle>(), 12);
        assert_eq!(align_of::<ArrayBundle>(), 4);
        assert_eq!(size_of::<PayloadPair>(), 20);
    }

    /// A lifetime-bearing value struct, built by the library and read back
    /// through a borrow the caller owns.
    #[test]
    #[cfg(unix)]
    fn lifetime_bearing_value_struct_round_trip() {
        init();
        let bundle = borrowed_fd_bundle_make();
        assert_eq!(bundle.count, 2);
        assert_eq!(borrowed_fd_bundle_first(&bundle), 0);

        // `&[T; N]` of a borrow type, through the generated client.
        use std::os::fd::{AsFd, AsRawFd};
        let stdin = std::io::stdin();
        let fds = [stdin.as_fd(); 10];
        assert_eq!(fd_first(&fds), stdin.as_raw_fd());
    }

    /// Every position a lifetime-bearing value struct can appear in, through the
    /// generated client: by value, by slice, and by mutable borrow. Each one
    /// needs the lifetime erased at the call, because the extern spells it
    /// `'static`.
    #[test]
    #[cfg(unix)]
    fn lifetime_bearing_value_struct_all_positions() {
        init();
        let bundle = borrowed_fd_bundle_make();
        assert_eq!(borrowed_fd_bundle_count(bundle), 2);

        let bundles = [bundle, bundle];
        assert_eq!(borrowed_fd_bundle_total(&bundles), 4);

        // Distinct lifetimes, so the borrow of `owned` ends with the call and the
        // value is readable again. `&'a mut T<'a>` would keep it borrowed for
        // good, which is a Rust borrow rule rather than an ffier one.
        let mut owned = borrowed_fd_bundle_make();
        borrowed_fd_bundle_bump(&mut owned);
        assert_eq!(owned.count, 3);
    }

    #[test]
    fn value_struct_optional_return_round_trip() {
        init();
        let mut source = FixedSource::new();

        // Some: presence flag set, value written.
        let event = source.peek_sample().unwrap().unwrap();
        assert_eq!(event.sequence, 7);
        assert_eq!(event.payload.code, 11);
        assert_eq!(event.level, LogLevel::Warn);

        // None: no value.
        assert!(source.peek_sample().unwrap().is_none());

        // Error after exhaustion.
        assert!(source.peek_sample().is_err());
    }

    #[test]
    fn value_struct_optional_return_through_vtable() {
        init();
        let source = FixedSource::new();
        assert_eq!(source_next_sequence(source).unwrap(), 7);
    }

    #[test]
    fn value_struct_optional_return_free_function() {
        init();
        let sample = sample_at(0).unwrap().unwrap();
        assert_eq!(sample.sequence, 3);
        assert_eq!(sample.payload.code, 5);
        assert!(sample_at(1).unwrap().is_none());
        assert!(sample_at(2).is_err());
    }

    #[test]
    fn value_struct_optional_pointer_params() {
        init();
        let mut sample = event_make(LogLevel::Info, 5);
        sample.payload.code = 17;
        assert_eq!(sample_optional_code(Some(&sample)), 17);
        assert_eq!(sample_optional_code(None), u32::MAX);

        sample_bump_optional(Some(&mut sample));
        assert_eq!(sample.payload.code, 18);
        sample_bump_optional(None);
        assert_eq!(sample.payload.code, 18);
    }

    #[test]
    fn value_struct_plain_option_return() {
        init();
        let sample = sample_optional(1).unwrap();
        assert_eq!(sample.sequence, 9);
        assert_eq!(sample.payload.code, 6);
        assert_eq!(sample.level, LogLevel::Debug);
        assert!(sample_optional(0).is_none());
    }

    #[test]
    fn value_struct_plain_option_through_vtable() {
        init();
        let mut source = FixedSource::new();
        let sample = source.optional_sample().unwrap();
        assert_eq!(sample.sequence, 13);
        assert_eq!(sample.payload.code, 8);
    }

    #[test]
    fn value_struct_matches_c_layout() {
        // Mirrors FtEventPayload / FtInputEvent in the generated C header.
        assert_eq!(std::mem::size_of::<EventPayload>(), 8);
        assert_eq!(std::mem::size_of::<InputEvent>(), 24);
        assert_eq!(std::mem::align_of::<InputEvent>(), 4);
    }
}
