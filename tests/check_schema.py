#!/usr/bin/env python3

import argparse
import json
from pathlib import Path


EXPECTED_NAMES = (
    "OptionalWidget",
    "OptionalWorker",
    "OptionalMode",
    "OptionalFlags",
    "ft_optional_apply",
    "ft_optional_mode_name",
    "ft_optional_merge_flags",
)

SCHEMA_SECTIONS = (
    "exported_types",
    "traits",
    "trait_impls",
    "enum_constants",
    "bitflags_constants",
    "free_functions",
)


def check_schema(schema_path: Path) -> None:
    schema = json.loads(schema_path.read_text(encoding="utf-8"))
    assert schema["metadata"] == {"version": "0.4.0"}
    schema_text = json.dumps(schema)

    lifetimes = schema["type_registry"]
    assert lifetimes["CovariantText"]["lifetime_params"] == [
        {"name": "a", "variance": "covariant"}
    ]
    assert lifetimes["MixedVariance"]["lifetime_params"] == [
        {"name": "a", "variance": "covariant"},
        {"name": "b", "variance": "contravariant"},
        {"name": "c", "variance": "invariant"},
        {"name": "d", "variance": "covariant"},
    ]

    traits = {trait["name"]: trait for trait in schema["traits"]}
    expected_slots = {"EmptyTrait": 0, "RetiredTrait": 3, "Processor": 2, "Fruit": 4}
    for name, count in expected_slots.items():
        if traits[name]["num_slots"] != count:
            raise AssertionError(f"{name}: expected {count} virtual method slots")
    if any("max_vtable_slot" in trait for trait in traits.values()):
        raise AssertionError("trait schema must store slot counts, not highest indices")

    error = next(item for item in schema["errors"] if item["name"] == "TestError")
    variants = {v["name"]: v for v in error["variants"]}
    assert variants["CustomMessage"]["data"] == {"kind": "fieldless"}
    assert variants["InvalidInput"]["data"] == {"kind": "tuple", "fields": []}
    assert variants["Fatal"]["data"] == {
        "kind": "tuple", "fields": [{"kind": "opaque"}]
    }
    assert variants["OpaqueUnit"]["data"] == {
        "kind": "tuple", "fields": [{"kind": "opaque"}]
    }
    mixed = variants["MixedError"]["data"]
    assert mixed["kind"] == "tuple"
    assert [f["kind"] for f in mixed["fields"]] == ["typed", "opaque", "typed"]
    assert mixed["fields"][0]["type_ref"]["type"] == "i32"
    assert mixed["fields"][2]["type_ref"]["type"] == "u64"
    for name, type_name in [("NotFound", "str"), ("NumericError", "i32")]:
        data = variants[name]["data"]
        assert data["kind"] == "tuple"
        assert len(data["fields"]) == 1
        assert data["fields"][0]["kind"] == "typed"
        assert data["fields"][0]["type_ref"]["type"] == type_name
    assert all("constructible" not in v and "is_unit" not in v for v in error["variants"])

    widget = next(item for item in schema["exported_types"] if item["name"] == "Widget")
    methods = {method["name"]: method for method in widget["methods"]}
    for name in ["view", "view_mut", "replace_view", "name_bytes", "replace_foreign_borrowed"]:
        assert methods[name]["receiver_lifetime"] == "a"
        assert methods[name]["method_lifetimes"] == ["a"]
    assert "receiver_lifetime" not in methods["new"]
    assert "receiver_lifetime" not in methods["name"]
    foreign = next(p for p in methods["replace_foreign_borrowed"]["params"] if p["name"] == "value")
    assert foreign["type_args"] == ["a"]
    assert foreign["ref_kind"] == "mut"
    processor = next(item for item in schema["traits"] if item["name"] == "Processor")
    name = next(method for method in processor["methods"] if method["name"] == "name")
    assert name["receiver_lifetime"] == "a"
    assert name["ret"]["ref_lifetime"] == "a"
    receiver_defaults = next(
        item for item in schema["traits"] if item["name"] == "ReceiverDefaults"
    )
    assert receiver_defaults["num_slots"] == 6
    choose = next(
        method for method in receiver_defaults["methods"] if method["name"] == "choose"
    )
    assert choose["receiver_lifetime"] == "a"
    assert choose["method_lifetimes"] == ["a"]
    choose_elided = next(
        method for method in receiver_defaults["methods"] if method["name"] == "choose_elided"
    )
    assert "receiver_lifetime" not in choose_elided

    missing_names = [name for name in EXPECTED_NAMES if name not in schema_text]
    if missing_names:
        raise AssertionError(
            f"cfg-gated items missing from schema: {missing_names}"
        )

    constants = {item["name"]: item for item in schema["constants"]}
    assert constants["MAX_WIDGETS"] == {
        "name": "MAX_WIDGETS",
        "c_name": "FT_MAX_WIDGETS",
        "doc": [" Largest widget count."],
        "value": {"kind": "uint", "rust_type": "u32", "value": 64},
    }
    assert constants["MIN_TEMPERATURE"]["doc"] == [
        " Lowest temperature in kelvin offset.",
        " Used by the thermostat tests.",
    ]
    assert constants["MIN_TEMPERATURE"]["value"] == {
        "kind": "int", "rust_type": "i32", "value": -273
    }
    assert constants["BIG_LIMIT"]["value"]["value"] == 2**64 - 1
    assert constants["I64_FLOOR"]["value"]["value"] == -(2**63)
    assert constants["HALF"]["value"] == {"kind": "float", "rust_type": "f32", "value": -0.5}
    assert constants["REEXPORTED_LIMIT"]["c_name"] == "FT_REEXPORTED_LIMIT"
    assert constants["UNIT_SCALE"]["value"] == {
        "kind": "float", "rust_type": "f64", "value": 1.0
    }
    assert constants["MAX_SAFE_INTEGER"]["value"]["value"] == 9007199254740991.0
    assert constants["OPTIONAL_LIMIT"]["cfg"] == {"kind": "feature", "value": "optional-entry"}
    assert constants["VERBOSE_BY_DEFAULT"]["value"] == {"kind": "bool", "value": True}
    assert constants["GREETING"]["value"] == {
        "kind": "str", "value": 'hello "ffier"\n\\ \u00e9? 12'
    }

    all_items = [
        item
        for section in SCHEMA_SECTIONS
        for item in schema.get(section, [])
    ]
    cfg_items = [item for item in all_items if item.get("cfg")]
    if len(cfg_items) < 8:
        raise AssertionError(f"expected >=8 cfg-gated items, got {len(cfg_items)}")
    assert all(isinstance(item["cfg"], dict) for item in cfg_items)
    assert all("kind" in item["cfg"] for item in cfg_items)

    def method_param(owner: str, name: str) -> dict:
        item = next(item for item in schema["exported_types"] if item["name"] == owner)
        return next(method for method in item["methods"] if method["name"] == name)["params"][0]

    assert method_param("RetainedFruit", "new_static")["lifetime_bounds"] == ["static"]
    assert method_param("RetainedFruit", "new_dynamic")["lifetime_bounds"] == ["a"]
    snapshot = method_param("View", "snapshot_count")
    assert snapshot["type_args"] == ["a"]
    assert snapshot["lifetime_bounds"] == ["b"]
    assert method_param("RetainedFruit", "borrowed_value")["ref_kind"] == "shared"
    assert method_param("RetainedFruit", "borrowed_value_dynamic")["ref_lifetime"] == "_"
    borrowed_source = next(
        item for item in schema["free_functions"] if item["name"] == "borrowed_source_next_sequence"
    )
    assert borrowed_source["params"][0]["ref_kind"] == "mut"
    retain = next(item for item in schema["free_functions"] if item["name"] == "retain_fruit")
    assert retain["lifetimes"] == ["a"]
    assert retain["ret"]["type_args"] == ["a"]

    def guarantees(section: str, name: str) -> dict:
        item = next(item for item in schema[section] if item["name"] == name)
        return item.get("thread_safety", {})

    assert guarantees("exported_types", "Widget") == {"send": True, "sync": True}
    assert guarantees("exported_types", "View") == {"send": True, "sync": True}
    assert guarantees("exported_types", "SendCounter") == {"send": True}
    assert guarantees("exported_types", "SyncCounter") == {"sync": True}

    attach = traits["AttachDevice"]
    assert attach["no_vtable"]
    assert attach["num_slots"] == 0
    assert attach["methods"] == []
    assert attach["thread_safety"] == {"send": True}
    assert guarantees("exported_types", "AttachItem") == {"send": True}
    implementation = next(
        item for item in schema["trait_impls"] if item["trait_name"] == "AttachDevice"
    )
    assert implementation["methods"] == []
    assert implementation["trait_lifetime_args"] == ["a"]
    assert "AttachContext" not in schema_text and "Requirements" not in schema_text
    attach_fn = next(
        item for item in schema["free_functions"] if item["name"] == "attach_device"
    )
    assert attach_fn["params"][0]["type_args"] == ["a"]
    assert attach_fn["params"][0]["lifetime_bounds"] == ["a"]
    assert guarantees("exported_types", "BackendWorker") == {"send": True}
    assert guarantees("exported_types", "Gadget") == {}
    assert guarantees("traits", "SendBackend") == {"send": True}
    assert guarantees("traits", "SyncBackend") == {"sync": True}
    assert guarantees("traits", "ThreadBackend") == {"send": True, "sync": True}
    assert guarantees("traits", "Fruit") == {}

    factory = traits["ScreenFactory"]
    # `Overlay` is declared under #[cfg(any())]: present, and gated off.
    never = {"kind": "any", "value": []}
    assert factory["associated_types"] == [
        {"name": "Instance", "bound": "Screen"},
        {"name": "Overlay", "bound": "Screen", "cfg": never},
        {"name": "Layer", "bound": "Screen", "requires_static": True, "cfg": never},
        {"name": "Stacked", "bound": "Layered", "cfg": never},
    ]
    factory_methods = {method["name"]: method for method in factory["methods"]}
    instance = {"type": "Screen", "associated_type": "Instance"}
    assert factory_methods["create"]["ret"]["ok"] == instance
    assert factory_methods["create"]["ret"]["c_convention"] == "handle_or_null"
    assert factory_methods["primary"]["ret"] == {"return_kind": "value", **instance}
    # No Rust caller can receive an associated type through trait dispatch.
    assert "ffi_name" not in factory_methods["create"]
    assert "ffi_name" not in factory_methods["primary"]
    assert factory_methods["screen_count"]["ffi_name"] == "ft_screen_factory_screen_count"
    board = next(
        item
        for item in schema["trait_impls"]
        if item["trait_name"] == "ScreenFactory" and item["struct_name"] == "Board"
    )
    assert board["associated_types"] == [
        {"name": "Instance", "type": "Panel"},
        {"name": "Overlay", "type": "Panel", "cfg": never},
    ]
    mirror = next(
        item
        for item in schema["trait_impls"]
        if item["trait_name"] == "ScreenFactory" and item["struct_name"] == "Mirror"
    )
    # `type Instance = Self` names the implementing type.
    assert mirror["associated_types"] == [{"name": "Instance", "type": "Mirror"}]
    board_create = next(method for method in board["methods"] if method["name"] == "create")
    assert board_create["ret"]["ok"] == {"type": "Panel"}


def main() -> None:
    parser = argparse.ArgumentParser(description="Validate generated ffier schema")
    parser.add_argument("schema", type=Path)
    args = parser.parse_args()
    check_schema(args.schema)


if __name__ == "__main__":
    main()
