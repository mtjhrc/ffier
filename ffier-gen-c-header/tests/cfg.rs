use ffier_gen_c_header::{Options, UnspecifiedFeatures, generate};
use ffier_schema::{Cfg, Library, SCHEMA_VERSION};
use serde_json::{Value, json};

fn schema() -> Value {
    json!({
        "metadata": {"version": SCHEMA_VERSION},
        "prefix": "ft",
        "type_registry": {
            "Result": {"kind": {"primitive": {"c_type": "FtResult"}}, "bless": "result"},
            "str": {"kind": {"string": {"c_name": "FtStr"}}, "bless": "str"},
            "Object": {"kind": {"handle": {"c_name": "FtObject"}}, "bless": "object"},
            "VtableHandle": {
                "kind": {"handle": {"c_name": "FtVtableHandle"}}, "bless": "vtable_handle"
            },
            "Widget": {"kind": {"handle": {"c_name": "FtWidget"}}},
            "Processor": {"kind": {"trait": {"c_name": "FtProcessor"}}, "type_tag": 2}
        },
        "exported_types": [], "errors": [], "traits": [], "trait_impls": []
    })
}

#[test]
fn rejects_incompatible_schema_versions() {
    let mut library: Library = serde_json::from_value(schema()).unwrap();
    for version in ["0.3.1", "99.0.0"] {
        library.metadata.version = version.into();
        let error = generate(&library, "TEST_H", &Options::default()).unwrap_err();
        assert!(error.contains(version), "{error}");
        assert!(error.contains(SCHEMA_VERSION), "{error}");
    }
}

fn header(schema: Value) -> String {
    let library: Library = serde_json::from_value(schema).unwrap();
    generate(
        &library,
        "TEST_H",
        &Options {
            fn_typedefs: true,
            unspecified_features: UnspecifiedFeatures::Guard,
            ..Options::default()
        },
    )
    .unwrap()
}

fn method(name: &str, cfg: Option<Cfg>, index: Option<usize>) -> Value {
    let mut method = json!({
        "name": name, "ffi_name": format!("ft_processor_{name}"),
        "receiver": "ref", "params": [], "ret": {"return_kind": "void"}, "cfg": cfg
    });
    if let Some(index) = index {
        method["trait_definition"] = json!({"index": index, "has_default": false});
    }
    method
}

fn processor(methods: Vec<Value>, num_slots: usize) -> Value {
    json!({
        "name": "Processor", "destroy_ffi_name": "ft_processor_destroy",
        "type_tag_constant": "FT_PROCESSOR_TYPE_TAG",
        "vtable_struct_c_name": "FtProcessorVtable", "wrapper_c_name": "FtVtableProcessor",
        "vtable_struct_name": "ProcessorVtable", "wrapper_name": "VtableProcessor",
        "own_method_count": methods.len(), "methods": methods, "num_slots": num_slots
    })
}

#[test]
fn conditional_sections_and_methods_use_library_guards() {
    let mut schema = schema();
    schema["primitives_prefix"] = json!("shared");
    schema["exported_types"] = json!([{
        "name": "Widget", "destroy_ffi_name": "ft_widget_destroy",
        "cfg": Cfg::Feature("owner".into()),
        "methods": [method("widget_run", Some(Cfg::Feature("files".into())), None)]
    }]);
    schema["traits"] = json!([processor(
        vec![method(
            "process",
            Some(Cfg::Feature("files".into())),
            Some(0)
        )],
        1
    )]);
    schema["traits"][0]["cfg"] = json!(Cfg::Feature("callbacks".into()));
    schema["trait_impls"] = json!([{
        "trait_name": "Processor", "struct_name": "Widget",
        "cfg": Cfg::All(vec![Cfg::Feature("owner".into()), Cfg::Feature("callbacks".into())]),
        "methods": [method("widget_process", Some(Cfg::Feature("files".into())), None)]
    }]);
    schema["enum_constants"] = json!([{
        "name": "Mode", "variants": [{"name": "On", "c_name": "FT_MODE_ON", "value": 1}],
        "cfg": Cfg::Feature("modes".into())
    }]);
    schema["bitflags_constants"] = json!([{
        "name": "Flags", "variants": [{"name": "Read", "c_name": "FT_FLAGS_READ", "value": 1}],
        "cfg": Cfg::Feature("flags".into())
    }]);
    schema["free_functions"] = json!([{
        "name": "open", "ffi_name": "ft_open", "params": [], "ret": {"return_kind": "void"},
        "cfg": Cfg::Feature("files".into())
    }]);
    let header = header(schema);
    assert!(header.contains("typedef void* FtWidget;"));
    assert!(header.contains("typedef void* FtProcessor;"));
    assert!(header.contains("#if defined(FT_CFG_FEATURE_FILES)\nvoid ft_processor_widget_run(FtWidget handle);\ntypedef void (*ft_processor_widget_run_fn)(FtWidget handle);\n#endif"));
    assert!(header.contains("#if defined(FT_CFG_FEATURE_MODES)"));
    assert!(header.contains("#if defined(FT_CFG_FEATURE_FLAGS)"));
    assert!(!header.contains("SHARED_CFG_"));

    #[cfg(unix)]
    {
        let disabled = c_compiler(&header, &["-E", "-P"]);
        for name in [
            "ft_widget_destroy(",
            "ft_processor_destroy(",
            "ft_open(",
            "FT_MODE_ON",
            "FT_FLAGS_READ",
        ] {
            assert!(
                !disabled.contains(name),
                "disabled declaration leaked: {name}"
            );
        }
        let source =
            format!("{header}\nvoid check(void) {{ ft_open_fn open = ft_open; (void)open; }}\n");
        c_compiler(
            &source,
            &[
                "-fsyntax-only",
                "-DFT_CFG_FEATURE_OWNER",
                "-DFT_CFG_FEATURE_CALLBACKS",
                "-DFT_CFG_FEATURE_FILES",
                "-DFT_CFG_FEATURE_MODES",
                "-DFT_CFG_FEATURE_FLAGS",
            ],
        );
    }
}

#[test]
fn conditional_owners_keep_handles_used_by_unconditional_signatures() {
    let mut schema = schema();
    schema["exported_types"] = json!([{
        "name": "Widget", "destroy_ffi_name": "ft_widget_destroy",
        "cfg": Cfg::Feature("owner".into()),
        "methods": [method("run", None, None)]
    }]);
    schema["traits"] = json!([processor(vec![method("process", None, Some(0))], 1)]);
    schema["traits"][0]["cfg"] = json!(Cfg::Feature("owner".into()));
    schema["free_functions"] = json!([{
        "name": "inspect", "ffi_name": "ft_inspect",
        "params": [
            {"name": "widget", "param_kind": "regular", "type": "Widget", "ref_kind": "shared"},
            {"name": "processor", "param_kind": "impl_trait", "trait_name": "Processor"}
        ],
        "ret": {"return_kind": "value", "type": "Widget"}
    }]);
    let library: Library = serde_json::from_value(schema).unwrap();
    for policy in [
        UnspecifiedFeatures::Enabled,
        UnspecifiedFeatures::Disabled,
        UnspecifiedFeatures::Guard,
    ] {
        let header = generate(
            &library,
            "TEST_H",
            &Options {
                fn_typedefs: true,
                unspecified_features: policy,
                ..Options::default()
            },
        )
        .unwrap();
        assert!(header.contains(
            "FtWidget ft_inspect(FtWidget widget, FtProcessor processor /* owned callback; valid until release */);"
        ));
        if policy == UnspecifiedFeatures::Disabled {
            assert!(!header.contains("ft_widget_destroy("));
            assert!(!header.contains("ft_processor_destroy("));
        }
        #[cfg(unix)]
        {
            let source = format!(
                "{header}\nvoid check(FtWidget widget, FtProcessor processor) {{\n    ft_inspect_fn inspect = ft_inspect;\n    (void)inspect(widget, processor);\n}}\n"
            );
            c_compiler(&source, &["-fsyntax-only"]);
            if policy == UnspecifiedFeatures::Guard {
                c_compiler(&source, &["-fsyntax-only", "-DFT_CFG_FEATURE_OWNER"]);
            }
        }
    }
}

#[test]
fn parameterless_functions_declare_a_void_prototype() {
    let mut schema = schema();
    let mut new = method("new", None, None);
    new["receiver"] = json!("none");
    new["ffi_name"] = json!("ft_widget_new");
    new["ret"] = json!({"return_kind": "value", "type": "Widget"});
    schema["exported_types"] = json!([{
        "name": "Widget", "destroy_ffi_name": "ft_widget_destroy", "methods": [new]
    }]);
    let header = header(schema);
    assert!(
        header
            .contains("FtWidget ft_widget_new(void);\ntypedef FtWidget (*ft_widget_new_fn)(void);")
    );
    assert!(!header.contains("();"));
    #[cfg(unix)]
    c_compiler(&header, &["-fsyntax-only", "-Wstrict-prototypes"]);
}

#[test]
fn windows_handles_are_declared_handle_with_windows_h() {
    let mut schema_with_handles = schema();
    let registry = &mut schema_with_handles["type_registry"];
    registry["RawHandle"] =
        json!({"kind": {"primitive": {"c_type": "HANDLE"}}, "bless": "raw_handle"});
    for (alias, bless) in [
        ("BorrowedHandle", "borrowed_handle"),
        ("OwnedHandle", "owned_handle"),
    ] {
        registry[alias] = json!({"kind": {"alias": {"alias_of": "RawHandle"}}, "bless": bless});
    }
    // The API names only `OwnedHandle`.
    schema_with_handles["free_functions"] = json!([{
        "name": "close", "ffi_name": "ft_close", "cfg": Cfg::Windows,
        "params": [{"name": "handle", "param_kind": "regular", "type": "OwnedHandle"}],
        "ret": {"return_kind": "void"}
    }]);
    // Pruning the schema keeps `RawHandle`, which `OwnedHandle` aliases, so
    // the header still knows to include `<windows.h>`.
    let library: Library = serde_json::from_value(schema_with_handles.clone()).unwrap();
    let referenced = library.referenced_types();
    assert!(referenced.contains("RawHandle") && !referenced.contains("BorrowedHandle"));

    let with_handles = header(schema_with_handles);
    assert!(with_handles.contains("#else\n#include <windows.h>\n"));
    assert!(with_handles.contains(
        "#if defined(_WIN32)\nvoid ft_close(HANDLE handle /* ownership moves to the callee, also on failure */);"
    ));
    assert!(!header(schema()).contains("windows.h"));
}

#[test]
fn cpp_callers_see_the_declarations_with_c_linkage() {
    let header = header(schema());
    let open = header
        .find("#ifdef __cplusplus\nextern \"C\" {\n#endif\n")
        .unwrap();
    assert!(header[..open].contains("#include <stdint.h>"));
    assert!(header.ends_with("#ifdef __cplusplus\n}\n#endif\n\n#endif /* TEST_H */\n"));
}

#[test]
fn names_c_or_cpp_cannot_read_get_a_trailing_underscore() {
    let mut schema = schema();
    let field = |name: &str| json!({"name": name, "type": "Result"});
    schema["type_registry"]["Streams"] = json!({"kind": {"value_struct": {"c_name": "FtStreams"}}});
    schema["value_structs"] = json!([{
        "name": "Streams", "c_name": "FtStreams",
        "fields": [field("stdout"), field("count"), field("NULL")]
    }]);
    schema["traits"] = json!([processor(
        vec![
            method("default", None, Some(0)),
            method("drop", None, Some(1))
        ],
        2
    )]);
    let params: Vec<Value> = [
        "stdin", "new", "new_", "linux", "ERROR", "_Bool", "handle", "count",
    ]
    .into_iter()
    .map(|name| json!({"name": name, "param_kind": "regular", "type": "Result"}))
    .collect();
    let slice = json!({
        "name": "items", "param_kind": "slice", "element": {"type": "Result"}, "c_params": [
            {"name": "items", "c_type": "const FtResult*"},
            {"name": "items_len", "c_type": "size_t"}
        ]
    });
    let length = json!({"name": "items_len", "param_kind": "regular", "type": "Result"});
    schema["free_functions"] = json!([
        {"name": "attach", "ffi_name": "ft_attach", "params": params, "ret": {"return_kind": "void"}},
        {"name": "fill", "ffi_name": "ft_fill", "params": [slice, length], "ret": {"return_kind": "void"}}
    ]);
    // A method's receiver is `handle`, so its own `handle` parameter is renamed.
    let mut set = method("set", None, None);
    set["params"] = json!([{"name": "handle", "param_kind": "regular", "type": "Result"}]);
    schema["exported_types"] = json!([{
        "name": "Widget", "destroy_ffi_name": "ft_widget_destroy", "methods": [set]
    }]);
    let header = header(schema);
    // A keyword or macro, and a name another one already took, each get `_`.
    assert!(header.contains(
        "void ft_attach(FtResult stdin_, FtResult new_, FtResult new__, FtResult linux_, \
         FtResult ERROR_, FtResult _Bool_, FtResult handle, FtResult count);"
    ));
    assert!(header.contains("void ft_processor_set(FtWidget handle, FtResult handle_);"));
    // A slice's length parameter is generated, and keeps clear of a
    // parameter spelled the same.
    assert!(
        header.contains(
            "void ft_fill(const FtResult* items, size_t items_len, FtResult items_len_);"
        )
    );
    assert!(header.contains("    FtResult stdout_;\n    FtResult count;\n    FtResult NULL_;\n"));
    assert!(header.contains("    void (*default_)(void* self_data);\n"));
    assert!(header.contains("    void (*drop_)(void* self_data);\n"));
    #[cfg(unix)]
    {
        // `<stdio.h>` defines `stdin` and `stdout`, GNU C `linux`, and
        // `<windows.h>` `ERROR`.
        let source = format!("#include <stdio.h>\n{header}");
        c_compiler(&source, &["-fsyntax-only", "-std=gnu11", "-DERROR=0"]);
        cpp_compiler(&source, &["-fsyntax-only", "-DERROR=0"]);
    }
}

#[test]
fn constants_in_the_guard_macro_namespace_return_errors() {
    // `CfgFeature::X` would define `FT_CFG_FEATURE_X`, the macro that the
    // guard of its own `not(feature = "x")` tests.
    let mut schema = schema();
    schema["enum_constants"] = json!([{
        "name": "CfgFeature", "cfg": Cfg::Not(Box::new(Cfg::Feature("x".into()))),
        "variants": [{"name": "X", "c_name": "FT_CFG_FEATURE_X", "value": 1}]
    }]);
    let library: Library = serde_json::from_value(schema).unwrap();
    let options = Options {
        unspecified_features: UnspecifiedFeatures::Guard,
        ..Options::default()
    };
    let error = generate(&library, "TEST_H", &options).unwrap_err();
    assert!(error.contains("`FT_CFG_FEATURE_X`"), "{error}");

    // So would a primitives prefix (`FT_CFG_FEATURE_STR(s)`) or a header guard.
    let mut library: Library = serde_json::from_value(self::schema()).unwrap();
    let error = generate(&library, "FT_CFG_FEATURE_X", &options).unwrap_err();
    assert!(error.contains("`FT_CFG_FEATURE_X`"), "{error}");
    library.primitives_prefix = Some("ft_cfg_feature".into());
    let error = generate(&library, "TEST_H", &options).unwrap_err();
    assert!(error.contains("`FT_CFG_FEATURE_`"), "{error}");
}

#[test]
fn invalid_or_colliding_guard_names_return_errors() {
    for (predicates, expected) in [
        (
            vec![
                Cfg::Feature("foo-bar".into()),
                Cfg::Feature("foo_bar".into()),
            ],
            "FT_CFG_FEATURE_FOO_BAR",
        ),
        (
            vec![
                Cfg::Feature("foo_bar".into()),
                Cfg::Feature("FOO_BAR".into()),
            ],
            "FT_CFG_FEATURE_FOO_BAR",
        ),
        (
            vec![
                Cfg::TargetOs("custom-os".into()),
                Cfg::TargetOs("custom_os".into()),
            ],
            "FT_CFG_TARGET_OS_CUSTOM_OS",
        ),
        (
            vec![
                Cfg::TargetArch("custom-arch".into()),
                Cfg::TargetArch("custom_arch".into()),
            ],
            "FT_CFG_TARGET_ARCH_CUSTOM_ARCH",
        ),
        (vec![Cfg::Feature("".into())], "unsupported cfg name"),
        (
            vec![Cfg::Feature("with spaces".into())],
            "unsupported cfg name",
        ),
        (
            vec![Cfg::Feature("unicode-část".into())],
            "unsupported cfg name",
        ),
        (
            vec![Cfg::TargetOs("os/name".into())],
            "unsupported cfg name",
        ),
        (
            vec![Cfg::TargetArch("arch/name".into())],
            "unsupported cfg name",
        ),
    ] {
        let mut schema = schema();
        schema["free_functions"] = json!(
            predicates
                .into_iter()
                .enumerate()
                .map(|(index, cfg)| {
                    json!({
                        "name": format!("call_{index}"), "ffi_name": format!("ft_call_{index}"),
                        "params": [], "ret": {"return_kind": "void"},
                        "cfg": Cfg::All(vec![Cfg::Not(Box::new(cfg))])
                    })
                })
                .collect::<Vec<_>>()
        );
        let library: Library = serde_json::from_value(schema).unwrap();
        assert!(
            generate(&library, "TEST_H", &Options::default())
                .unwrap_err()
                .contains(expected)
        );
    }

    let mut owner_schema = schema();
    owner_schema["exported_types"] = json!([{
        "name": "Widget", "destroy_ffi_name": "ft_widget_destroy",
        "cfg": Cfg::Feature("foo-bar".into()),
        "methods": [method("run", Some(Cfg::Feature("foo_bar".into())), None)]
    }]);
    let library: Library = serde_json::from_value(owner_schema).unwrap();
    assert!(
        generate(&library, "TEST_H", &Options::default())
            .unwrap_err()
            .contains("FT_CFG_FEATURE_FOO_BAR")
    );

    let mut schema = schema();
    schema["free_functions"] = json!([{
        "name": "with_hyphen", "ffi_name": "ft_with_hyphen", "params": [], "ret": {"return_kind": "void"},
        "cfg": Cfg::Feature("foo-bar".into())
    }]);
    let header = header(schema);
    assert!(header.contains("#if defined(FT_CFG_FEATURE_FOO_BAR)\nvoid ft_with_hyphen(void);"));
}

#[test]
fn constant_predicates_remove_guards_and_disabled_declarations() {
    let mut schema = schema();
    let feature = Cfg::Feature("files".into());
    schema["free_functions"] = json!([
        {"name": "always", "ffi_name": "ft_always", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Any(vec![feature.clone(), Cfg::Not(Box::new(feature.clone()))])},
        {"name": "never", "ffi_name": "ft_never", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::All(vec![feature.clone(), Cfg::Not(Box::new(feature.clone()))])},
        {"name": "conditional", "ffi_name": "ft_conditional", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::All(vec![Cfg::All(vec![]), feature])}
    ]);
    let header = header(schema);
    assert!(header.contains("void ft_always(void);"));
    assert!(!header.contains("ft_never"));
    assert!(header.contains("#if defined(FT_CFG_FEATURE_FILES)\nvoid ft_conditional(void);"));
    assert_eq!(header.matches("FT_CFG_FEATURE_FILES").count(), 1);
    assert!(!header.contains("#if 0\n"));
    assert!(!header.contains("#if 1\n"));
}

#[test]
fn conditional_vtable_slots_keep_reserved_gaps() {
    let mut schema = schema();
    schema["traits"] = json!([processor(
        vec![
            method("optional", Some(Cfg::Feature("files".into())), Some(0)),
            method("never", Some(Cfg::Any(vec![])), Some(2)),
            method("last", None, Some(3)),
        ],
        4
    )]);
    let header = header(schema);
    assert!(header.contains("(*__reserved_1)(void)"));
    assert!(header.contains("(*__reserved_2)(void)"));
    assert!(!header.contains("(*never)"));
    assert!(!header.contains("#if 0\n"));
    assert!(!header.contains("#if 1\n"));

    #[cfg(unix)]
    for (defines, first) in [
        (vec![], "__reserved_0"),
        (vec!["-DFT_CFG_FEATURE_FILES"], "optional"),
    ] {
        let source = format!(
            "{header}\n_Static_assert(FT_VTABLE_LEN(FtProcessorVtable) == 4, \"slot count\");\n_Static_assert(offsetof(FtProcessorVtable, {first}) == offsetof(FtProcessorVtable, drop) + sizeof(void (*)(void)), \"first slot\");\n_Static_assert(offsetof(FtProcessorVtable, last) == offsetof(FtProcessorVtable, drop) + 4 * sizeof(void (*)(void)), \"last slot\");\n"
        );
        let mut arguments = vec!["-fsyntax-only"];
        arguments.extend(defines);
        c_compiler(&source, &arguments);
    }
}

#[test]
fn feature_assumptions_resolve_api_and_preserve_selected_guards() {
    let mut schema = schema();
    schema["free_functions"] = json!([
        {"name": "files", "ffi_name": "ft_files", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Feature("files".into())},
        {"name": "legacy", "ffi_name": "ft_legacy", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Feature("legacy".into())},
        {"name": "wide", "ffi_name": "ft_wide", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Feature("wide".into())},
        {"name": "windows_files", "ffi_name": "ft_windows_files", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::All(vec![Cfg::Feature("files".into()), Cfg::Windows])}
    ]);
    let library: Library = serde_json::from_value(schema).unwrap();
    let output = generate(
        &library,
        "TEST_H",
        &Options {
            features: vec!["files".into()],
            disable_features: vec!["legacy".into()],
            guard_features: vec!["wide".into()],
            unspecified_features: UnspecifiedFeatures::Disabled,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(output.contains("void ft_files(void);"));
    assert!(!output.contains("ft_legacy"));
    assert!(!output.contains("FT_CFG_FEATURE_FILES"));
    assert!(!output.contains("FT_CFG_FEATURE_LEGACY"));
    assert!(output.contains("#if defined(FT_CFG_FEATURE_WIDE)\nvoid ft_wide(void);\n#endif"));
    assert!(output.contains("#if defined(_WIN32)\nvoid ft_windows_files(void);\n#endif"));
}

#[test]
fn unspecified_feature_policy_selects_unlisted_api() {
    let mut schema = schema();
    schema["free_functions"] = json!([
        {"name": "files", "ffi_name": "ft_files", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Feature("files".into())},
        {"name": "without_files", "ffi_name": "ft_without_files", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Not(Box::new(Cfg::Feature("files".into())))}
    ]);
    let library: Library = serde_json::from_value(schema).unwrap();
    let enabled = generate(&library, "TEST_H", &Options::default()).unwrap();
    assert!(enabled.contains("void ft_files(void);"));
    assert!(!enabled.contains("ft_without_files"));
    assert!(!enabled.contains("FT_CFG_FEATURE_FILES"));

    let disabled = generate(
        &library,
        "TEST_H",
        &Options {
            unspecified_features: UnspecifiedFeatures::Disabled,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(!disabled.contains("ft_files("));
    assert!(disabled.contains("void ft_without_files(void);"));
    assert!(!disabled.contains("FT_CFG_FEATURE_FILES"));

    let guarded = generate(
        &library,
        "TEST_H",
        &Options {
            unspecified_features: UnspecifiedFeatures::Guard,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(guarded.contains("void ft_files(void);"));
    assert!(guarded.contains("void ft_without_files(void);"));
    assert_eq!(guarded.matches("FT_CFG_FEATURE_FILES").count(), 2);
}

#[test]
fn platform_assumptions_resolve_exact_os_and_keep_unknown_unix_status() {
    let mut schema = schema();
    schema["free_functions"] = json!([
        {"name": "windows", "ffi_name": "ft_windows", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Windows},
        {"name": "unix", "ffi_name": "ft_unix", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Unix},
        {"name": "windows_os", "ffi_name": "ft_windows_os", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::TargetOs("windows".into())},
        {"name": "linux", "ffi_name": "ft_linux", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::TargetOs("linux".into())},
        {"name": "unknown", "ffi_name": "ft_unknown", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::TargetOs("custom".into())}
    ]);
    let library: Library = serde_json::from_value(schema).unwrap();
    for (os, included, omitted) in [
        (
            "windows",
            vec!["windows", "windows_os"],
            vec!["unix", "linux", "unknown"],
        ),
        (
            "linux",
            vec!["unix", "linux"],
            vec!["windows", "windows_os", "unknown"],
        ),
    ] {
        let output = generate(
            &library,
            "TEST_H",
            &Options {
                cfg: vec![format!("target_os={os}")],
                ..Options::default()
            },
        )
        .unwrap();
        for name in included {
            assert!(
                output.contains(&format!("void ft_{name}(void);")),
                "missing {name} for {os}"
            );
        }
        for name in omitted {
            assert!(
                !output.contains(&format!("ft_{name}(")),
                "included {name} for {os}"
            );
        }
        assert!(!output.contains("#if defined(_WIN32)"));
        assert!(!output.contains("#if (defined(__unix__)"));
        assert!(!output.contains("#if (defined(__linux__)"));
        assert!(!output.contains("FT_CFG_TARGET_OS_"));
    }
    let output = generate(
        &library,
        "TEST_H",
        &Options {
            cfg: vec!["target_os=custom".into()],
            ..Options::default()
        },
    )
    .unwrap();
    assert!(output.contains("void ft_unknown(void);"));
    assert!(!output.contains("ft_windows("));
    assert!(!output.contains("FT_CFG_TARGET_OS_CUSTOM"));
    assert!(
        output
            .contains("#if (defined(__unix__) || defined(__APPLE__))\nvoid ft_unix(void);\n#endif")
    );

    let output = generate(
        &library,
        "TEST_H",
        &Options {
            cfg: vec!["target_os=\"windows\"".into()],
            guard: vec!["windows".into(), "target_os=windows".into()],
            ..Options::default()
        },
    )
    .unwrap();
    // Consecutive declarations under the same guard share one block.
    assert!(output.contains(
        "#if defined(_WIN32)\nvoid ft_windows(void);\n\nvoid ft_windows_os(void);\n#endif"
    ));
    assert_eq!(output.matches("#if defined(_WIN32)").count(), 1);
    assert!(!output.contains("ft_unix("));
}

#[test]
fn target_arch_predicates_use_compiler_macros_and_assumptions() {
    let mut arch_schema = schema();
    arch_schema["free_functions"] = json!([
        {"name": "x86_64", "ffi_name": "ft_x86_64", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::TargetArch("x86_64".into())},
        {"name": "aarch64", "ffi_name": "ft_aarch64", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::TargetArch("aarch64".into())},
        {"name": "not_x86_64", "ffi_name": "ft_not_x86_64", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::Not(Box::new(Cfg::TargetArch("x86_64".into())))},
        {"name": "custom", "ffi_name": "ft_custom", "params": [], "ret": {"return_kind": "void"},
         "cfg": Cfg::TargetArch("custom-arch".into())}
    ]);
    let library: Library = serde_json::from_value(arch_schema).unwrap();

    let guarded = generate(&library, "TEST_H", &Options::default()).unwrap();
    let x86_64_guard = "(defined(__x86_64__) || defined(_M_X64))";
    let aarch64_guard = "(defined(__aarch64__) || defined(_M_ARM64))";
    assert!(guarded.contains(&format!(
        "#if {x86_64_guard}\nvoid ft_x86_64(void);\n#endif"
    )));
    assert!(guarded.contains(&format!(
        "#if {aarch64_guard}\nvoid ft_aarch64(void);\n#endif"
    )));
    assert!(guarded.contains(&format!(
        "#if !({x86_64_guard})\nvoid ft_not_x86_64(void);\n#endif"
    )));
    assert!(
        guarded
            .contains("#if defined(FT_CFG_TARGET_ARCH_CUSTOM_ARCH)\nvoid ft_custom(void);\n#endif")
    );

    for (arch, included, omitted) in [
        (
            "x86_64",
            vec!["x86_64"],
            vec!["aarch64", "not_x86_64", "custom"],
        ),
        (
            "aarch64",
            vec!["aarch64", "not_x86_64"],
            vec!["x86_64", "custom"],
        ),
    ] {
        let output = generate(
            &library,
            "TEST_H",
            &Options {
                cfg: vec![format!("target_arch={arch}")],
                ..Options::default()
            },
        )
        .unwrap();
        for name in included {
            assert!(
                output.contains(&format!("void ft_{name}(void);")),
                "missing {name} for {arch}"
            );
        }
        for name in omitted {
            assert!(
                !output.contains(&format!("ft_{name}(")),
                "included {name} for {arch}"
            );
        }
        assert!(!output.contains("#if (defined(__x86_64__)"));
        assert!(!output.contains("#if (defined(__aarch64__)"));
        assert!(!output.contains("FT_CFG_TARGET_ARCH_"));
    }

    let output = generate(
        &library,
        "TEST_H",
        &Options {
            cfg: vec!["target_arch=x86_64".into()],
            guard: vec!["target_arch=x86_64".into()],
            ..Options::default()
        },
    )
    .unwrap();
    assert!(output.contains(&format!(
        "#if {x86_64_guard}\nvoid ft_x86_64(void);\n#endif"
    )));
    assert!(output.contains(&format!(
        "#if !({x86_64_guard})\nvoid ft_not_x86_64(void);\n#endif"
    )));
    assert!(!output.contains("ft_aarch64("));

    #[cfg(unix)]
    for (arch, defines, expected) in [
        ("x86_64", &["__x86_64__"][..], true),
        ("x86_64", &["_M_X64"], true),
        ("aarch64", &["__aarch64__"], true),
        ("aarch64", &["_M_ARM64"], true),
        ("riscv64", &["__riscv", "__riscv_xlen=64"], true),
        ("riscv64", &["__riscv", "__riscv_xlen=32"], false),
        ("arm", &["__arm__"], true),
        ("arm", &["_M_ARM"], true),
        ("x86", &["__i386__"], true),
        ("x86", &["_M_IX86"], true),
        ("wasm32", &["__wasm32__"], true),
    ] {
        let mut arch_schema = schema();
        arch_schema["free_functions"] = json!([{
            "name": "gated", "ffi_name": "ft_gated", "params": [], "ret": {"return_kind": "void"},
            "cfg": Cfg::TargetArch(arch.into())
        }]);
        let header = header(arch_schema);
        let guard = header
            .lines()
            .take_while(|line| !line.contains("void ft_gated(void);"))
            .last()
            .and_then(|line| line.strip_prefix("#if "))
            .expect("guarded declaration");
        let source = format!("#if {guard}\nenabled\n#else\ndisabled\n#endif\n");
        let mut arguments = vec!["-E", "-P", "-undef"];
        let flags: Vec<String> = defines.iter().map(|define| format!("-D{define}")).collect();
        arguments.extend(flags.iter().map(String::as_str));
        let output = c_compiler(&source, &arguments);
        let expected = if expected { "enabled" } else { "disabled" };
        assert_eq!(output.trim(), expected, "{arch} with {defines:?}: {guard}");
    }
}

#[test]
fn conflicting_or_unsupported_assumptions_return_errors() {
    let library: Library = serde_json::from_value(schema()).unwrap();
    for atoms in [
        vec!["windows", "unix"],
        vec!["target_os=windows", "target_os=linux"],
        vec!["target_arch=x86_64", "target_arch=aarch64"],
        vec!["windows", "target_os=linux"],
        vec!["unix", "target_os=windows"],
    ] {
        let output = generate(
            &library,
            "TEST_H",
            &Options {
                cfg: atoms.into_iter().map(String::from).collect(),
                ..Options::default()
            },
        );
        assert!(
            output
                .unwrap_err()
                .contains("contradictory --cfg assumptions")
        );
    }
    for atom in [
        "target_family=unix",
        "target_pointer_width=64",
        "feature=files",
        "custom",
        "all(unix)",
        "target_os=",
        "target_os=\"windows",
        "target_arch=",
        "target_arch=arch/name",
        "target_arch=\"x86_64",
    ] {
        for guarded in [false, true] {
            let mut options = Options::default();
            if guarded {
                options.guard.push(atom.into());
            } else {
                options.cfg.push(atom.into());
            }
            assert!(
                generate(&library, "TEST_H", &options).is_err(),
                "accepted {atom}"
            );
        }
    }
    for options in [
        Options {
            features: vec!["files".into()],
            disable_features: vec!["files".into()],
            ..Options::default()
        },
        Options {
            features: vec!["files".into()],
            guard_features: vec!["files".into()],
            ..Options::default()
        },
        Options {
            disable_features: vec!["files".into()],
            guard_features: vec!["files".into()],
            ..Options::default()
        },
    ] {
        assert!(
            generate(&library, "TEST_H", &options)
                .unwrap_err()
                .contains("feature `files` appears in")
        );
    }
}

#[cfg(unix)]
fn c_compiler(source: &str, arguments: &[&str]) -> String {
    compiler(["cc", "-std=c11", "-x", "c"], source, arguments)
}

#[cfg(unix)]
fn cpp_compiler(source: &str, arguments: &[&str]) -> String {
    compiler(["c++", "-std=c++17", "-x", "c++"], source, arguments)
}

#[cfg(unix)]
fn compiler([command, standard @ ..]: [&str; 4], source: &str, arguments: &[&str]) -> String {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut child = Command::new(command)
        .args(standard)
        .args(["-Werror", "-"])
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("C compiler");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A slot returning an associated type states the bound's thread-safety
/// requirements, which safe Rust relies on for the returned object.
#[test]
fn associated_returns_state_the_bound_guarantees() {
    let mut schema = schema();
    schema["type_registry"]["i32"] = json!({"kind": {"primitive": {"c_type": "int32_t"}}});
    schema["type_registry"]["Screen"] =
        json!({"kind": {"trait": {"c_name": "FtScreen"}}, "type_tag": 3});
    schema["type_registry"]["Factory"] =
        json!({"kind": {"trait": {"c_name": "FtFactory"}}, "type_tag": 4});
    let screen = json!({
        "name": "Screen", "destroy_ffi_name": "ft_screen_destroy",
        "type_tag_constant": "FT_SCREEN_TYPE_TAG", "vtable_struct_c_name": "FtScreenVtable",
        "wrapper_c_name": "FtVtableScreen", "vtable_struct_name": "ScreenVtable",
        "wrapper_name": "VtableScreen", "thread_safety": {"send": true, "sync": true},
        "methods": [{
            "name": "draw", "receiver": "mut",
            "params": [{"name": "value", "param_kind": "regular", "type": "i32"}],
            "ret": {"return_kind": "value", "type": "i32"}, "ffi_name": "ft_screen_draw",
            "trait_definition": {"index": 0, "has_default": false}
        }],
        "own_method_count": 1, "num_slots": 1
    });
    let factory = json!({
        "name": "Factory", "destroy_ffi_name": "ft_factory_destroy",
        "type_tag_constant": "FT_FACTORY_TYPE_TAG", "vtable_struct_c_name": "FtFactoryVtable",
        "wrapper_c_name": "FtVtableFactory", "vtable_struct_name": "FactoryVtable",
        "wrapper_name": "VtableFactory",
        "associated_types": [{"name": "Instance", "bound": "Screen"}],
        "methods": [{
            "name": "create", "receiver": "mut", "params": [],
            "ret": {"return_kind": "value", "type": "Screen", "associated_type": "Instance"},
            "trait_definition": {"index": 0, "has_default": false}
        }],
        "own_method_count": 1, "num_slots": 1
    });
    schema["traits"] = json!([screen, factory]);
    let header = header(schema);
    assert!(
        header.contains("It must be Send: the library may use and destroy it on another thread."),
        "{header}"
    );
    assert!(
        header.contains("It must be Sync: the library may call it from several threads at once."),
        "{header}"
    );
}

#[test]
fn constants_are_defined_as_typed_literals_and_guarded_by_cfg() {
    let mut schema = schema();
    let constant = |name: &str, value: Value| json!({"name": name, "c_name": format!("FT_{name}"), "value": value});
    let mut gated = constant("GATED", json!({"kind": "bool", "value": true}));
    gated["cfg"] = json!(Cfg::Feature("extras".into()));
    let mut documented = constant(
        "DOC",
        json!({"kind": "uint", "rust_type": "u8", "value": 7}),
    );
    documented["doc"] = json!([" Seven."]);
    schema["constants"] = json!([
        constant(
            "I32_MIN",
            json!({"kind": "int", "rust_type": "i32", "value": i32::MIN})
        ),
        constant(
            "NEG",
            json!({"kind": "int", "rust_type": "i8", "value": -5})
        ),
        constant(
            "I64_MIN",
            json!({"kind": "int", "rust_type": "i64", "value": i64::MIN})
        ),
        constant(
            "U32",
            json!({"kind": "uint", "rust_type": "u32", "value": 5})
        ),
        constant(
            "U64",
            json!({"kind": "uint", "rust_type": "usize", "value": u64::MAX})
        ),
        constant(
            "BIG",
            json!({"kind": "uint", "rust_type": "u64", "value": u64::MAX})
        ),
        constant(
            "F32",
            json!({"kind": "float", "rust_type": "f32", "value": -0.5})
        ),
        constant(
            "F64",
            json!({"kind": "float", "rust_type": "f64", "value": 2.0})
        ),
        constant("TEXT", json!({"kind": "str", "value": "a\"b\\c\n?\u{e9}1"})),
        gated,
        documented,
    ]);
    let header = header(schema);
    for line in [
        "#define FT_I32_MIN (-2147483647 - 1)",
        "#define FT_NEG (-5)",
        "#define FT_I64_MIN (-INT64_C(9223372036854775807) - 1)",
        "#define FT_U32 5U",
        "#define FT_U64 18446744073709551615ULL",
        "#define FT_BIG UINT64_C(18446744073709551615)",
        "#define FT_F32 (-0.5f)",
        "#define FT_F64 2.0",
        "#define FT_TEXT \"a\\\"b\\\\c\\012\\?\\303\\2511\"",
        "#if defined(FT_CFG_FEATURE_EXTRAS)\n#define FT_GATED true\n#endif",
        "/** Seven. */\n#define FT_DOC 7\n",
    ] {
        assert!(header.contains(line), "missing `{line}` in:\n{header}");
    }
}

#[test]
fn constants_that_redefine_header_macros_return_errors() {
    let options = Options::default();
    let constant = |name: &str| {
        json!({"name": name, "c_name": format!("FT_{name}"),
        "value": {"kind": "uint", "rust_type": "u8", "value": 1}})
    };
    for (constants, redefined) in [
        (vec![constant("RESULT_SUCCESS")], "FT_RESULT_SUCCESS"),
        (vec![constant("DUP"), constant("DUP")], "FT_DUP"),
    ] {
        let mut schema = schema();
        schema["constants"] = json!(constants);
        let library: Library = serde_json::from_value(schema).unwrap();
        let error = generate(&library, "TEST_H", &options).unwrap_err();
        assert!(error.contains(&format!("`{redefined}`")), "{error}");
    }
}
