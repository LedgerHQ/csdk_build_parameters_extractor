# Copilot Instructions

`cbpx` (C SDK Build Parameters Extractor) is a single-binary Rust CLI that extracts compiler `-D` defines and compiler flags from a Ledger C SDK application (via CMake presets or legacy `make --trace --dry-run`) and checks that the Rust SDK (`ledger-device-rust-sdk`) builds the C SDK with the same ones, apart from the differences listed in `allowed_differences.json`.

## Build, Run, and Test Commands

Build and run `cbpx` inside a Docker container started from `ghcr.io/ledgerhq/ledger-app-builder-dev/ledger-app-dev-tools:latest` (the image is usually available locally and the container is already running, providing the Ledger C SDKs, `*_SDK` environment variables, `cmake`, and `clang` toolchain).

```bash
# Build (debug / release) inside the container
cargo build
cargo build --release   # produces ./target/release/cbpx (required by test.sh)

# Run against a Ledger C app (must be invoked from repo root)
cargo run -- --app-path ../app-boilerplate --device apex_p --rust-sdk ../ledger-device-rust-sdk

# End-to-end check script (requires release build, ../app-boilerplate, and NANOSP_SDK)
./test.sh

# Rust unit tests (single test uses cargo's substring filter)
cargo test
cargo test <test_name>

# Lint and format checks
cargo clippy --all-targets
cargo fmt --check
```

## Architecture

`src/main.rs` (crate name `cbpx`, Rust 2021, `clap` derive CLI) extracts the C build parameters; `src/rust_sdk.rs` rebuilds the Rust SDK's and compares them:

1. Parses `--app-path` (`-a`), `--device` (`-d`), `--rust-sdk` and `--allowed-differences` (default `allowed_differences.json`).
2. Saves the current working directory and `chdir`s into `--app-path`.
3. Sets `TARGET` and `BOLOS_SDK` environment variables based on `--device`.
4. Extracts the compiler invocation:
   - **CMake apps (`CMakeLists.txt` present)**: runs `cmake --preset <target>`, reads `build/<target>/compile_commands.json`, and selects the first `.c` entry compiled with `clang`.
   - **Legacy Makefile apps (fallback)**: runs `make --trace --dry-run` and takes the first line containing `"clang -c"`.
5. Restores the original working directory and shell-tokenizes the compile command with `shlex`:
   - `-D...` tokens: strips `-D`, splits on the first `=`, skips names listed in `FILTERED_DEFINES`, and writes `#define NAME` or `#define NAME VALUE` to `./c_sdk_build_<device>.defines`.
   - `-I...` tokens: ignored.
   - All other `-...` tokens: deduplicated (preserving first-seen order) and written one per line to `./c_sdk_build_<device>.cflags`.
6. Rebuilds the defines and cflags `ledger_secure_sdk_sys/build.rs` passes to the compiler (the `devices/<device>` files, the `HAVE_*` defines of the C SDK's `Makefile.conf.cx` plus `NATIVE_LITTLE_ENDIAN`, and the NBGL defines on Nano), compares them by name and value with the C build's, prints a report and exits with code `1` on any difference not listed in `allowed_differences.json`.

## Key Conventions

### Device-to-SDK Environment Mapping

Each `--device` value requires its corresponding SDK environment variable to be set (missing env vars panic via `.unwrap()`):

| `--device`  | `TARGET`  | Required env var |
|-------------|-----------|------------------|
| `nanox`     | `nanox`   | `NANOX_SDK`      |
| `nanosplus` | `nanos2`  | `NANOSP_SDK`     |
| `stax`      | `stax`    | `STAX_SDK`       |
| `flex`      | `flex`    | `FLEX_SDK`       |
| `apex_p`    | `apex_p`  | `APEX_P_SDK`     |

Note: `nanosplus` maps to `TARGET=nanos2` and `NANOSP_SDK` (not `NANOSPLUS_SDK`).

### Allowed Differences & Working Directory

- `cbpx` uses relative paths (`./c_sdk_build_<device>.*` and the default `allowed_differences.json`), so it must be executed from the repository root.
- Root-level `c_sdk_build_<device>.{cflags,defines}` files are gitignored outputs of the C build. When the C SDK flags or defines legitimately change, update the Rust SDK's `devices/<device>` files, or list the difference in `allowed_differences.json` with the reason it is fine.
- In `allowed_differences.json`, `"all"` applies to every device, other sections to one device; a key ending with `*` is a prefix. Entries that match no difference are reported as warnings.

### Filtering Rules

- `FILTERED_DEFINES` in `src/main.rs` excludes volatile version/build metadata macros (`MAJOR_VERSION`, `MINOR_VERSION`, `PATCH_VERSION`, `APPVERSION`, `SDK_VERSION`, `SDK_HASH`, `APP_INSTALL_PARAMS_DATA`) so the comparison remains deterministic.
- `_FILTERED_CFLAGS` is intentionally inactive (commented out in the extraction loop); all non-`-D`, non-`-I` flags starting with `-` are recorded.
