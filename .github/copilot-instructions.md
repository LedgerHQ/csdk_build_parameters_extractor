# Copilot Instructions

`cbpx` (C SDK Build Parameters Extractor) is a single-binary Rust CLI that extracts compiler `-D` defines and compiler flags from a Ledger C SDK application (via CMake presets or legacy `make --trace --dry-run`) and verifies them against committed reference snapshots in `references/`.

## Build, Run, and Test Commands

Build and run `cbpx` inside a Docker container started from `ghcr.io/ledgerhq/ledger-app-builder-dev/ledger-app-dev-tools:latest` (the image is usually available locally and the container is already running, providing the Ledger C SDKs, `*_SDK` environment variables, `cmake`, and `clang` toolchain).

```bash
# Build (debug / release) inside the container
cargo build
cargo build --release   # produces ./target/release/cbpx (required by test.sh)

# Run against a Ledger C app (must be invoked from repo root)
cargo run -- --app-path ../app-boilerplate --device apex_p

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

Everything lives in `src/main.rs` (crate name `cbpx`, Rust 2021, `clap` derive CLI):

1. Parses `--app-path` (`-a`) and `--device` (`-d`).
2. Saves the current working directory and `chdir`s into `--app-path`.
3. Sets `TARGET` and `BOLOS_SDK` environment variables based on `--device`.
4. Extracts the compiler invocation:
   - **CMake apps (`CMakeLists.txt` present)**: runs `cmake --preset <target>`, reads `build/<target>/compile_commands.json`, and selects the first `.c` entry compiled with `clang`.
   - **Legacy Makefile apps (fallback)**: runs `make --trace --dry-run` and takes the first line containing `"clang -c"`.
5. Restores the original working directory and shell-tokenizes the compile command with `shlex`:
   - `-D...` tokens: strips `-D`, splits on the first `=`, skips names listed in `FILTERED_DEFINES`, and writes `#define NAME` or `#define NAME VALUE` to `./c_sdk_build_<device>.defines`.
   - `-I...` tokens: ignored.
   - All other `-...` tokens: deduplicated (preserving first-seen order) and written one per line to `./c_sdk_build_<device>.cflags`.
6. Compares the generated `./c_sdk_build_<device>.{defines,cflags}` by exact string equality against `references/c_sdk_build_<device>.{defines,cflags}` and exits with code `1` on any mismatch.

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

### Reference Snapshots & Working Directory

- `cbpx` uses relative paths (`./c_sdk_build_<device>.*` and `references/c_sdk_build_<device>.*`), so it must be executed from the repository root.
- Root-level `c_sdk_build_<device>.{cflags,defines}` files are gitignored build outputs. When Ledger C SDK flags or defines legitimately change, update the committed files under `references/`.
- Reference files are generated against `app-boilerplate` and compared via strict byte-for-byte equality (order and whitespace matter).

### Filtering Rules

- `FILTERED_DEFINES` in `src/main.rs` excludes volatile version/build metadata macros (`MAJOR_VERSION`, `MINOR_VERSION`, `PATCH_VERSION`, `APPVERSION`, `SDK_VERSION`, `SDK_HASH`, `APP_INSTALL_PARAMS_DATA`) so snapshots remain deterministic.
- `_FILTERED_CFLAGS` is intentionally inactive (commented out in the extraction loop); all non-`-D`, non-`-I` flags starting with `-` are recorded.
