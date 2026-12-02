use ffier_schema::{Library, SCHEMA_VERSION};
use serde_json::json;

#[test]
fn schema_requires_metadata_with_only_a_version() {
    let mut schema = json!({
        "prefix": "test",
        "type_registry": {},
        "exported_types": [],
        "errors": [],
        "traits": [],
        "trait_impls": [],
    });
    let read = |schema: &serde_json::Value| Library::from_json(&schema.to_string());

    let missing_metadata = read(&schema).unwrap_err();
    assert!(
        missing_metadata
            .to_string()
            .contains("missing field `metadata`")
    );

    schema["metadata"] = json!({});
    let missing_version = read(&schema).unwrap_err();
    assert!(
        missing_version
            .to_string()
            .contains("missing field `version`")
    );

    schema["metadata"] = json!({"version": SCHEMA_VERSION, "extra": true});
    let unknown_field = read(&schema).unwrap_err();
    assert!(unknown_field.to_string().contains("unknown field `extra`"));

    schema["metadata"] = json!({"version": "0.3.1"});
    let old_version = read(&schema).unwrap_err();
    assert!(
        old_version
            .to_string()
            .contains("unsupported ffier schema version")
    );

    schema["metadata"] = json!({"version": SCHEMA_VERSION});
    let library = read(&schema).unwrap();
    assert_eq!(library.metadata.version, SCHEMA_VERSION);
    assert_eq!(
        serde_json::to_value(library).unwrap()["metadata"],
        schema["metadata"]
    );
}
