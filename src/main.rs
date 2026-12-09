use std::{
    collections::HashSet,
    env,
    fs::{self, File},
    io::Write,
    path::Path,
    process::Command,
};

use clap::Parser;
use serde::Deserialize;

mod rust_sdk;

// This program is used to extract build parameters from the Ledger C SDK.
// For CMake-based apps, it configures via `cmake --preset <target>` and reads
// `build/<target>/compile_commands.json`. For legacy Makefile-based apps, it
// runs `make --trace --dry-run` and processes the first `clang -c` command.
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Path to the application to build
    #[arg(short, long)]
    app_path: String,

    /// Target device (nanox, nanosplus, stax, flex, apex_p)
    #[arg(short, long)]
    device: String,

    /// Path to a ledger-device-rust-sdk checkout. When given, the build
    /// parameters are compared with the ones its ledger_secure_sdk_sys build
    /// script uses to build the C SDK, instead of the files in references/.
    #[arg(long)]
    rust_sdk: Option<String>,

    /// With --rust-sdk: JSON file listing the differences allowed between the
    /// C build and the Rust SDK, each with the reason it is fine.
    #[arg(long, default_value = "allowed_differences.json")]
    allowed_differences: String,
}

#[derive(Deserialize, Debug)]
struct CompileCommand {
    command: String,
    file: String,
}

const FILTERED_DEFINES: [&str; 7] = [
    // "APPNAME",
    // "HAVE_SWAP",
    // "PRINTF\\(...\\)",
    "MAJOR_VERSION",
    "MINOR_VERSION",
    "PATCH_VERSION",
    // "API_LEVEL",
    // "TARGET",
    // "TARGET_NAME",
    "APPVERSION",
    // "SDK_NAME",
    "SDK_VERSION",
    "SDK_HASH",
    // "HAVE_NES_CRYPT",
    // "HAVE_ST_AES",
    // "NATIVE_LITTLE_ENDIAN",
    // "HAVE_CRC",
    // "HAVE_HASH",
    // "HAVE_RIPEMD160",
    // "HAVE_SHA224",
    // "HAVE_SHA256",
    // "HAVE_SHA3",
    // "HAVE_SHA384",
    // "HAVE_SHA512",
    // "HAVE_SHA512_WITH_BLOCK_ALT_METHOD",
    // "HAVE_SHA512_WITH_BLOCK_ALT_METHOD_M0",
    // "HAVE_BLAKE2",
    // "HAVE_HMAC",
    // "HAVE_PBKDF2",
    // "HAVE_AES",
    // "HAVE_MATH",
    // "HAVE_RNG",
    // "HAVE_RNG_RFC6979",
    // "HAVE_RNG_SP800_90A",
    // "HAVE_ECC",
    // "HAVE_ECC_WEIERSTRASS",
    // "HAVE_ECC_TWISTED_EDWARDS",
    // "HAVE_ECC_MONTGOMERY",
    // "HAVE_SECP256K1_CURVE",
    // "HAVE_SECP256R1_CURVE",
    // "HAVE_SECP384R1_CURVE",
    // "HAVE_SECP521R1_CURVE",
    // "HAVE_FR256V1_CURVE",
    // "HAVE_STARK256_CURVE",
    // "HAVE_BRAINPOOL_P256R1_CURVE",
    // "HAVE_BRAINPOOL_P256T1_CURVE",
    // "HAVE_BRAINPOOL_P320R1_CURVE",
    // "HAVE_BRAINPOOL_P320T1_CURVE",
    // "HAVE_BRAINPOOL_P384R1_CURVE",
    // "HAVE_BRAINPOOL_P384T1_CURVE",
    // "HAVE_BRAINPOOL_P512R1_CURVE",
    // "HAVE_BRAINPOOL_P512T1_CURVE",
    // "HAVE_BLS12_381_G1_CURVE",
    // "HAVE_CV25519_CURVE",
    // "HAVE_CV448_CURVE",
    // "HAVE_ED25519_CURVE",
    // "HAVE_ED448_CURVE",
    // "HAVE_ECDH",
    // "HAVE_ECDSA",
    // "HAVE_EDDSA",
    // "HAVE_ECSCHNORR",
    // "HAVE_X25519",
    // "HAVE_X448",
    // "HAVE_AES_GCM",
    // "HAVE_CMAC",
    // "HAVE_AES_SIV",
    "APP_INSTALL_PARAMS_DATA",
];

fn resolve_target_and_sdk(device: &str) -> (&'static str, &'static str) {
    match device {
        "nanox" => ("nanox", "NANOX_SDK"),
        "nanosplus" => ("nanos2", "NANOSP_SDK"),
        "stax" => ("stax", "STAX_SDK"),
        "flex" => ("flex", "FLEX_SDK"),
        "apex_p" => ("apex_p", "APEX_P_SDK"),
        _ => panic!(
            "Unsupported device type '{}'. Supported types are: nanox, nanosplus, stax, flex, apex_p.",
            device
        ),
    }
}

fn select_compile_command(entries: &[CompileCommand]) -> Option<&str> {
    entries
        .iter()
        .find(|e| e.file.ends_with(".c") && e.command.contains("clang"))
        .or_else(|| entries.iter().find(|e| e.command.contains("clang")))
        .map(|e| e.command.as_str())
}

fn extract_cmake_command(target: &str) -> String {
    let output = Command::new("cmake")
        .args(["--preset", target])
        .output()
        .expect("Failed to execute cmake");

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        panic!(
            "cmake --preset {} failed (status: {}):\n{}\n{}",
            target, output.status, stdout, stderr
        );
    }

    let compile_commands_path = Path::new("build").join(target).join("compile_commands.json");
    let json_content = fs::read_to_string(&compile_commands_path).unwrap_or_else(|e| {
        panic!(
            "Failed to read {}: {}",
            compile_commands_path.display(),
            e
        )
    });

    let entries: Vec<CompileCommand> =
        serde_json::from_str(&json_content).expect("Failed to parse compile_commands.json");

    select_compile_command(&entries)
        .expect("No clang C compile command found in compile_commands.json")
        .to_string()
}

fn extract_make_command() -> String {
    let output = Command::new("make")
        .args(["--trace", "--dry-run"])
        .output()
        .expect("Failed to execute make");

    let s_out = String::from_utf8_lossy(&output.stdout);
    s_out
        .lines()
        .find(|line| line.contains("clang -c"))
        .expect("No 'clang -c' line found in make output")
        .to_string()
}

fn extract_build_parameters(command: &str) -> (Vec<String>, Vec<String>) {
    let tokens = shlex::split(command)
        .unwrap_or_else(|| command.split_whitespace().map(str::to_string).collect());

    let mut defines = Vec::new();
    let mut cflags = Vec::new();
    let mut seen_cflags = HashSet::new();

    for word in tokens {
        if let Some(rest) = word.strip_prefix("-D") {
            let (name, value) = match rest.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (rest, None),
            };
            if !FILTERED_DEFINES.contains(&name) {
                match value {
                    Some(v) => defines.push(format!("#define {} {}", name, v)),
                    None => defines.push(format!("#define {}", name)),
                }
            }
        } else if word.starts_with("-I") {
            continue;
        } else if word.starts_with('-') && seen_cflags.insert(word.clone()) {
            cflags.push(word);
        }
    }

    (defines, cflags)
}

/// Flags ignored when comparing cflags against the references: they only
/// drive dependency-file generation or name the input and output files, and
/// do not affect the compiled code.
const IGNORED_CFLAGS_IN_COMPARISON: [&str; 5] = ["-MMD", "-MF", "-MT", "-c", "-o"];

/// Flag prefixes ignored when comparing cflags: they embed the absolute path of
/// the app on disk (e.g. `-fmacro-prefix-map=/path/to/app/=`), so they differ
/// from one checkout to another without affecting the compiled code.
const IGNORED_CFLAG_PREFIXES_IN_COMPARISON: [&str; 1] = ["-fmacro-prefix-map="];

/// Normalizes a cflags file for comparison: drops dependency-generation flags
/// and app-path-dependent flags, removes the quotes around the `--sysroot=`
/// value and ignores flag order.
fn normalize_cflags(contents: &str) -> Vec<String> {
    let mut flags: Vec<String> = contents
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !IGNORED_CFLAGS_IN_COMPARISON.contains(line)
                && !IGNORED_CFLAG_PREFIXES_IN_COMPARISON
                    .iter()
                    .any(|prefix| line.starts_with(prefix))
        })
        .map(|line| match line.strip_prefix("--sysroot=") {
            Some(value) => format!("--sysroot={}", value.trim_matches('"')),
            None => line.to_string(),
        })
        .collect();
    flags.sort();
    flags
}

fn main() {
    let args = Args::parse();
    let cur_dir = env::current_dir().expect("Failed to get current directory");

    let path = Path::new(&args.app_path);
    env::set_current_dir(path).expect("Failed to set current directory");

    let (target, sdk_env) = resolve_target_and_sdk(args.device.as_str());
    env::set_var("TARGET", target);
    let sdk_path = env::var(sdk_env)
        .unwrap_or_else(|_| panic!("Environment variable {} is not set", sdk_env));
    env::set_var("BOLOS_SDK", &sdk_path);

    let compile_cmd = if Path::new("CMakeLists.txt").exists() {
        extract_cmake_command(target)
    } else {
        extract_make_command()
    };

    env::set_current_dir(cur_dir).expect("Failed to reset current directory");

    let (defines, cflags) = extract_build_parameters(&compile_cmd);

    let mut define_file = File::create(format!("./c_sdk_build_{}.defines", args.device.as_str()))
        .expect("Failed to create file");
    for line in &defines {
        writeln!(define_file, "{}", line).unwrap();
    }

    let mut cflags_file = File::create(format!("./c_sdk_build_{}.cflags", args.device.as_str()))
        .expect("Failed to create cflags file");
    for line in &cflags {
        writeln!(cflags_file, "{}", line).unwrap();
    }

    if let Some(rust_sdk_path) = &args.rust_sdk {
        let ok = compare_with_rust_sdk(
            &args,
            Path::new(rust_sdk_path),
            Path::new(&sdk_path),
            &defines,
            &cflags,
        );
        if !ok {
            std::process::exit(1);
        }
        return;
    }

    // Compare output files with reference files
    let ref_define_file = format!("references/c_sdk_build_{}.defines", args.device.as_str());
    let ref_cflags_file = format!("references/c_sdk_build_{}.cflags", args.device.as_str());
    let curr_define_file = format!("c_sdk_build_{}.defines", args.device.as_str());
    let curr_cflags_file = format!("c_sdk_build_{}.cflags", args.device.as_str());

    let curr_define_contents =
        fs::read_to_string(&curr_define_file).expect("Failed to read current defines file");
    let curr_cflags_contents =
        fs::read_to_string(&curr_cflags_file).expect("Failed to read current cflags file");
    let ref_define_contents =
        fs::read_to_string(&ref_define_file).expect("Failed to read reference defines file");
    let ref_cflags_contents =
        fs::read_to_string(&ref_cflags_file).expect("Failed to read reference cflags file");

    if curr_define_contents != ref_define_contents {
        eprintln!(
            "Current defines file does not match reference for target {}",
            args.device.as_str()
        );
        std::process::exit(1);
    }

    if normalize_cflags(&curr_cflags_contents) != normalize_cflags(&ref_cflags_contents) {
        eprintln!(
            "Current cflags file does not match reference for target {}",
            args.device.as_str()
        );
        std::process::exit(1);
    }
}

/// Compares the C build parameters with the ones the Rust SDK uses, prints
/// a report and returns whether every difference is allowed.
fn compare_with_rust_sdk(
    args: &Args,
    rust_sdk_path: &Path,
    c_sdk_path: &Path,
    defines: &[String],
    cflags: &[String],
) -> bool {
    let device = args.device.as_str();
    let rust = rust_sdk::rust_sdk_parameters(rust_sdk_path, device, c_sdk_path);
    let allowed = rust_sdk::load_allowed_differences(Path::new(&args.allowed_differences));

    let c_defines = rust_sdk::parse_c_defines(defines);
    let c_cflags = normalize_cflags(&cflags.join("\n")).into_iter().collect();
    let differences = rust_sdk::compare(&c_defines, &c_cflags, &rust);
    let report = rust_sdk::classify(&differences, &allowed, device);

    println!("== {device}: C build vs Rust SDK");
    for line in &rust.dropped_define_lines {
        println!("  ERROR  ignored by build.rs (it only reads 2 or 3 words): {line}");
    }
    for difference in &report.unexpected {
        println!("  ERROR  {}", difference.description);
    }
    for (difference, reason) in &report.allowed {
        println!("  allowed  {} ({})", difference.description, reason);
    }
    for (kind, pattern) in &report.stale {
        let kind = match kind {
            rust_sdk::Kind::Define => "define",
            rust_sdk::Kind::Cflag => "cflag",
        };
        println!("  warning  allowed {kind} '{pattern}' matches no difference: remove it?");
    }

    let ok = report.unexpected.is_empty() && rust.dropped_define_lines.is_empty();
    if ok {
        println!("  OK: no unexpected difference");
    } else {
        eprintln!(
            "C SDK build parameters of the Rust SDK do not match the C build for target {device}"
        );
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_cmake_defines_and_deduplicates_cflags() {
        let cmd = r#"/usr/bin/clang --target=arm-none-eabi -DAPI_LEVEL=27 -DAPPNAME=\"Boilerplate\" -DAPPVERSION=\"2.5.0\" -DAPP_METADATA_COPYRIGHT="\"(c) 2026 Ledger SAS\"" -DMAJOR_VERSION=2 -DSDK_HASH=\"abc\" -DHAVE_SWAP -I/opt/sdk/include -mcpu=cortex-m35p+nodsp -mlittle-endian -mcpu=cortex-m35p+nodsp -mlittle-endian "-DPRINTF(...)=" -Oz -o app.c.obj -c app.c"#;

        let (defines, cflags) = extract_build_parameters(cmd);

        assert_eq!(
            defines,
            vec![
                "#define API_LEVEL 27",
                r#"#define APPNAME "Boilerplate""#,
                r#"#define APP_METADATA_COPYRIGHT "(c) 2026 Ledger SAS""#,
                "#define HAVE_SWAP",
                "#define PRINTF(...) ",
            ]
        );
        assert_eq!(
            cflags,
            vec![
                "--target=arm-none-eabi",
                "-mcpu=cortex-m35p+nodsp",
                "-mlittle-endian",
                "-Oz",
                "-o",
                "-c",
            ]
        );
    }

    #[test]
    fn normalize_cflags_ignores_order_sysroot_quotes_and_dep_flags() {
        let generated = "--target=arm-none-eabi\n--sysroot=/usr/lib/arm-none-eabi\n-Oz\n";
        let reference =
            "-Oz\n--sysroot=\"/usr/lib/arm-none-eabi\"\n-MMD\n-MT\n--target=arm-none-eabi\n-MF\n";

        assert_eq!(normalize_cflags(generated), normalize_cflags(reference));
        assert_ne!(
            normalize_cflags(generated),
            normalize_cflags("--target=arm-none-eabi\n--sysroot=/usr/lib/arm-none-eabi\n-Oz\n-flto\n")
        );
    }

    #[test]
    fn normalize_cflags_ignores_app_path_macro_prefix_map() {
        let generated = "-Oz\n-fmacro-prefix-map=/apps/apps/app-boilerplate/=\n";
        assert_eq!(normalize_cflags(generated), normalize_cflags("-Oz\n"));
    }

    #[test]
    fn selects_first_c_clang_entry() {
        let entries = vec![
            CompileCommand {
                command: "/usr/bin/clang -c foo.S".to_string(),
                file: "foo.S".to_string(),
            },
            CompileCommand {
                command: "/usr/bin/clang -c app.c".to_string(),
                file: "src/app.c".to_string(),
            },
        ];

        assert_eq!(
            select_compile_command(&entries),
            Some("/usr/bin/clang -c app.c")
        );
    }
}
