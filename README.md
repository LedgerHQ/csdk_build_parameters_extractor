# csdk_build_parameters_extractor
C SDK Build parameters Extractor

## Usage

Compare the C SDK build parameters of a C app with the ones the Rust SDK uses
to build the C SDK
(`ledger_secure_sdk_sys/devices/<device>/c_sdk_build_<device>.{defines,cflags}`,
plus the `HAVE_*` defines its `build.rs` reads from the C SDK's `Makefile.conf.cx`):

```sh
cbpx --app-path ../app-boilerplate --device stax --rust-sdk ../ledger-device-rust-sdk
```

Differences that are fine on purpose are listed in `allowed_differences.json`,
each with its reason, under `"all"` or a device name. A key ending with `*`
matches every define or cflag starting with it. Any other difference fails
the check, and entries that no longer match anything are reported so they
can be removed.

The parameters of the C build are also written to
`c_sdk_build_<device>.{defines,cflags}` in the current directory.

The SDK path is read from `NANOX_SDK`, `NANOSP_SDK`, `STAX_SDK`, `FLEX_SDK`
or `APEX_P_SDK`, depending on the device.
