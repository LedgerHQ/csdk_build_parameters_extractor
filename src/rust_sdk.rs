//! Compares the build parameters of a C app with the ones the Rust SDK
//! (`ledger_secure_sdk_sys/build.rs` in ledger-device-rust-sdk) uses to build
//! the C SDK, with a list of differences that are allowed on purpose.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde::Deserialize;

/// Define name -> value (`None` for a define without a value).
pub type Defines = BTreeMap<String, Option<String>>;

/// Parses the `#define NAME VALUE` lines extracted from the C build. The
/// value is everything after the name, so it may contain spaces.
pub fn parse_c_defines<S: AsRef<str>>(lines: &[S]) -> Defines {
    lines
        .iter()
        .filter_map(|line| line.as_ref().trim().strip_prefix("#define "))
        .map(|rest| match rest.trim().split_once(char::is_whitespace) {
            Some((name, value)) => (name.to_string(), Some(value.trim().to_string())),
            None => (rest.trim().to_string(), None),
        })
        .map(|(name, value)| (name, value.filter(|v| !v.is_empty())))
        .collect()
}

/// Parses a Rust SDK `.defines` file the way `header2define` in `build.rs`
/// does: a `#define` line is used only when it has 2 or 3 whitespace-separated
/// words. Returns the defines and the `#define` lines `build.rs` silently drops.
pub fn parse_rust_defines(contents: &str) -> (Defines, Vec<String>) {
    let mut defines = Defines::new();
    let mut dropped = Vec::new();
    for line in contents.lines() {
        if !line.trim_start().starts_with("#define") {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts.len() {
            2 => {
                defines.insert(parts[1].to_string(), None);
            }
            3 => {
                defines.insert(parts[1].to_string(), Some(parts[2].to_string()));
            }
            _ => dropped.push(line.trim().to_string()),
        }
    }
    (defines, dropped)
}

/// The defines `build.rs` (`SDKBuilder::cxdefines`) adds from the C SDK's
/// `Makefile.conf.cx`: every word starting with `HAVE` on a non-comment line,
/// plus `NATIVE_LITTLE_ENDIAN`.
pub fn cx_defines(makefile_conf_cx: &str) -> Vec<String> {
    let mut defines: Vec<String> = makefile_conf_cx
        .lines()
        .filter(|line| !line.starts_with('#'))
        .flat_map(str::split_whitespace)
        .filter(|word| word.starts_with("HAVE"))
        .map(str::to_owned)
        .collect();
    defines.push("NATIVE_LITTLE_ENDIAN".to_string());
    defines
}

/// The C SDK build parameters of the Rust SDK for one device.
pub struct RustSdkParameters {
    pub defines: Defines,
    pub cflags: BTreeSet<String>,
    /// `#define` lines of the `.defines` file that `build.rs` ignores.
    pub dropped_define_lines: Vec<String>,
}

/// Rebuilds the defines and cflags `build.rs` passes to the C compiler for
/// `device`, with the default features plus `nano_nbgl` (app-boilerplate
/// uses NBGL on Nano devices too).
pub fn rust_sdk_parameters(rust_sdk: &Path, device: &str, c_sdk: &Path) -> RustSdkParameters {
    let device_dir = rust_sdk
        .join("ledger_secure_sdk_sys")
        .join("devices")
        .join(device);
    let read = |path: &Path| {
        fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {}", path.display(), e))
    };

    let (mut defines, dropped_define_lines) =
        parse_rust_defines(&read(&device_dir.join(format!("c_sdk_build_{device}.defines"))));
    if matches!(device, "nanox" | "nanosplus") {
        for name in ["HAVE_NBGL", "NBGL_STEP", "NBGL_USE_CASE"] {
            defines.insert(name.to_string(), None);
        }
    }
    for name in cx_defines(&read(&c_sdk.join("Makefile.conf.cx"))) {
        defines.insert(name, None);
    }

    // cc::Build passes each line to clang as is, without a shell: quotes are
    // not removed, so they are kept here too.
    let cflags = read(&device_dir.join(format!("c_sdk_build_{device}.cflags")))
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();

    RustSdkParameters {
        defines,
        cflags,
        dropped_define_lines,
    }
}

/// The differences allowed for a set of devices: key (define name or cflag,
/// `*` at the end for a prefix) -> why the difference is fine.
#[derive(Deserialize, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct AllowedSection {
    #[serde(default)]
    pub defines: BTreeMap<String, String>,
    #[serde(default)]
    pub cflags: BTreeMap<String, String>,
}

/// The allowed-differences file: `"all"` applies to every device, other keys
/// are device names.
pub type AllowedDifferences = BTreeMap<String, AllowedSection>;

pub const DEVICES: [&str; 5] = ["nanox", "nanosplus", "stax", "flex", "apex_p"];

pub fn load_allowed_differences(path: &Path) -> AllowedDifferences {
    let contents = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {}", path.display(), e));
    let allowed: AllowedDifferences = serde_json::from_str(&contents)
        .unwrap_or_else(|e| panic!("Failed to parse {}: {}", path.display(), e));
    for key in allowed.keys() {
        if key != "all" && !DEVICES.contains(&key.as_str()) {
            panic!(
                "Unknown section '{}' in {}: expected 'all' or one of {:?}",
                key,
                path.display(),
                DEVICES
            );
        }
    }
    allowed
}

fn matches(pattern: &str, key: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => key.starts_with(prefix),
        None => pattern == key,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Define,
    Cflag,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Difference {
    pub kind: Kind,
    pub key: String,
    pub description: String,
}

fn show(name: &str, value: &Option<String>) -> String {
    match value {
        Some(v) => format!("{name}={v}"),
        None => name.to_string(),
    }
}

pub fn compare(
    c_defines: &Defines,
    c_cflags: &BTreeSet<String>,
    rust: &RustSdkParameters,
) -> Vec<Difference> {
    let mut differences = Vec::new();
    for (name, value) in c_defines {
        match rust.defines.get(name) {
            None => differences.push(Difference {
                kind: Kind::Define,
                key: name.clone(),
                description: format!("define {} is missing in the Rust SDK", show(name, value)),
            }),
            Some(rust_value) if rust_value != value => differences.push(Difference {
                kind: Kind::Define,
                key: name.clone(),
                description: format!(
                    "define {} differs: {} in the C build, {} in the Rust SDK",
                    name,
                    show(name, value),
                    show(name, rust_value)
                ),
            }),
            Some(_) => {}
        }
    }
    for (name, value) in &rust.defines {
        if !c_defines.contains_key(name) {
            differences.push(Difference {
                kind: Kind::Define,
                key: name.clone(),
                description: format!("define {} is only in the Rust SDK", show(name, value)),
            });
        }
    }
    for flag in c_cflags.difference(&rust.cflags) {
        differences.push(Difference {
            kind: Kind::Cflag,
            key: flag.clone(),
            description: format!("cflag {flag} is missing in the Rust SDK"),
        });
    }
    for flag in rust.cflags.difference(c_cflags) {
        differences.push(Difference {
            kind: Kind::Cflag,
            key: flag.clone(),
            description: format!("cflag {flag} is only in the Rust SDK"),
        });
    }
    differences
}

pub struct Report<'a> {
    /// Differences not covered by the allowed-differences file.
    pub unexpected: Vec<&'a Difference>,
    /// Allowed differences, with the reason given for each.
    pub allowed: Vec<(&'a Difference, &'a str)>,
    /// Allowed-differences entries that match no difference for this device.
    pub stale: Vec<(Kind, &'a str)>,
}

pub fn classify<'a>(
    differences: &'a [Difference],
    allowed: &'a AllowedDifferences,
    device: &str,
) -> Report<'a> {
    let sections: Vec<&AllowedSection> = ["all", device]
        .iter()
        .filter_map(|key| allowed.get(*key))
        .collect();
    let entries: Vec<(Kind, &str, &str)> = sections
        .iter()
        .flat_map(|s| {
            s.defines
                .iter()
                .map(|(p, r)| (Kind::Define, p.as_str(), r.as_str()))
                .chain(s.cflags.iter().map(|(p, r)| (Kind::Cflag, p.as_str(), r.as_str())))
        })
        .collect();

    let mut report = Report {
        unexpected: Vec::new(),
        allowed: Vec::new(),
        stale: Vec::new(),
    };
    for difference in differences {
        match entries
            .iter()
            .find(|(kind, pattern, _)| *kind == difference.kind && matches(pattern, &difference.key))
        {
            Some((_, _, reason)) => report.allowed.push((difference, reason)),
            None => report.unexpected.push(difference),
        }
    }
    for (kind, pattern, _) in &entries {
        if !differences
            .iter()
            .any(|d| d.kind == *kind && matches(pattern, &d.key))
        {
            report.stale.push((*kind, pattern));
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_c_defines_with_spaces_in_values() {
        let defines = parse_c_defines(&[
            "#define HAVE_BLE",
            r#"#define APP_METADATA_COPYRIGHT "(c) 2026 Ledger SAS""#,
            "#define PRINTF(...) ",
        ]);
        assert_eq!(defines["HAVE_BLE"], None);
        assert_eq!(
            defines["APP_METADATA_COPYRIGHT"].as_deref(),
            Some(r#""(c) 2026 Ledger SAS""#)
        );
        assert_eq!(defines["PRINTF(...)"], None);
    }

    #[test]
    fn parses_rust_defines_like_build_rs() {
        let (defines, dropped) = parse_rust_defines(
            "#define HAVE_BLE_APDU \n#define __IO volatile\n#define A \"x y\"\n// comment\n",
        );
        assert_eq!(defines["HAVE_BLE_APDU"], None);
        assert_eq!(defines["__IO"].as_deref(), Some("volatile"));
        assert!(!defines.contains_key("A"));
        assert_eq!(dropped, vec!["#define A \"x y\""]);
    }

    #[test]
    fn extracts_cx_defines() {
        let conf = "# HAVE_COMMENTED\nDEFINES += HAVE_SHA256 HAVE_ECC\nX = HAVE_AES\n";
        assert_eq!(
            cx_defines(conf),
            vec!["HAVE_SHA256", "HAVE_ECC", "HAVE_AES", "NATIVE_LITTLE_ENDIAN"]
        );
    }

    fn rust(defines: &[(&str, Option<&str>)], cflags: &[&str]) -> RustSdkParameters {
        RustSdkParameters {
            defines: defines
                .iter()
                .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
                .collect(),
            cflags: cflags.iter().map(|s| s.to_string()).collect(),
            dropped_define_lines: Vec::new(),
        }
    }

    #[test]
    fn compares_and_classifies_differences() {
        let c_defines = parse_c_defines(&[
            "#define SAME",
            "#define APPNAME \"Boilerplate\"",
            "#define VALUE 1",
            "#define MISSING",
        ]);
        let c_cflags: BTreeSet<String> = ["-Oz", "-flto", "-Wall"].iter().map(|s| s.to_string()).collect();
        let rust = rust(
            &[("SAME", None), ("VALUE", Some("2")), ("EXTRA", None)],
            &["-Oz", "-Wno-foo"],
        );

        let differences = compare(&c_defines, &c_cflags, &rust);
        let keys: Vec<&str> = differences.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(keys, vec!["APPNAME", "MISSING", "VALUE", "EXTRA", "-Wall", "-flto", "-Wno-foo"]);

        let allowed: AllowedDifferences = serde_json::from_str(
            r#"{
                "all": { "defines": { "APP*": "app metadata", "UNUSED": "stale" }, "cflags": { "-W*": "warnings" } },
                "stax": { "defines": { "EXTRA": "stax only" } }
            }"#,
        )
        .unwrap();

        let report = classify(&differences, &allowed, "nanox");
        let unexpected: Vec<&str> = report.unexpected.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(unexpected, vec!["MISSING", "VALUE", "EXTRA", "-flto"]);
        assert_eq!(report.allowed.len(), 3);
        assert_eq!(report.stale, vec![(Kind::Define, "UNUSED")]);

        let report = classify(&differences, &allowed, "stax");
        assert!(!report.unexpected.iter().any(|d| d.key == "EXTRA"));
    }
}
