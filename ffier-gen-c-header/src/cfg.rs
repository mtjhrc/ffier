use std::collections::{HashMap, HashSet};

use crate::Options;
use ffier_schema::{Cfg, Library};

/// Treatment of Cargo features not listed in the explicit feature options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum UnspecifiedFeatures {
    /// Assume unlisted features are enabled.
    #[default]
    Enabled,
    /// Assume unlisted features are disabled.
    Disabled,
    /// Keep guards for unlisted features.
    Guard,
}

pub struct Assumptions {
    prefix: String,
    enabled_features: HashSet<String>,
    disabled_features: HashSet<String>,
    guarded_features: HashSet<String>,
    unspecified_features: UnspecifiedFeatures,
    asserted: Vec<Cfg>,
    guarded: Vec<Cfg>,
}

impl Assumptions {
    pub fn new(prefix: &str, options: &Options) -> Result<Self, String> {
        let platform_atoms = |atoms: &[String]| {
            atoms
                .iter()
                .map(|atom| parse_platform_atom(atom))
                .collect::<Result<Vec<_>, _>>()
        };
        let assumptions = Self {
            prefix: prefix.to_ascii_uppercase(),
            enabled_features: options.features.iter().cloned().collect(),
            disabled_features: options.disable_features.iter().cloned().collect(),
            guarded_features: options.guard_features.iter().cloned().collect(),
            unspecified_features: options.unspecified_features,
            asserted: platform_atoms(&options.cfg)?,
            guarded: platform_atoms(&options.guard)?,
        };
        let feature_lists = [
            ("--features", &assumptions.enabled_features),
            ("--disable-features", &assumptions.disabled_features),
            ("--guard-features", &assumptions.guarded_features),
        ];
        for (index, (name, features)) in feature_lists.iter().enumerate() {
            for feature in *features {
                validate_name(feature)?;
            }
            for (other_name, other_features) in &feature_lists[index + 1..] {
                if let Some(feature) = features.intersection(other_features).next() {
                    return Err(format!(
                        "feature `{feature}` appears in {name} and {other_name}"
                    ));
                }
            }
        }
        for (index, atom) in assumptions.asserted.iter().enumerate() {
            for other in &assumptions.asserted[index + 1..] {
                if contradict(atom, other) {
                    return Err(format!(
                        "contradictory --cfg assumptions: `{atom}` and `{other}`"
                    ));
                }
            }
        }
        Ok(assumptions)
    }

    fn feature(&self, name: &str) -> Option<bool> {
        if self.guarded_features.contains(name) {
            None
        } else if self.enabled_features.contains(name) {
            Some(true)
        } else if self.disabled_features.contains(name) {
            Some(false)
        } else {
            match self.unspecified_features {
                UnspecifiedFeatures::Enabled => Some(true),
                UnspecifiedFeatures::Disabled => Some(false),
                UnspecifiedFeatures::Guard => None,
            }
        }
    }

    fn platform(&self, atom: &Cfg) -> Option<bool> {
        if self.guarded.contains(atom) {
            return None;
        }
        if self.asserted.contains(atom) {
            return Some(true);
        }
        self.asserted.iter().find_map(|asserted| {
            if contradict(atom, asserted) {
                return Some(false);
            }
            match (atom, asserted) {
                (Cfg::Windows, Cfg::TargetOs(os)) => Some(os == "windows"),
                (Cfg::TargetOs(os), Cfg::Windows) => Some(os == "windows"),
                (Cfg::Unix, Cfg::TargetOs(os)) if is_unix_os(os) => Some(true),
                _ => None,
            }
        })
    }

    /// Resolve atoms from the caller's assumptions and fold Boolean constants.
    pub fn constant(&self, cfg: &Cfg) -> Option<bool> {
        match cfg {
            Cfg::Windows | Cfg::Unix | Cfg::TargetOs(_) | Cfg::TargetArch(_) => self.platform(cfg),
            Cfg::Feature(name) => self.feature(name),
            Cfg::All(items) | Cfg::Any(items) => {
                let all = matches!(cfg, Cfg::All(_));
                if items.iter().any(|item| self.constant(item) == Some(!all)) {
                    return Some(!all);
                }
                if items.iter().all(|item| self.constant(item).is_some()) {
                    return Some(all);
                }
                let complementary = items.iter().any(|item| {
                    let negated = Cfg::Not(Box::new(item.clone()));
                    items.contains(&negated)
                });
                complementary.then_some(!all)
            }
            Cfg::Not(item) => self.constant(item).map(|value| !value),
        }
    }
}

/// Parse only the supported platform atoms; feature options have separate flags.
fn parse_platform_atom(text: &str) -> Result<Cfg, String> {
    let text = text.trim();
    match text {
        "windows" => Ok(Cfg::Windows),
        "unix" => Ok(Cfg::Unix),
        _ => {
            let (key, value) = text
                .split_once('=')
                .ok_or_else(|| unsupported_platform_atom(text))?;
            let key = key.trim();
            let value = parse_atom_value(key, value, text)?;
            match key {
                "target_os" => Ok(Cfg::TargetOs(value)),
                "target_arch" => {
                    validate_arch_name(&value)?;
                    Ok(Cfg::TargetArch(value))
                }
                _ => Err(unsupported_platform_atom(text)),
            }
        }
    }
}

fn unsupported_platform_atom(text: &str) -> String {
    format!(
        "unsupported platform predicate `{text}`; expected windows, unix, \
         target_os=VALUE, or target_arch=VALUE"
    )
}

fn parse_atom_value(key: &str, value: &str, text: &str) -> Result<String, String> {
    let value = value.trim();
    let value = if value.starts_with('"') {
        serde_json::from_str::<String>(value)
            .map_err(|_| format!("invalid {key} value in `{text}`"))?
    } else {
        value.to_string()
    };
    validate_name(&value)?;
    Ok(value)
}

fn is_unix_os(os: &str) -> bool {
    matches!(
        os,
        "linux" | "macos" | "freebsd" | "openbsd" | "netbsd" | "android"
    )
}

/// Facts whose simultaneous assertion would describe no supported target.
fn contradict(a: &Cfg, b: &Cfg) -> bool {
    match (a, b) {
        (Cfg::TargetOs(a), Cfg::TargetOs(b)) => a != b,
        (Cfg::TargetArch(a), Cfg::TargetArch(b)) => a != b,
        (Cfg::Windows, Cfg::Unix) | (Cfg::Unix, Cfg::Windows) => true,
        (Cfg::Windows, Cfg::TargetOs(os)) | (Cfg::TargetOs(os), Cfg::Windows) => os != "windows",
        (Cfg::Unix, Cfg::TargetOs(os)) | (Cfg::TargetOs(os), Cfg::Unix) => os == "windows",
        _ => false,
    }
}

pub fn validate_library(lib: &Library, guard: &str) -> Result<(), String> {
    fn predicate(
        cfg: &Cfg,
        prefix: &str,
        guards: &mut HashMap<String, String>,
    ) -> Result<(), String> {
        match cfg {
            Cfg::Feature(name) | Cfg::TargetOs(name) | Cfg::TargetArch(name) => {
                validate_name(name)?;
                if matches!(cfg, Cfg::TargetArch(_)) {
                    validate_arch_name(name)?;
                }
                let kind = match cfg {
                    Cfg::Feature(_) => "FEATURE",
                    Cfg::TargetOs(os) if os_guard(os).is_none() => "TARGET_OS",
                    Cfg::TargetArch(arch) if arch_guard(arch).is_none() => "TARGET_ARCH",
                    _ => return Ok(()),
                };
                let guard = format!(
                    "{}_CFG_{kind}_{}",
                    prefix.to_ascii_uppercase(),
                    macro_part(name)
                );
                if let Some(previous) = guards.get(&guard) {
                    if previous != name {
                        return Err(format!(
                            "cfg names `{previous}` and `{name}` generate the same guard macro `{guard}`"
                        ));
                    }
                } else {
                    guards.insert(guard, name.clone());
                }
            }
            Cfg::All(items) | Cfg::Any(items) => {
                for item in items {
                    predicate(item, prefix, guards)?;
                }
            }
            Cfg::Not(item) => predicate(item, prefix, guards)?,
            Cfg::Windows | Cfg::Unix => {}
        }
        Ok(())
    }

    let methods = lib
        .exported_types
        .iter()
        .flat_map(|item| &item.methods)
        .chain(lib.traits.iter().flat_map(|item| &item.methods))
        .chain(lib.trait_impls.iter().flat_map(|item| &item.methods));
    let predicates = lib
        .exported_types
        .iter()
        .map(|item| item.cfg.as_ref())
        .chain(lib.traits.iter().map(|item| item.cfg.as_ref()))
        .chain(lib.trait_impls.iter().map(|item| item.cfg.as_ref()))
        .chain(lib.enum_constants.iter().map(|item| item.cfg.as_ref()))
        .chain(lib.bitflags_constants.iter().map(|item| item.cfg.as_ref()))
        .chain(lib.value_structs.iter().map(|item| item.cfg.as_ref()))
        .chain(lib.constants.iter().map(|item| item.cfg.as_ref()))
        .chain(lib.free_functions.iter().map(|item| item.cfg.as_ref()))
        .chain(methods.map(|method| method.cfg.as_ref()))
        .flatten();
    let mut guards = HashMap::new();
    for cfg in predicates {
        predicate(cfg, &lib.prefix, &mut guards)?;
    }
    // Guards test `{PREFIX}_CFG_*` macros, which consumers define, so the
    // header defines none of them itself: no constant, no macro of the
    // primitives prefix (`{PRIMITIVES}_STR` and the like) and not its guard.
    let reserved = format!("{}_CFG_", lib.prefix.to_ascii_uppercase());
    let header_macros = [
        format!("{}_", lib.primitives_prefix().to_ascii_uppercase()),
        guard.to_string(),
    ];
    let constants = (header_macros.iter())
        .chain(
            lib.enum_constants
                .iter()
                .flat_map(|en| &en.variants)
                .map(|v| &v.c_name),
        )
        .chain(
            lib.bitflags_constants
                .iter()
                .flat_map(|en| &en.variants)
                .map(|v| &v.c_name),
        )
        .chain(lib.constants.iter().map(|constant| &constant.c_name))
        .chain(
            lib.errors
                .iter()
                .flat_map(|err| err.variants.iter().map(|v| &v.c_name)),
        )
        .chain(lib.traits.iter().map(|tr| &tr.type_tag_constant));
    // An exported constant must not redefine a macro the header defines: the
    // later `#define` would silently replace the earlier one.
    let prim_pfx = format!("{}_", lib.primitives_prefix().to_ascii_uppercase());
    let fixed_macros: Vec<String> = [
        "RESULT_SUCCESS",
        "STR",
        "BYTES",
        "PATH",
        "VTABLE_LEN",
        "VTABLE",
        "TEMP_OBJ",
        "PRIMITIVES_DEFINED",
    ]
    .iter()
    .map(|suffix| format!("{prim_pfx}{suffix}"))
    .collect();
    let other_names: Vec<&String> = lib
        .enum_constants
        .iter()
        .chain(&lib.bitflags_constants)
        .flat_map(|en| en.variants.iter().map(|v| &v.c_name))
        .chain(
            lib.errors
                .iter()
                .flat_map(|err| err.variants.iter().map(|v| &v.c_name)),
        )
        .chain(lib.traits.iter().map(|tr| &tr.type_tag_constant))
        .collect();
    for (index, constant) in lib.constants.iter().enumerate() {
        let name = &constant.c_name;
        let duplicate = fixed_macros.contains(name)
            || guard == name.as_str()
            || other_names.contains(&name)
            || lib.constants[..index].iter().any(|c| c.c_name == *name);
        if duplicate {
            return Err(format!(
                "exported constant `{}` would redefine the C macro `{name}`; rename the constant",
                constant.name
            ));
        }
    }
    for name in constants {
        if name.starts_with(&reserved) {
            return Err(format!(
                "`{name}` is in the `{reserved}*` macro namespace of the header's cfg guards; \
                 rename the constant, primitives prefix or header guard it comes from"
            ));
        }
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(format!(
            "unsupported cfg name `{name}`; use nonempty ASCII letters, digits, '_' or '-'"
        ));
    }
    Ok(())
}

/// Rust target architectures are identifiers; a leading digit or a bare number
/// is never a valid value.
fn validate_arch_name(name: &str) -> Result<(), String> {
    if !name.starts_with(|first: char| first.is_ascii_alphabetic()) {
        return Err(format!(
            "unsupported target_arch name `{name}`; expected an architecture name such as x86_64"
        ));
    }
    Ok(())
}

fn os_guard(os: &str) -> Option<&'static str> {
    match os {
        "windows" => Some("defined(_WIN32)"),
        "linux" => Some("(defined(__linux__) && !defined(__ANDROID__))"),
        "macos" => Some("(defined(__APPLE__) && TARGET_OS_OSX)"),
        "freebsd" => Some("defined(__FreeBSD__)"),
        "openbsd" => Some("defined(__OpenBSD__)"),
        "netbsd" => Some("defined(__NetBSD__)"),
        "android" => Some("defined(__ANDROID__)"),
        _ => None,
    }
}

/// Architecture values use compiler macros where they exist and library-prefixed
/// guard macros otherwise.
///
/// MSVC does not define the GNU architecture macros, so each guard accepts its
/// `_M_*` equivalent too. `__riscv` marks the whole family, so riscv64 also
/// needs a 64-bit register width; `defined(__riscv_xlen)` keeps the comparison
/// from tripping `-Wundef`.
fn arch_guard(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("(defined(__x86_64__) || defined(_M_X64))"),
        "x86" => Some("(defined(__i386__) || defined(_M_IX86))"),
        "aarch64" => Some("(defined(__aarch64__) || defined(_M_ARM64))"),
        "arm" => Some("(defined(__arm__) || defined(_M_ARM))"),
        "riscv64" => Some("(defined(__riscv) && defined(__riscv_xlen) && (__riscv_xlen == 64))"),
        "wasm32" => Some("defined(__wasm32__)"),
        _ => None,
    }
}

fn macro_part(value: &str) -> String {
    value.to_ascii_uppercase().replace('-', "_")
}

/// Translate platform predicates with compiler macros. Feature predicates and
/// OS values without a compiler mapping use library-prefixed guard macros.
pub fn expression(assumptions: &Assumptions, cfg: &Cfg) -> String {
    if let Some(value) = assumptions.constant(cfg) {
        return if value { "1" } else { "0" }.into();
    }
    match cfg {
        Cfg::Windows => "defined(_WIN32)".into(),
        Cfg::Unix => "(defined(__unix__) || defined(__APPLE__))".into(),
        Cfg::TargetOs(os) => os_guard(os).map_or_else(
            || {
                format!(
                    "defined({}_CFG_TARGET_OS_{})",
                    assumptions.prefix,
                    macro_part(os)
                )
            },
            str::to_owned,
        ),
        Cfg::Feature(name) => format!(
            "defined({}_CFG_FEATURE_{})",
            assumptions.prefix,
            macro_part(name)
        ),
        Cfg::TargetArch(arch) => arch_guard(arch).map_or_else(
            || {
                format!(
                    "defined({}_CFG_TARGET_ARCH_{})",
                    assumptions.prefix,
                    macro_part(arch)
                )
            },
            str::to_owned,
        ),
        Cfg::All(items) | Cfg::Any(items) => {
            let all = matches!(cfg, Cfg::All(_));
            let mut parts: Vec<_> = items
                .iter()
                .filter(|item| assumptions.constant(item) != Some(all))
                .map(|item| expression(assumptions, item))
                .collect();
            match parts.len() {
                1 => parts.pop().unwrap(),
                _ => format!("({})", parts.join(if all { " && " } else { " || " })),
            }
        }
        Cfg::Not(item) => format!("!({})", expression(assumptions, item)),
    }
}

/// The header being written. Guards are written lazily: an `#if` just before
/// the first line inside it, an `#endif` just before the first line outside
/// it. So a guarded block that writes nothing leaves no trace, consecutive
/// blocks under the same condition share one `#if`, and blank lines, held back
/// until the next line, fall outside the guards and collapse into one.
#[derive(Default)]
pub struct Header {
    text: String,
    /// Conditions of the enclosing [`block`]s, outermost first.
    entered: Vec<String>,
    /// Conditions whose `#if` is written and whose `#endif` is not.
    written: Vec<String>,
    /// A blank line is due before the next line.
    blank: bool,
    /// The text ends inside a line.
    mid_line: bool,
}

impl Header {
    pub fn push_str(&mut self, s: &str) {
        for piece in s.split_inclusive('\n') {
            if !self.mid_line {
                if piece.trim().is_empty() {
                    self.blank = !self.text.is_empty();
                    continue;
                }
                self.sync_guards();
            }
            self.text.push_str(piece);
            self.mid_line = !piece.ends_with('\n');
        }
    }

    pub fn push(&mut self, c: char) {
        self.push_str(c.encode_utf8(&mut [0; 4]));
    }

    /// Before a line: close the written guards it is outside of, write the
    /// blank line due, and open the guards it is inside of.
    fn sync_guards(&mut self) {
        let kept = (self.written.iter())
            .zip(&self.entered)
            .take_while(|(written, entered)| written == entered)
            .count();
        for _ in kept..self.written.len() {
            self.text.push_str("#endif\n");
        }
        if std::mem::take(&mut self.blank) {
            self.text.push('\n');
        }
        for cond in &self.entered[kept..] {
            self.text.push_str(&format!("#if {cond}\n"));
        }
        self.written.clone_from(&self.entered);
    }

    pub fn finish(self) -> String {
        assert!(
            self.written.is_empty(),
            "ffier: a header ends inside a guard"
        );
        self.text
    }
}

/// Emit constant-true bodies directly, omit constant-false bodies, and guard
/// bodies whose predicates remain unresolved.
pub fn block(
    out: &mut Header,
    assumptions: &Assumptions,
    cfg: Option<&Cfg>,
    body: impl FnOnce(&mut Header),
) {
    let Some(cfg) = cfg else {
        return body(out);
    };
    match assumptions.constant(cfg) {
        Some(true) => body(out),
        Some(false) => {}
        None => {
            out.entered.push(expression(assumptions, cfg));
            body(out);
            out.entered.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards_are_written_only_around_lines_and_shared_by_neighbours() {
        let assumptions = Assumptions::new("ft", &Options::default()).unwrap();
        let windows = Some(&Cfg::Windows);
        let x86_64 = Cfg::TargetArch("x86_64".into());
        let x86_64 = Some(&x86_64);
        let mut out = Header::default();
        out.push_str("#define X 1\n");
        block(&mut out, &assumptions, windows, |out| {
            out.push_str("\n/* Section */\n\na;\n\n");
        });
        block(&mut out, &assumptions, windows, |out| {
            out.push_str("b;\n\n");
            block(out, &assumptions, x86_64, |_| {});
        });
        block(&mut out, &assumptions, x86_64, |_| {});
        for line in ["c;\n", "d;\n"] {
            block(&mut out, &assumptions, windows, |out| {
                block(out, &assumptions, x86_64, |out| out.push_str(line));
            });
        }
        out.push_str("\n\n#define Y 2\n\n");
        assert_eq!(
            out.finish(),
            "\
#define X 1

#if defined(_WIN32)
/* Section */

a;

b;

#if (defined(__x86_64__) || defined(_M_X64))
c;
d;
#endif
#endif

#define Y 2
"
        );
    }

    #[test]
    fn platform_guards_distinguish_exact_os_values() {
        let assumptions = Assumptions::new("ft", &Options::default()).unwrap();
        for (cfg, expected) in [
            (Cfg::Windows, "defined(_WIN32)"),
            (Cfg::Unix, "(defined(__unix__) || defined(__APPLE__))"),
            (
                Cfg::TargetOs("linux".into()),
                "(defined(__linux__) && !defined(__ANDROID__))",
            ),
            (
                Cfg::TargetOs("macos".into()),
                "(defined(__APPLE__) && TARGET_OS_OSX)",
            ),
            (
                Cfg::TargetOs("custom-os".into()),
                "defined(FT_CFG_TARGET_OS_CUSTOM_OS)",
            ),
            (
                Cfg::TargetArch("x86_64".into()),
                "(defined(__x86_64__) || defined(_M_X64))",
            ),
            (
                Cfg::TargetArch("aarch64".into()),
                "(defined(__aarch64__) || defined(_M_ARM64))",
            ),
            (
                Cfg::TargetArch("riscv64".into()),
                "(defined(__riscv) && defined(__riscv_xlen) && (__riscv_xlen == 64))",
            ),
            (
                Cfg::TargetArch("arm".into()),
                "(defined(__arm__) || defined(_M_ARM))",
            ),
            (
                Cfg::TargetArch("x86".into()),
                "(defined(__i386__) || defined(_M_IX86))",
            ),
            (Cfg::TargetArch("wasm32".into()), "defined(__wasm32__)"),
            (
                Cfg::TargetArch("custom-arch".into()),
                "defined(FT_CFG_TARGET_ARCH_CUSTOM_ARCH)",
            ),
        ] {
            assert_eq!(expression(&assumptions, &cfg), expected);
        }

        #[cfg(unix)]
        {
            use std::{
                io::Write,
                process::{Command, Stdio},
            };

            for (os, defines, enabled) in [
                ("linux", vec!["__linux__"], true),
                ("linux", vec!["__linux__", "__ANDROID__"], false),
                ("macos", vec!["__APPLE__", "TARGET_OS_OSX=1"], true),
                ("macos", vec!["__APPLE__", "TARGET_OS_OSX=0"], false),
            ] {
                let cfg = Cfg::TargetOs(os.into());
                for (cfg, expected) in [(cfg.clone(), enabled), (Cfg::Not(Box::new(cfg)), !enabled)]
                {
                    let mut compiler = Command::new("cc");
                    compiler.args(["-E", "-P", "-undef", "-x", "c", "-"]);
                    for define in &defines {
                        compiler.arg(format!("-D{define}"));
                    }
                    let mut child = compiler
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .spawn()
                        .unwrap();
                    writeln!(
                        child.stdin.take().unwrap(),
                        "#if {}\nenabled\n#else\ndisabled\n#endif",
                        expression(&assumptions, &cfg)
                    )
                    .unwrap();
                    let output = child.wait_with_output().unwrap();
                    assert!(output.status.success());
                    assert_eq!(
                        String::from_utf8(output.stdout).unwrap().trim(),
                        if expected { "enabled" } else { "disabled" }
                    );
                }
            }
        }
    }
}
