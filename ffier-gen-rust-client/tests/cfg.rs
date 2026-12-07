use ffier_gen_rust_client::generate;
use ffier_schema::{CResultConvention, Cfg, Library, ParamType, Return, SCHEMA_VERSION, TypeRef};
use serde_json::{Value, json};

fn method(name: &str, cfg: Option<Cfg>, windows_param: bool, index: Option<usize>) -> Value {
    let params = if windows_param {
        vec![json!({
            "name": "resource", "param_kind": "regular", "type": "BorrowedHandle", "type_args": ["_"]
        })]
    } else {
        vec![]
    };
    let mut method = json!({
        "name": name, "ffi_name": format!("probe_widget_{name}"),
        "receiver": "ref", "params": params,
        "ret": {"return_kind": "value", "type": "i32"}, "cfg": cfg
    });
    if let Some(index) = index {
        method["trait_definition"] = json!({"index": index, "has_default": false});
    }
    method
}

fn callback(name: &str, methods: Vec<Value>, cfg: Option<Cfg>, num_slots: usize) -> Value {
    json!({
        "name": name, "destroy_ffi_name": format!("probe_{name}_destroy"),
        "type_tag_constant": format!("PROBE_{name}_TYPE_TAG"),
        "vtable_struct_c_name": format!("Probe{name}Vtable"),
        "wrapper_c_name": format!("ProbeVtable{name}"),
        "vtable_struct_name": format!("{name}Vtable"), "wrapper_name": format!("Vtable{name}"),
        "own_method_count": methods.len(), "methods": methods, "num_slots": num_slots, "cfg": cfg
    })
}

fn schema() -> Library {
    let optional = Cfg::Feature("optional".into());
    let mut windows_owner_method = method("owner_call", Some(optional.clone()), true, None);
    windows_owner_method["ffi_name"] = json!("probe_windows_owner_call");
    let mut windows_callback_method = method("owner_hook", None, true, Some(0));
    windows_callback_method["ffi_name"] = json!("probe_windows_callback_hook");
    let mut callback_methods = vec![
        method("windows_hook", Some(Cfg::Windows), true, Some(0)),
        method("optional_hook", Some(optional.clone()), false, Some(1)),
        method("last_hook", None, false, Some(3)),
    ];
    callback_methods[0]["trait_definition"]["has_default"] = json!(true);
    let impl_methods: Vec<_> = callback_methods
        .iter()
        .filter(|method| method["name"] != "windows_hook")
        .cloned()
        .map(|mut method| {
            method.as_object_mut().unwrap().remove("trait_definition");
            let name = method["name"].as_str().unwrap();
            method["ffi_name"] = json!(format!("probe_widget_callback_{name}"));
            method
        })
        .collect();
    serde_json::from_value(json!({
        "metadata": {"version": SCHEMA_VERSION},
        "prefix": "probe",
        "type_registry": {
            "i32": {"kind": {"primitive": {"c_type": "int32_t"}}},
            "str": {"kind": {"string": {"c_name": "ProbeStr"}}, "bless": "str"},
            "*mut core::ffi::c_void": {"kind": {"primitive": {"c_type": "void*"}}},
            "BorrowedHandle": {
                "kind": {"alias": {"alias_of": "*mut core::ffi::c_void"}},
                "bless": "borrowed_handle", "lifetime_params": [{"name": "handle"}]
            },
            "Widget": {"kind": {"handle": {"c_name": "ProbeWidget"}}, "type_tag": 1},
            "WindowsOwner": {"kind": {"handle": {"c_name": "ProbeWindowsOwner"}}, "type_tag": 2},
            "Callback": {"kind": {"trait": {"c_name": "ProbeCallback"}}, "type_tag": 3},
            "WindowsCallback": {"kind": {"trait": {"c_name": "ProbeWindowsCallback"}}, "type_tag": 4}
        },
        "exported_types": [
            {"name": "Widget", "destroy_ffi_name": "probe_widget_destroy",
             "methods": [
                method("windows_only", Some(Cfg::Windows), true, None),
                method("optional", Some(optional.clone()), false, None),
                method("mixed", Some(Cfg::All(vec![Cfg::Windows, optional])), true, None)
             ]},
            {"name": "WindowsOwner", "destroy_ffi_name": "probe_windows_owner_destroy",
             "cfg": Cfg::Windows, "methods": [windows_owner_method]}
        ],
        "errors": [],
        "traits": [
            callback("Callback", callback_methods, None, 4),
            callback("WindowsCallback", vec![windows_callback_method], Some(Cfg::Windows), 1)
        ],
        "trait_impls": [{"trait_name": "Callback", "struct_name": "Widget", "methods": impl_methods}],
        "free_functions": [{
            "name": "windows_free", "ffi_name": "probe_windows_free",
            "cfg": Cfg::TargetOs("windows".into()),
            "params": [{"name": "resource", "param_kind": "regular", "type": "BorrowedHandle", "type_args": ["_"]}],
            "ret": {"return_kind": "void"}
        }]
    }))
    .unwrap()
}

#[test]
fn rejects_incompatible_schema_versions() {
    let mut library = schema();
    for version in ["0.3.1", "99.0.0"] {
        library.metadata.version = version.into();
        let error = generate(&library).unwrap_err();
        assert!(error.contains(version), "{error}");
        assert!(error.contains(SCHEMA_VERSION), "{error}");
    }
}

#[test]
fn raw_bindings_and_loading_have_separate_namespaces() {
    let source = generate(&schema()).unwrap();
    let (api, modules) = source.split_once("\npub mod ffi {").unwrap();
    let (raw, loader) = modules.split_once("\npub mod ffier {").unwrap();

    assert!(api.contains("pub fn windows_free("));
    assert!(!api.contains("fn probe_windows_free("));
    assert!(raw.contains("pub fn probe_windows_free("));
    assert!(raw.contains("pub unsafe fn probe_windows_free("));
    assert!(raw.contains("pub struct CallbackVtable"));
    assert!(raw.contains("::ffier_rt::FfiType"));
    assert!(!raw.contains("pub enum Symbol"));
    assert!(loader.contains("pub enum Symbol"));
    assert!(loader.contains("pub fn require("));
}

#[test]
fn platform_wrappers_keep_platform_guards_in_dynamic_clients() {
    let source = generate(&schema()).unwrap();
    assert!(source.contains("#[cfg(windows)]\npub struct WindowsOwner"));
    assert!(source.contains("#[cfg(windows)]\npub trait WindowsCallback"));
}

/// A string the library allocated crosses as `ffier::OwnedStr`, which frees it
/// through the library: the client never rebuilds a `Box<str>` its own
/// allocator would free.
#[test]
fn owned_strings_cross_as_library_wrappers_in_gated_signatures() {
    type Change = fn(&mut Library, TypeRef);

    let baseline = schema();
    let uses = |source: &str| source.matches("ffier::OwnedStr").count();
    let baseline_uses = uses(&generate(&baseline).unwrap());
    let owned: TypeRef = serde_json::from_value(json!({"type": "str", "owned": true})).unwrap();
    let check = |label: &str, library: &Library| {
        let source = generate(library).unwrap();
        assert!(
            uses(&source) > baseline_uses,
            "{label} does not use ffier::OwnedStr"
        );
        assert!(!source.contains("Box<str>"), "{label} still emits Box<str>");
        assert!(
            !source.contains("compile_error!(\"ffier: an "),
            "{label} is rejected"
        );
        assert!(source.contains("#[cfg(target_os = \"windows\")]\npub fn windows_free("));
        assert!(source.contains("#[cfg(windows)]\npub trait WindowsCallback"));
    };

    let cases: [(&str, Change); 4] = [
        ("library parameter", |lib, ty| {
            lib.free_functions[0].params[0].param_type = ParamType::Regular(ty);
        }),
        ("library return", |lib, ty| {
            lib.free_functions[0].ret = Return::Value(ty);
        }),
        ("callback parameter", |lib, ty| {
            lib.traits[1].methods[0].params[0].param_type = ParamType::Regular(ty);
        }),
        ("callback return", |lib, ty| {
            lib.traits[1].methods[0].ret = Return::Value(ty);
        }),
    ];
    for (label, change) in cases {
        let mut library = baseline.clone();
        change(&mut library, owned.clone());
        check(label, &library);
    }

    let fallible = |optional, c_convention| {
        let mut library = baseline.clone();
        library.free_functions[0].ret = Return::Result {
            ok: Some(TypeRef {
                optional,
                ..owned.clone()
            }),
            err_type: "ProbeError".into(),
            c_convention,
        };
        library
    };
    check(
        "fallible return",
        &fallible(false, CResultConvention::OutParam),
    );
    // `Option<ffier::OwnedStr>` has no conversion: reject it by name.
    let source = generate(&fallible(true, CResultConvention::OptionalValueOutParam)).unwrap();
    assert!(source.contains("ffier: an optional owned string or path is unsupported"));
    assert!(!source.contains("Box<str>"));
}

#[test]
fn constants_are_emitted_as_gated_rust_consts() {
    let mut library = schema();
    library.constants = serde_json::from_value(json!([
        {"name": "LIMIT", "c_name": "PROBE_LIMIT", "doc": [" Upper bound."],
         "value": {"kind": "uint", "rust_type": "u32", "value": 8}},
        {"name": "FLOOR", "c_name": "PROBE_FLOOR",
         "value": {"kind": "int", "rust_type": "i64", "value": -3}},
        {"name": "SCALE", "c_name": "PROBE_SCALE",
         "value": {"kind": "float", "rust_type": "f32", "value": 0.1f32 as f64}},
        {"name": "TEXT", "c_name": "PROBE_TEXT", "value": {"kind": "str", "value": "a\"\n\u{e9}"}},
        {"name": "ON", "c_name": "PROBE_ON", "value": {"kind": "bool", "value": true},
         "cfg": Cfg::Feature("optional".into())},
    ]))
    .unwrap();
    let source = generate(&library).unwrap();
    for line in [
        "#[doc = \" Upper bound.\"]\npub const LIMIT: u32 = 8;",
        "pub const FLOOR: i64 = -3;",
        "pub const SCALE: f32 = 0.1;",
        "pub const TEXT: &str = \"a\\\"\\n\u{e9}\";",
    ] {
        assert!(source.contains(line), "missing `{line}`");
    }
    let before_on = source.split("pub const ON: bool = true;").next().unwrap();
    let attr = before_on.trim_end().lines().last().unwrap();
    assert!(
        attr.starts_with("#[cfg(") && attr.contains("optional"),
        "ON is not gated: `{attr}`"
    );
}
