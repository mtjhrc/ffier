fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let workspace_root = std::path::Path::new(&manifest_dir)
        .parent()
        .unwrap()
        .parent()
        .unwrap();

    let lib =
        ffier_test_codegen::load_schema(workspace_root, "ffier-ft.json").expect("test lib schema");
    let out_dir = std::env::var("OUT_DIR").unwrap();
    ffier_test_codegen::write_rust_client(
        &lib,
        std::path::Path::new(&out_dir),
        Some(ffier_test_codegen::use_v1_schema),
    )
    .expect("compat client bindings");

    link_test_lib(workspace_root);
}

/// Link against the test lib cdylib. The cdylib itself is built by the
/// `build` recipe in tests/justfile before any test crate runs.
fn link_test_lib(workspace_root: &std::path::Path) {
    let target_dir = workspace_root.join("target").join("debug");
    println!("cargo:rustc-link-search=native={}", target_dir.display());
    let name = if cfg!(windows) {
        "ffier_test_lib.dll"
    } else {
        "ffier_test_lib"
    };
    println!("cargo:rustc-link-lib=dylib={name}");
}
