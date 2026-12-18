//! C header generator from ffier JSON schema.
//!
//! Reads a `ffier-{prefix}.json` and produces a complete C header with:
//! - Handle typedefs for types, errors, and traits
//! - Shared type infrastructure (Str, Bytes, Path, Result, macros)
//! - Error code `#define`s
//! - Function declarations with doc comments
//! - Destroy functions
//! - Trait impl bridge functions
//! - Self-dispatch functions for exported traits
//! - Error handle functions
//! - Utility functions (result_name, result_message)

mod cfg;

use std::collections::{HashMap, HashSet};

use cfg::Header;
pub use cfg::UnspecifiedFeatures;

use ffier_schema::{
    AbiOutParam, AbiReturn, Blessing, CResultConvention, Cfg, ConstValue, EnumType, ErrorType,
    ExportedType, FreeFunction, ImplementableTrait, Library, Method, Param, ParamType, Receiver,
    RefKind, Return, TraitImpl, TypeRef,
};

/// Options controlling C header generation.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct Options {
    /// Emit `typedef RET (*name_fn)(PARAMS);` for every function declaration.
    /// Useful for consumers that `dlopen`/`dlsym` at runtime.
    #[arg(long)]
    pub fn_typedefs: bool,

    /// Assume Cargo features enabled; repeatable or comma-separated.
    #[arg(long, value_delimiter = ',', value_name = "FEATURE")]
    pub features: Vec<String>,

    /// Assume Cargo features disabled; repeatable or comma-separated.
    #[arg(long, value_delimiter = ',', value_name = "FEATURE")]
    pub disable_features: Vec<String>,

    /// Keep feature guards for consumers; repeatable or comma-separated.
    #[arg(long, value_delimiter = ',', value_name = "FEATURE")]
    pub guard_features: Vec<String>,

    /// Treatment of unlisted features. Explicitly select features that change ABI.
    #[arg(long, value_enum, default_value_t = UnspecifiedFeatures::Enabled)]
    pub unspecified_features: UnspecifiedFeatures,

    /// Assume windows, unix, target_os=VALUE, or target_arch=VALUE; repeatable.
    #[arg(long = "cfg", value_name = "PREDICATE")]
    pub cfg: Vec<String>,

    /// Keep platform predicates guarded, including predicates implied by --cfg.
    /// Accepts windows, unix, target_os=VALUE, or target_arch=VALUE; repeatable.
    #[arg(long, value_name = "PREDICATE")]
    pub guard: Vec<String>,
}

/// Generate a C header string from a library schema.
///
/// Returns an error for an incompatible schema version, unsupported predicates,
/// or conflicting assumptions.
pub fn generate(lib: &Library, guard: &str, opts: &Options) -> Result<String, String> {
    lib.validate_version()?;
    cfg::validate_library(lib, guard)?;
    let assumptions = cfg::Assumptions::new(&lib.prefix, opts)?;
    let mut out = Header::default();
    let fn_pfx = format!("{}_", lib.prefix);

    // Header guard + includes
    out.push_str(&format!("#ifndef {guard}\n"));
    out.push_str(&format!("#define {guard}\n\n"));
    out.push_str("#include <stddef.h>\n");
    out.push_str("#include <stdint.h>\n");
    out.push_str("#include <stdbool.h>\n");
    out.push_str("#include <string.h>\n");
    out.push_str("#if defined(__APPLE__)\n#include <TargetConditionals.h>\n#endif\n");
    out.push_str("#ifndef _WIN32\n#include <sys/types.h>\n#else\n");
    // Include Winsock 2 before windows.h can pull in Winsock 1.
    if lib.blessed(Blessing::RawSocket).is_some() {
        out.push_str("#include <winsock2.h>\n");
    }
    // The schema keeps `RawHandle` only when a declaration passes a `HANDLE`.
    if lib.blessed(Blessing::RawHandle).is_some() {
        out.push_str("#include <windows.h>\n");
    }
    // TODO: avoid defining names without a library prefix.
    out.push_str("#define ssize_t intptr_t\n#endif\n");
    out.push('\n');
    // C++ callers see the declarations with C linkage.
    out.push_str("#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");

    // Handle typedefs — error types first.
    for err in &lib.errors {
        let c_name = lib.c_type_of(&err.name);
        out.push_str(&format!("typedef void* {};\n", c_name));
    }
    for ty in &lib.exported_types {
        let c_name = lib.c_type_of(&ty.name);
        out.push_str(&format!("typedef void* {};\n", c_name));
    }

    // Trait typedefs with implementor lists
    emit_trait_typedefs(&mut out, lib);

    // Foreign handle typedefs
    for entry in lib.type_registry.values() {
        if let ffier_schema::TypeKind::ForeignHandle { c_name, .. } = &entry.kind {
            out.push_str(&format!("typedef void* {c_name};\n"));
        }
    }
    out.push('\n');

    // Shared types — use primitives_prefix for type names and guards
    let prim_pfx = lib.primitives_prefix();
    let prim_upper_pfx = format!("{}_", prim_pfx.to_ascii_uppercase());
    emit_shared_types(&mut out, &prim_upper_pfx, &fn_pfx, lib, opts);

    emit_value_structs(&mut out, lib, &assumptions);

    // Enum constant sections
    for en in &lib.enum_constants {
        cfg::block(&mut out, &assumptions, en.cfg.as_ref(), |out| {
            emit_enum_section(out, en)
        });
    }

    // Bitflags constant sections (same format as enum constants)
    for bf in &lib.bitflags_constants {
        cfg::block(&mut out, &assumptions, bf.cfg.as_ref(), |out| {
            emit_enum_section(out, bf)
        });
    }

    emit_constants(&mut out, lib, &assumptions);

    // Error sections
    for err in &lib.errors {
        emit_error_section(&mut out, err, lib);
    }

    // Type sections (exported methods + destroy)
    for ty in &lib.exported_types {
        cfg::block(&mut out, &assumptions, ty.cfg.as_ref(), |out| {
            emit_type_section(out, ty, lib, opts, &assumptions)
        });
    }

    // Implementable traits: vtable struct + dispatch functions
    for tr in &lib.traits {
        cfg::block(&mut out, &assumptions, tr.cfg.as_ref(), |out| {
            if !tr.no_vtable {
                emit_vtable_section(out, tr, lib, &assumptions);
            }
            emit_dispatch_section(out, tr, lib, opts, &assumptions);
        });
    }

    // Trait impl bridge functions
    for ti in &lib.trait_impls {
        cfg::block(&mut out, &assumptions, ti.cfg.as_ref(), |out| {
            emit_trait_impl_section(out, ti, lib, opts, &assumptions)
        });
    }

    // Free functions
    if !lib.free_functions.is_empty() {
        emit_free_functions(&mut out, &lib.free_functions, lib, opts, &assumptions);
    }

    // Utility functions
    emit_utility_functions(&mut out, &fn_pfx, lib, opts);

    out.push_str("\n#ifdef __cplusplus\n}\n#endif\n\n");
    out.push_str(&format!("#endif /* {guard} */\n"));
    Ok(out.finish())
}

/// Emit fixed-layout value structs, dependencies first so nested structs are
/// already defined when they're used as inline fields.
fn emit_value_structs(out: &mut Header, lib: &Library, assumptions: &cfg::Assumptions) {
    let ordered = lib.value_structs_in_dependency_order();
    if ordered.is_empty() {
        return;
    }
    out.push_str("/* Fixed-layout value structs */\n");
    for value in ordered {
        cfg::block(out, assumptions, value.cfg.as_ref(), |out| {
            out.push_str("typedef struct {\n");
            let mut names = CNames::new(&[]);
            for field in &value.fields {
                out.push_str(&format!(
                    "    {};\n",
                    lib.c_field_declarator(&field.type_ref, &names.of(&field.name))
                ));
            }
            out.push_str(&format!("}} {};\n\n", value.c_name));
        });
    }
}

/// Generate a C header from a JSON file path.
pub fn generate_from_file(
    json_path: &str,
    guard: &str,
    opts: &Options,
) -> Result<String, Box<dyn std::error::Error>> {
    let json = std::fs::read_to_string(json_path)?;
    let lib = Library::from_json(&json)?;
    Ok(generate(&lib, guard, opts)?)
}

// ---------------------------------------------------------------------------
// Shared types
// ---------------------------------------------------------------------------

/// Emit shared primitive type definitions.
///
/// `prim_upper_pfx` is derived from `primitives_prefix` (e.g. `"KRUN_"`).
/// `fn_pfx` is derived from the library prefix (e.g. `"krun_init_"`) and
/// is used for `str_free` — that function routes through a library-specific
/// allocator and must NOT share the primitives prefix.
///
/// Each primitive type definition is guarded by `#ifndef` so that when
/// multiple headers share the same `primitives_prefix`, whichever is
/// included first defines the types.
fn emit_shared_types(
    out: &mut Header,
    prim_upper_pfx: &str,
    fn_pfx: &str,
    lib: &Library,
    opts: &Options,
) {
    use ffier_schema::Blessing;
    let result_c = blessed_c_type(lib, Blessing::Result);
    let str_c = blessed_c_type(lib, Blessing::Str);
    let bytes_c = try_blessed_c_type(lib, Blessing::Bytes);
    let path_c = try_blessed_c_type(lib, Blessing::Path);
    let vtable_handle_c = blessed_c_type(lib, Blessing::VtableHandle);
    let result_success = format!("{prim_upper_pfx}RESULT_SUCCESS");
    let str_macro = format!("{prim_upper_pfx}STR");

    // Guard: all primitive typedefs share one guard keyed to the primitives prefix
    let prim_guard = format!("{prim_upper_pfx}PRIMITIVES_DEFINED");
    out.push_str(&format!("#ifndef {prim_guard}\n"));
    out.push_str(&format!("#define {prim_guard}\n\n"));

    // FIXME: The struct layouts are still hardcoded. The type registry
    // carries the C type names but not field layouts. These should be
    // driven by the schema — e.g. TypeKind::Struct { fields: [...] }
    // — so generators don't need to hardcode ABI details.
    // Object — generic handle type, any concrete handle can be used where
    // FtObject is expected.
    let object_c = blessed_c_type(lib, Blessing::Object);
    let all_handles: Vec<&str> = lib
        .errors
        .iter()
        .map(|e| lib.c_type_of(&e.name))
        .chain(lib.exported_types.iter().map(|t| lib.c_type_of(&t.name)))
        .collect();
    let handles_list = all_handles.join(" | ");
    out.push_str(&format!(
        "typedef void* {object_c}; /* {handles_list} */\n\n"
    ));

    out.push_str(&format!("typedef uint64_t {result_c};\n"));
    out.push_str(&format!("#define {result_success} 0\n\n"));
    out.push_str("/* Caller must ensure data is valid UTF-8 */\n");
    out.push_str("typedef struct {\n");
    out.push_str("    const char* data;\n");
    out.push_str("    size_t len;\n");
    out.push_str(&format!("}} {str_c};\n\n"));
    if let Some(bytes_c) = &bytes_c {
        out.push_str("typedef struct {\n");
        out.push_str("    const uint8_t* data;\n");
        out.push_str("    size_t len;\n");
        out.push_str(&format!("}} {bytes_c};\n\n"));
        out.push_str("/* Writable initialized bytes.\n");
        out.push_str(
            " * For nonempty buffers, data must be non-null and valid for reads and writes.\n",
        );
        out.push_str(
            " * Keep the buffer valid and exclusively accessible for the call and for every\n",
        );
        out.push_str(
            " * active Rust borrow, including any borrow returned or retained by the API.\n",
        );
        out.push_str(" * A zero-length buffer may have a null data pointer. */\n");
        out.push_str("typedef struct {\n");
        out.push_str("    uint8_t* data;\n");
        out.push_str("    size_t len;\n");
        out.push_str(&format!("}} {bytes_c}Mut;\n\n"));
        if let Some(path_c) = &path_c {
            out.push_str("/* OS path, passed as OsStr's internal byte representation;\n");
            out.push_str(" * UTF-8 is valid everywhere and is not re-validated.\n");
            out.push_str(" * Windows: WTF-8 (a superset of UTF-8).\n");
            out.push_str(" * macOS: UTF-8, which is what the OS resolves.\n");
            out.push_str(" * Linux and other Unixes: arbitrary bytes except NUL. */\n");
            out.push_str(&format!("typedef {bytes_c} {path_c};\n\n"));
        }
    } else if let Some(path_c) = &path_c {
        out.push_str("/* OS path, passed as OsStr's internal byte representation;\n");
        out.push_str(" * UTF-8 is valid everywhere and is not re-validated.\n");
        out.push_str(" * Windows: WTF-8 (a superset of UTF-8).\n");
        out.push_str(" * macOS: UTF-8, which is what the OS resolves.\n");
        out.push_str(" * Linux and other Unixes: arbitrary bytes except NUL. */\n");
        out.push_str("typedef struct {\n");
        out.push_str("    const uint8_t* data;\n");
        out.push_str("    size_t len;\n");
        out.push_str(&format!("}} {path_c};\n\n"));
    }
    out.push_str(&format!(
        "#define {str_macro}(s) (({str_c}){{ .data = (s), .len = (s) ? strlen(s) : 0 }})\n"
    ));
    if let Some(bytes_c) = &bytes_c {
        let bytes_macro = format!("{prim_upper_pfx}BYTES");
        out.push_str("#if defined(__GNUC__)\n");
        out.push_str(&format!("#define {bytes_macro}(arr) ({{ \\\n"));
        out.push_str("    _Static_assert( \\\n");
        out.push_str("        !__builtin_types_compatible_p(typeof(arr), typeof(&(arr)[0])), \\\n");
        out.push_str(&format!(
            "        \"{bytes_macro}() requires an array, not a pointer\"); \\\n"
        ));
        out.push_str(&format!(
            "    (({bytes_c}){{ .data = (const uint8_t*)(arr), .len = sizeof(arr) }}); \\\n"
        ));
        out.push_str("})\n");
        out.push_str("#else\n");
        out.push_str(&format!("#define {bytes_macro}(arr) \\\n"));
        out.push_str(&format!(
            "    (({bytes_c}){{ .data = (const uint8_t*)(arr), .len = sizeof(arr) }})\n"
        ));
        out.push_str("#endif\n\n");
    }

    if let Some(path_c) = &path_c {
        let path_macro = format!("{prim_upper_pfx}PATH");
        out.push_str(&format!(
            "/* Build a {path_c} from a NUL-terminated C string.\n"
        ));
        out.push_str(" * Use a compound literal for a path that is not NUL-terminated or\n");
        out.push_str(" * contains embedded NULs. */\n");
        out.push_str(&format!(
            "#define {path_macro}(s) (({path_c}){{ .data = (const uint8_t*)(s), .len = (s) ? strlen(s) : 0 }})\n\n"
        ));
    }

    let num_slots_macro = format!("{prim_upper_pfx}VTABLE_LEN");
    let vtable_macro = format!("{prim_upper_pfx}VTABLE");
    out.push_str("/* Count virtual method slots in the caller's vtable type, including gaps, excluding drop. */\n");
    out.push_str(&format!("#define {num_slots_macro}(T) \\\n"));
    out.push_str("    ((uint16_t)((sizeof(T) - offsetof(T, drop) - sizeof(((T*)0)->drop)) / sizeof(((T*)0)->drop)))\n\n");
    out.push_str("/* Initialize a vtable with its slot count and zeroed reserved fields. */\n");
    out.push_str(&format!("#define {vtable_macro}(T, ...) \\\n"));
    out.push_str(&format!(
        "    {{ ._num_slots = {num_slots_macro}(T), ._reserved1 = 0, ._reserved2 = 0, __VA_ARGS__ }}\n\n"
    ));

    // FIXME: This struct layout is hardcoded — should come from the schema.
    let vtable_handle_macro = format!("{prim_upper_pfx}TEMP_OBJ");
    out.push_str("/**\n");
    out.push_str(" * Construct a temporary object for borrowed parameters.\n");
    out.push_str(" *\n");
    out.push_str(" * Valid ONLY for calls that do not take ownership. The caller owns the\n");
    out.push_str(" * handle, so the callee must not retain or destroy it.\n");
    out.push_str(" *\n");
    out.push_str(" * Do NOT pass it to a function that consumes or retains its argument.\n");
    out.push_str(" * Consuming an unowned object aborts at runtime. To transfer ownership,\n");
    out.push_str(&format!(" * use {fn_pfx}vtable_handle_new() instead.\n"));
    out.push_str(" *\n");
    out.push_str(" * Both vtable and user_data must remain valid until the call returns.\n");
    out.push_str(" */\n");
    out.push_str("typedef struct {\n");
    out.push_str("    uint32_t type_tag;\n");
    out.push_str("    uint32_t metadata;\n");
    out.push_str("    const void *vtable_ptr;\n");
    out.push_str("    const void *user_data;\n");
    out.push_str(&format!("}} {vtable_handle_c};\n\n"));
    out.push_str(&format!(
        "#define {vtable_handle_macro}(tag, vtable, self_data) \\\n"
    ));
    out.push_str(&format!(
        "    (({vtable_handle_c}){{ .type_tag = (tag), .metadata = 0, \\\n"
    ));
    out.push_str("      .vtable_ptr = (vtable), .user_data = (self_data) })\n\n");
    out.push_str(&format!("#endif /* {prim_guard} */\n\n"));

    // vtable_handle_new — uses the library prefix, NOT the primitives prefix.
    // The constructor belongs to this library's allocator, so two libraries
    // sharing a primitives prefix must each declare their own.
    if lib.traits.iter().any(|tr| !tr.no_vtable) {
        out.push_str("/**\n");
        out.push_str(" * Allocate a vtable object for parameters that take ownership.\n");
        out.push_str(" *\n");
        out.push_str(&format!(
            " * This is the owned counterpart of {}TEMP_OBJ. The library\n",
            prim_upper_pfx
        ));
        out.push_str(" * allocates the handle so it can free it with the same allocator, so\n");
        out.push_str(" * never allocate the handle yourself.\n");
        out.push_str(" *\n");
        out.push_str(" * The library calls the vtable drop callback when it releases the\n");
        out.push_str(" * object, so release user_data there. Keep vtable and user_data valid\n");
        out.push_str(" * until then.\n");
        out.push_str(" */\n");
        write_decl(
            out,
            "void*",
            &format!("{fn_pfx}vtable_handle_new"),
            "uint32_t type_tag, const void* vtable, const void* user_data",
            opts,
        );
        out.push('\n');
    }

    // str_free — uses the library prefix, NOT the primitives prefix.
    // Each library has its own allocator so str_free must be library-specific.
    let str_free_fn = format!("{fn_pfx}str_free");
    out.push_str(
        "/* Free an owned string this library returned. Passing one back into\n \
         * a function of this library instead hands it over. NULL is a no-op. */\n",
    );
    write_decl(out, "void", &str_free_fn, &format!("{str_c} s"), opts);
    out.push('\n');
    if let Some(path_c) = &path_c {
        let path_free_fn = format!("{fn_pfx}path_free");
        out.push_str(
            "/* Free an owned path this library returned. Passing one back into\n \
             * a function of this library instead hands it over. NULL is a no-op. */\n",
        );
        write_decl(out, "void", &path_free_fn, &format!("{path_c} p"), opts);
        out.push('\n');
    }
}

// ---------------------------------------------------------------------------
// Enum constants
// ---------------------------------------------------------------------------

fn emit_enum_section(out: &mut Header, en: &EnumType) {
    emit_section_header(out, &en.name);
    for v in &en.variants {
        out.push_str(&format!("#define {} {}\n", v.c_name, v.value));
    }
}

// ---------------------------------------------------------------------------
// Exported constants
// ---------------------------------------------------------------------------

fn emit_constants(out: &mut Header, lib: &Library, assumptions: &cfg::Assumptions) {
    if lib.constants.is_empty() {
        return;
    }
    emit_section_header(out, "Constants");
    for constant in &lib.constants {
        cfg::block(out, assumptions, constant.cfg.as_ref(), |out| {
            emit_doc_comment(out, &constant.doc, &Return::Void, "");
            out.push_str(&format!(
                "#define {} {}\n",
                constant.c_name,
                c_literal(&constant.value),
            ));
        });
    }
}

/// Spell a constant as a C expression of the matching type.
fn c_literal(value: &ConstValue) -> String {
    match value {
        ConstValue::Int { rust_type, value } => {
            // `INT64_C` has exactly `int64_t`'s type and works in `#if`.
            let spell = |magnitude: u64| match rust_type.as_str() {
                "i64" => format!("INT64_C({magnitude})"),
                "isize" => format!("{magnitude}LL"),
                _ => magnitude.to_string(),
            };
            let min = match rust_type.as_str() {
                "i8" => i64::from(i8::MIN),
                "i16" => i64::from(i16::MIN),
                "i32" => i64::from(i32::MIN),
                _ => i64::MIN,
            };
            if *value == min {
                // `-2147483648` would be a negation of an out-of-range literal.
                format!("(-{} - 1)", spell(min.unsigned_abs() - 1))
            } else if *value < 0 {
                format!("(-{})", spell(value.unsigned_abs()))
            } else {
                spell(*value as u64)
            }
        }
        ConstValue::Uint { rust_type, value } => match rust_type.as_str() {
            "u8" | "u16" => value.to_string(),
            "u32" => format!("{value}U"),
            "u64" => format!("UINT64_C({value})"),
            _ => format!("{value}ULL"),
        },
        ConstValue::Float { rust_type, value } => {
            let text = ConstValue::float_literal(rust_type, *value);
            let suffix = if rust_type == "f32" { "f" } else { "" };
            if text.starts_with('-') {
                format!("({text}{suffix})")
            } else {
                format!("{text}{suffix}")
            }
        }
        ConstValue::Bool { value } => value.to_string(),
        ConstValue::Str { value } => c_string_literal(value),
    }
}

/// Spell UTF-8 text as a C string literal: printable ASCII is kept and every
/// other byte is a three-digit octal escape, which cannot swallow a following
/// digit. `?` is escaped so that no trigraph forms.
fn c_string_literal(text: &str) -> String {
    let mut out = String::from("\"");
    for byte in text.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'?' => out.push_str("\\?"),
            0x20..=0x7e => out.push(byte as char),
            _ => out.push_str(&format!("\\{byte:03o}")),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Error code constants
// ---------------------------------------------------------------------------

fn emit_error_section(out: &mut Header, err: &ErrorType, lib: &Library) {
    emit_section_header(out, &err.name);
    let type_tag = lib.type_registry[&err.name]
        .type_tag
        .expect("error type must have a type_tag");
    for v in &err.variants {
        out.push_str(&format!(
            "#define {} ((uint64_t){} << 32 | {})\n",
            v.c_name, type_tag, v.code,
        ));
    }
}

// ---------------------------------------------------------------------------
// Trait typedefs with implementor lists
// ---------------------------------------------------------------------------

fn emit_trait_typedefs(out: &mut Header, lib: &Library) {
    // Build a map: trait_name → vec of implementor C names
    let mut trait_implementors: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();

    for ti in &lib.trait_impls {
        let implementor_c = find_type_c_name(lib, &ti.struct_name);
        trait_implementors
            .entry(ti.trait_name.clone())
            .or_default()
            .push(implementor_c);
    }

    // For exported traits with vtables, also add the VtableXxx wrapper as an implementor
    for tr in &lib.traits {
        if !tr.no_vtable {
            trait_implementors
                .entry(tr.name.clone())
                .or_default()
                .push(tr.wrapper_c_name.clone());
        }
    }

    // Collect all trait names that need typedefs (from both implementables and trait_impls)
    let mut trait_names: Vec<String> = trait_implementors.keys().cloned().collect();
    trait_names.sort();

    for trait_name in &trait_names {
        let c_name = lib.c_type_of(trait_name);
        let implementors = &trait_implementors[trait_name];
        let list = implementors.join(" | ");
        out.push_str(&format!("typedef void* {c_name}; /* {list} */\n"));
    }
}

// ---------------------------------------------------------------------------
// Vtable struct definitions
// ---------------------------------------------------------------------------

fn emit_vtable_section(
    out: &mut Header,
    tr: &ImplementableTrait,
    lib: &Library,
    assumptions: &cfg::Assumptions,
) {
    let vtable_name = &tr.vtable_struct_c_name;

    emit_section_header(out, vtable_name);

    // Type tag constant for constructing vtable handles from C.
    if let Some(entry) = lib.type_entry(&tr.name)
        && let Some(tag) = entry.type_tag
    {
        out.push_str(&format!("#define {} {}\n\n", tr.type_tag_constant, tag));
    }

    out.push_str("typedef struct {\n");

    out.push_str(
        "    uint16_t _num_slots; /* number of virtual method slots (excluding drop), including reserved gaps */\n",
    );
    out.push_str("    uint16_t _reserved1; /* must be zero */\n");
    out.push_str("    uint32_t _reserved2; /* must be zero */\n");

    // Slot 0 is always drop
    out.push_str("    /* Releases transferred user_data exactly once; never called for borrowed parameters. */\n");
    out.push_str("    void (*drop)(void* self_data);\n");

    // Build a map of index → methods for gap detection. One slot may hold
    // cfg-exclusive variants of a method, each gated by its own predicate.
    let mut methods_by_index: std::collections::HashMap<usize, Vec<&Method>> =
        std::collections::HashMap::new();
    for m in &tr.methods {
        if let Some(td) = &m.trait_definition {
            methods_by_index.entry(td.index).or_default().push(m);
        }
    }

    // Emit virtual method slots after drop at struct position 0.
    // Method index N occupies struct position N+1.
    let mut slot_names = CNames::new(&["_num_slots", "_reserved1", "_reserved2", "drop"]);
    for slot in 0..tr.num_slots {
        if let Some(variants) = methods_by_index.get(&slot) {
            for m in variants {
                cfg::block(out, assumptions, m.cfg.as_ref(), |out| {
                    // Build the function pointer signature
                    let mut params = vec!["void* self_data".to_string()];
                    let ret_type =
                        push_params_and_return(&m.params, &m.ret, lib, &["self_data"], &mut params);

                    let params_str = params.join(", ");
                    emit_doc_comment(out, &[], &m.ret, "    ");
                    emit_callback_error_contract(out, &m.ret, lib);
                    out.push_str(&format!(
                        "    {ret_type} (*{})({params_str});\n",
                        slot_names.of(&m.name)
                    ));
                });
            }
            // Keep the slot filled wherever no variant applies, so later slots
            // keep their offsets. Folding handles complementary predicates.
            let uncovered: Vec<Cfg> = variants
                .iter()
                .map(|m| m.cfg.clone().unwrap_or(Cfg::All(vec![])))
                .collect();
            if !uncovered.contains(&Cfg::All(vec![])) {
                cfg::block(
                    out,
                    assumptions,
                    Some(&Cfg::Not(Box::new(Cfg::Any(uncovered)))),
                    |out| {
                        out.push_str(&format!(
                            "    void (*__reserved_{slot})(void); /* reserved slot {slot} */\n"
                        ));
                    },
                );
            }
        } else {
            // Reserved/retired slot
            out.push_str(&format!(
                "    void (*__reserved_{slot})(void); /* reserved slot {slot} */\n"
            ));
        }
    }

    out.push_str(&format!("}} {vtable_name};\n"));
}

// ---------------------------------------------------------------------------
// Exported type methods + destroy
// ---------------------------------------------------------------------------

/// The methods that have a C function, with its name.
fn with_c_functions(methods: &[Method]) -> impl Iterator<Item = (&Method, &str)> {
    methods
        .iter()
        .filter_map(|m| Some((m, m.ffi_name.as_deref()?)))
}

fn emit_type_section(
    out: &mut Header,
    ty: &ExportedType,
    lib: &Library,
    opts: &Options,
    assumptions: &cfg::Assumptions,
) {
    emit_section_header(out, &ty.name);

    let c_name = lib.c_type_of(&ty.name);

    for (m, ffi_name) in with_c_functions(&ty.methods) {
        cfg::block(out, assumptions, m.cfg.as_ref(), |out| {
            emit_doc_comment(out, &m.doc, &m.ret, "");
            let (ret_type, params_str) = build_c_declaration_parts(c_name, m, lib);
            write_decl(out, &ret_type, ffi_name, &params_str, opts);
        });
    }

    // Destroy function
    write_decl(
        out,
        "void",
        &ty.destroy_ffi_name,
        &format!("{c_name} handle"),
        opts,
    );
}

// ---------------------------------------------------------------------------
// Trait impl bridge functions
// ---------------------------------------------------------------------------

fn emit_trait_impl_section(
    out: &mut Header,
    ti: &TraitImpl,
    lib: &Library,
    opts: &Options,
    assumptions: &cfg::Assumptions,
) {
    let struct_c_name = find_type_c_name(lib, &ti.struct_name);

    for (m, ffi_name) in with_c_functions(&ti.methods) {
        cfg::block(out, assumptions, m.cfg.as_ref(), |out| {
            emit_doc_comment(out, &[], &m.ret, "");
            let (ret_type, params_str) = build_dispatch_declaration_parts(&struct_c_name, m, lib);
            write_decl(out, &ret_type, ffi_name, &params_str, opts);
        });
    }
}

// ---------------------------------------------------------------------------
// Self-dispatch functions for exported traits
// ---------------------------------------------------------------------------

fn emit_dispatch_section(
    out: &mut Header,
    tr: &ImplementableTrait,
    lib: &Library,
    opts: &Options,
    assumptions: &cfg::Assumptions,
) {
    emit_section_header(out, &format!("{} (dispatch)", tr.name));

    let handle_c_name = lib.c_type_of(&tr.name);

    // Only emit dispatch for own methods (not supertrait methods)
    for (m, ffi_name) in with_c_functions(&tr.methods[..tr.own_method_count]) {
        cfg::block(out, assumptions, m.cfg.as_ref(), |out| {
            emit_doc_comment(out, &m.doc, &m.ret, "");
            let (ret_type, params_str) = build_dispatch_declaration_parts(handle_c_name, m, lib);
            write_decl(out, &ret_type, ffi_name, &params_str, opts);
        });
    }

    // Destroy dispatch
    write_decl(
        out,
        "void",
        &tr.destroy_ffi_name,
        &format!("{handle_c_name} handle"),
        opts,
    );
}

// ---------------------------------------------------------------------------
// Free functions
// ---------------------------------------------------------------------------

fn emit_free_functions(
    out: &mut Header,
    functions: &[FreeFunction],
    lib: &Library,
    opts: &Options,
    assumptions: &cfg::Assumptions,
) {
    emit_section_header(out, "Free functions");

    for f in functions {
        cfg::block(out, assumptions, f.cfg.as_ref(), |out| {
            emit_doc_comment(out, &f.doc, &f.ret, "");

            let mut params: Vec<String> = Vec::new();
            let ret_type = push_params_and_return(&f.params, &f.ret, lib, &[], &mut params);

            write_decl(out, &ret_type, &f.ffi_name, &params.join(", "), opts);
        });
    }
}

// ---------------------------------------------------------------------------
// Utility functions
// ---------------------------------------------------------------------------

fn emit_utility_functions(out: &mut Header, fn_pfx: &str, lib: &Library, opts: &Options) {
    let result_c = blessed_c_type(lib, ffier_schema::Blessing::Result);
    if !lib.errors.is_empty() {
        out.push_str("/* Create an owned fieldless error; returns NULL for payload variants or unknown codes.\n");
        out.push_str(
            " * Destroy once with error_destroy or transfer ownership to a callback caller. */\n",
        );
        write_decl(
            out,
            "void*",
            &format!("{fn_pfx}error_new"),
            &format!("{result_c} r"),
            opts,
        );
        out.push_str("/* Borrow a field by native tuple index. Invalid/opaque indices and undersized buffers abort.\n");
        out.push_str(" * Returned data must not outlive the error handle. */\n");
        write_decl(
            out,
            "void",
            &format!("{fn_pfx}error_payload"),
            "const void* handle, size_t index, void* out_buf, size_t buf_size",
            opts,
        );
    }
    let str_c = blessed_c_type(lib, ffier_schema::Blessing::Str);
    let result_name_fn = format!("{fn_pfx}result_name");
    let result_name_cstr_fn = format!("{fn_pfx}result_name_cstr");
    out.push_str("/* Raw variant name, independent of the static message or native Display. */\n");
    write_decl(out, &str_c, &result_name_fn, &format!("{result_c} r"), opts);
    out.push_str(
        "/* The same name as a NUL-terminated string, valid while the library is loaded. */\n",
    );
    write_decl(
        out,
        "const char*",
        &result_name_cstr_fn,
        &format!("{result_c} r"),
        opts,
    );
    out.push_str("/* Static message or raw variant name when omitted. No payload or error handle is needed.\n");
    out.push_str(" * Returned strings remain valid while the library is loaded. */\n");
    write_decl(
        out,
        &str_c,
        &format!("{fn_pfx}result_message"),
        &format!("{result_c} r"),
        opts,
    );
}

// ---------------------------------------------------------------------------
// Param formatting (shared across all declaration types)
// ---------------------------------------------------------------------------

/// Append C parameter strings for a list of schema params.
/// Uses `c_params` from the schema for Slice types (no guessing).
/// What happens to a value passed by value, when the callee takes it over: the
/// C side must not use or release it afterwards, even when the call fails.
fn ownership_note(type_ref: &TypeRef, lib: &Library) -> Option<&'static str> {
    if type_ref.ref_kind != RefKind::None {
        return None;
    }
    // Freed with this library's allocator, so only one it allocated will do.
    if type_ref.owned {
        return Some("one this library returned; consumed, also on failure");
    }
    let entry = lib.type_entry(&type_ref.type_name)?;
    if entry.kind.is_handle() {
        Some("consumed, also on failure")
    } else if matches!(
        entry.bless,
        Some(Blessing::OwnedFd | Blessing::OwnedHandle | Blessing::OwnedSocket)
    ) {
        Some("ownership moves to the callee, also on failure")
    } else {
        None
    }
}

/// Whether C or C++ cannot read `name` as an identifier of its own: a keyword
/// of either language; an object-like macro of a standard header,
/// `<windows.h>` or a GNU dialect; a name without lowercase letters, the form
/// macros take (`ERROR`, `NULL`); or a name C reserves (`_Bool`, `__x`).
fn is_reserved(name: &str) -> bool {
    const RESERVED: &str = concat!(
        // Keywords of C (to C23) and C++ (to C++20).
        "alignas alignof and and_eq asm auto bitand bitor bool break case catch char char16_t ",
        "char32_t char8_t class co_await co_return co_yield compl concept const const_cast ",
        "consteval constexpr constinit continue decltype default delete do double ",
        "dynamic_cast else enum explicit export extern false float for friend goto if inline ",
        "int long mutable namespace new noexcept not not_eq nullptr operator or or_eq private ",
        "protected public register reinterpret_cast requires restrict return short signed ",
        "sizeof static static_assert static_cast struct switch template this thread_local ",
        "throw true try typedef typeid typename typeof typeof_unqual union unsigned using ",
        "virtual void volatile wchar_t while xor xor_eq ",
        // Macros of <stdio.h>, <errno.h>, <complex.h> and <stdnoreturn.h>.
        "complex errno imaginary noreturn stderr stdin stdout ",
        // Macros of <windows.h>.
        "cdecl far hyper interface near pascal small ",
        // Predefined by GNU C dialects.
        "i386 linux unix",
    );
    RESERVED.split_whitespace().any(|reserved| reserved == name)
        || !name.contains(|c: char| c.is_ascii_lowercase())
        || name.starts_with("__")
        || (name.strip_prefix('_'))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// The C names of the Rust names one declaration declares: a function's
/// parameters, a struct's fields or a vtable's slots. A Rust name keeps one C
/// name, which gets `_` appended while it [is reserved](is_reserved) or
/// another name of the declaration, including a generated one, has it.
struct CNames {
    assigned: HashMap<String, String>,
    taken: HashSet<String>,
}

impl CNames {
    fn new(generated: &[&str]) -> Self {
        let taken = generated.iter().map(|name| name.to_string()).collect();
        Self {
            assigned: HashMap::new(),
            taken,
        }
    }

    fn of(&mut self, name: &str) -> String {
        if let Some(ident) = self.assigned.get(name) {
            return ident.clone();
        }
        let ident = self.fresh(name);
        self.assigned.insert(name.to_string(), ident.clone());
        ident
    }

    /// A C name for a name the declaration generates, such as a slice's
    /// `*_len`: one no other name of the declaration has.
    fn fresh(&mut self, name: &str) -> String {
        let mut ident = name.to_string();
        if is_reserved(name) {
            ident.push('_');
        }
        while !self.taken.insert(ident.clone()) {
            ident.push('_');
        }
        ident
    }
}

fn format_c_params(params: &[Param], lib: &Library, generated: &[&str], out: &mut Vec<String>) {
    let mut names = CNames::new(generated);
    for p in params {
        match &p.param_type {
            ParamType::Regular(type_ref) => {
                let c_type = lib.c_type_of_ref(type_ref);
                let comment = match ownership_note(type_ref, lib) {
                    Some(note) => format!(" /* {note} */"),
                    None => String::new(),
                };
                out.push(format!("{} {}{comment}", c_type, names.of(&p.name)));
            }
            ParamType::Slice { c_params, .. } => {
                for cp in c_params {
                    out.push(format!("{} {}", cp.c_type, names.fresh(&cp.name)));
                }
            }
            // `T name[N]`: an array declarator, which decays to the same
            // element pointer the bridge's extern signature names.
            ParamType::FixedArray { element } => {
                let declarator = lib.c_param_declarator(element, &names.of(&p.name));
                match ownership_note(element, lib) {
                    Some(note) => out.push(format!("{declarator} /* each element: {note} */")),
                    None => out.push(declarator),
                }
            }
            ParamType::ImplTrait {
                trait_name,
                type_args,
                lifetime_bounds,
                ref_kind,
                ref_lifetime,
                ..
            } => {
                let c_type = lib.c_type_of(trait_name);
                let ownership = match ref_kind {
                    ffier_schema::RefKind::None => "owned callback; valid until release",
                    ffier_schema::RefKind::Shared => "shared borrowed callback; call-scoped",
                    ffier_schema::RefKind::Mut => "mutable borrowed callback; call-scoped",
                };
                let mut requirements = vec![ownership.to_string()];
                if let Some(tr) = lib.traits.iter().find(|tr| &tr.name == trait_name) {
                    if tr.thread_safety.send {
                        requirements.push("Send".to_string());
                    }
                    if tr.thread_safety.sync {
                        requirements.push("Sync".to_string());
                    }
                }
                for (label, lifetimes) in [
                    ("trait arguments", type_args),
                    ("value bounds", lifetime_bounds),
                ] {
                    if !lifetimes.is_empty() {
                        let lifetimes = lifetimes
                            .iter()
                            .map(|lt| format!("'{lt}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        requirements.push(format!("{label}: {lifetimes}"));
                    }
                }
                if let Some(lifetime) = ref_lifetime {
                    requirements.push(format!("reference lifetime: '{lifetime}"));
                }
                out.push(format!(
                    "{} {} /* {} */",
                    c_type,
                    names.of(&p.name),
                    requirements.join("; ")
                ));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Declaration formatting
// ---------------------------------------------------------------------------

/// Build the components of a C function declaration for an exported method.
/// Returns `(return_type, params_str)`.
fn build_c_declaration_parts(handle_c_name: &str, m: &Method, lib: &Library) -> (String, String) {
    let mut params: Vec<String> = Vec::new();

    // Handle param (self)
    match m.receiver {
        Receiver::None => {}
        Receiver::Value if m.ret.replaces_self(&lib.type_registry) => {
            params.push(format!(
                "{handle_c_name}* handle /* replaced on success, set to NULL on failure */"
            ));
        }
        Receiver::Value => {
            params.push(format!(
                "{handle_c_name} handle /* consumed, also on failure */"
            ));
        }
        Receiver::Ref | Receiver::Mut => {
            params.push(format!("{handle_c_name} handle"));
        }
    }

    let receiver: &[&str] = if params.is_empty() { &[] } else { &["handle"] };
    let ret_type = push_params_and_return(&m.params, &m.ret, lib, receiver, &mut params);

    let params_str = params.join(", ");
    (ret_type, params_str)
}

/// Build the components of a C function declaration for a trait dispatch or trait impl method.
/// Returns `(return_type, params_str)`.
fn build_dispatch_declaration_parts(
    handle_c_name: &str,
    m: &Method,
    lib: &Library,
) -> (String, String) {
    let mut params = vec![format!("{handle_c_name} handle")];
    let ret_type = push_params_and_return(&m.params, &m.ret, lib, &["handle"], &mut params);

    let params_str = params.join(", ");
    (ret_type, params_str)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Write a C function declaration, optionally a `_fn` function-pointer
/// typedef, and the blank line separating it from the next declaration.
fn write_decl(out: &mut Header, ret_type: &str, fn_name: &str, params_str: &str, opts: &Options) {
    // Before C23, `()` declares no prototype: the function would accept any arguments.
    let params_str = if params_str.is_empty() {
        "void"
    } else {
        params_str
    };
    out.push_str(&format!("{ret_type} {fn_name}({params_str});\n"));
    if opts.fn_typedefs {
        out.push_str(&format!(
            "typedef {ret_type} (*{fn_name}_fn)({params_str});\n"
        ));
    }
    out.push('\n');
}

/// Append a function's C params and return out-params to `out` (after any
/// receiver already there) and return the C return type.
fn push_params_and_return(
    params: &[Param],
    ret: &Return,
    lib: &Library,
    receiver: &[&str],
    out: &mut Vec<String>,
) -> String {
    let (ret_type, out_params) = format_return_and_out_params(ret, lib);
    let generated: Vec<&str> = (receiver.iter().copied())
        .chain(out_params.iter().map(|(_, name)| *name))
        .collect();
    format_c_params(params, lib, &generated, out);
    out.extend(
        out_params
            .into_iter()
            .map(|(pointee, name)| format!("{pointee}* {name}")),
    );
    ret_type
}

/// Compute the C return type and any extra out-parameters for a method,
/// following [`Return::c_abi`]. Returns the C return type and each out-parameter's
/// pointee type and name.
fn format_return_and_out_params(
    ret: &Return,
    lib: &Library,
) -> (String, Vec<(String, &'static str)>) {
    let (abi_ret, out_params) = ret.c_abi(&lib.type_registry);
    let out_params = out_params
        .iter()
        .map(|p| match p {
            AbiOutParam::Result(tr) => (lib.c_type_of_ref(tr), "result"),
            AbiOutParam::ResultIsSome => ("bool".to_string(), "result_is_some"),
            AbiOutParam::ErrOut => (
                blessed_c_type(lib, ffier_schema::Blessing::ErrorTrait),
                "err_out",
            ),
        })
        .collect();
    let ret_type = match abi_ret {
        AbiReturn::Void => "void".to_string(),
        AbiReturn::Value(tr) => lib.c_type_of_ref(tr),
        AbiReturn::Bool => "bool".to_string(),
        // GLib-style: return the handle pointer, NULL on error.
        AbiReturn::Handle(ok) => lib.c_type_of_ref(ok.expect("HandleOrNull requires an ok type")),
        AbiReturn::FfierResult => blessed_c_type(lib, ffier_schema::Blessing::Result),
    };
    (ret_type, out_params)
}

fn emit_section_header(out: &mut Header, name: &str) {
    let rule = "=".repeat(72);
    out.push_str(&format!("\n/* {rule}\n * {name}\n * {rule} */\n\n"));
}

/// Include return contracts that the C signature cannot express.
fn emit_doc_comment(out: &mut Header, doc: &[String], ret: &Return, indent: &str) {
    let contract = match ret {
        Return::Never => Some(" Never returns."),
        Return::ResultNeverOk { .. } => Some(" Never returns unless an error has occurred."),
        _ => None,
    };
    let line_count = doc.len() + usize::from(contract.is_some());
    let mut lines = doc.iter().map(String::as_str).chain(contract);
    if line_count == 0 {
        return;
    }
    if line_count == 1 {
        out.push_str(&format!("{indent}/**{} */\n", lines.next().unwrap()));
    } else {
        out.push_str(&format!("{indent}/**\n"));
        for line in lines {
            out.push_str(&format!("{indent} *{line}\n"));
        }
        out.push_str(&format!("{indent} */\n"));
    }
}

/// The handle a callback slot returns for an associated type: the library
/// takes ownership and accepts only a vtable object of the bound trait.
fn associated_return_lines(ret: &Return, lib: &Library) -> Vec<String> {
    let returned = match ret {
        Return::Value(tr) | Return::Result { ok: Some(tr), .. } => tr,
        _ => return vec![],
    };
    let Some(name) = &returned.associated_type else {
        return vec![];
    };
    let bound = &returned.type_name;
    let bound_trait = lib.traits.iter().find(|tr| tr.name == *bound);
    let tag = bound_trait.map_or("its type tag", |tr| tr.type_tag_constant.as_str());
    let mut lines = vec![
        format!(
            "Self::{name}: the library takes ownership of the returned {}.",
            lib.c_type_of(bound)
        ),
        format!(
            "Create it with {}_vtable_handle_new({tag}, ...);",
            lib.prefix
        ),
        "any other handle aborts.".to_string(),
    ];
    // The bound's guarantees apply to the returned object: safe Rust relies on them.
    if let Some(tr) = bound_trait {
        if tr.thread_safety.send {
            lines.push(
                "It must be Send: the library may use and destroy it on another thread."
                    .to_string(),
            );
        }
        if tr.thread_safety.sync {
            lines.push(
                "It must be Sync: the library may call it from several threads at once."
                    .to_string(),
            );
        }
    }
    lines
}

/// The result contract of a callback slot.
fn emit_callback_error_contract(out: &mut Header, ret: &Return, lib: &Library) {
    let error_lines = |err_type: &str| {
        let err = lib.c_type_of(err_type);
        [
            format!("On error, return one of the {err} result constants and either"),
            format!("store an owned {err} for that result in *err_out or, for a"),
            "payload-free error, leave *err_out NULL.".to_string(),
        ]
    };
    let lines: Vec<String> = match ret {
        Return::Result {
            err_type,
            c_convention,
            ok,
        } => {
            let success = match c_convention {
                // A NULL handle carries no result constant.
                // Borrowed handle returns are rejected, so the handle is owned.
                CResultConvention::HandleOrNull => {
                    let err = lib.c_type_of(err_type);
                    vec![
                        "On success, return an owned handle and leave *err_out NULL.".to_string(),
                        format!("On error, return NULL and store an owned {err} in *err_out."),
                    ]
                }
                CResultConvention::OptionalValueOutParam => vec![
                    "On success, return 0, set *result_is_some, write *result when".to_string(),
                    "present, and leave *err_out NULL.".to_string(),
                ],
                CResultConvention::OutParam if ok.is_some() => vec![
                    "On success, return 0, write *result, and leave *err_out NULL.".to_string(),
                ],
                CResultConvention::OutParam => {
                    vec!["On success, return 0 and leave *err_out NULL.".to_string()]
                }
            };
            if matches!(c_convention, CResultConvention::HandleOrNull) {
                success
            } else {
                success.into_iter().chain(error_lines(err_type)).collect()
            }
        }
        Return::ResultNeverOk { err_type } => Vec::from(error_lines(err_type)),
        _ => vec![],
    };
    let lines: Vec<String> = associated_return_lines(ret, lib)
        .into_iter()
        .chain(lines)
        .collect();
    let Some((first, rest)) = lines.split_first() else {
        return;
    };
    out.push_str(&format!("    /* {first}"));
    for line in rest {
        out.push_str(&format!("\n     * {line}"));
    }
    out.push_str(" */\n");
}

fn find_type_c_name(lib: &Library, name: &str) -> String {
    lib.c_type_of(name).to_string()
}

fn blessed_c_type(lib: &Library, tag: ffier_schema::Blessing) -> String {
    let (name, _) = lib
        .blessed(tag)
        .unwrap_or_else(|| panic!("no type blessed as {tag:?} found in schema"));
    lib.c_type_of(name).to_string()
}

fn try_blessed_c_type(lib: &Library, tag: ffier_schema::Blessing) -> Option<String> {
    lib.blessed(tag)
        .map(|(name, _)| lib.c_type_of(name).to_string())
}
