# gpac-rs

Rust build tooling for [GPAC](https://github.com/gpac/gpac). The initial scope is
**building libgpac from source**, not designing Rust bindings or a runtime API.

- [`gpac-src`](gpac-src/README.md): vendored static libraries and matching headers.
- `tests/build-test`: public C header, link, version/ABI, pointer-width, endian,
  and filter-session smoke tests for both releases.
- `.github/workflows/ci.yml`: native Linux/macOS/Windows, Zig cross-builds,
  FreeBSD and OmniOS VMs, and Android NDK compilation/link validation.
- `.agents/setup`: Debian orb Rust/Zig/QEMU preparation. No services or secrets
  are required. It is not intended for macOS.

Local checks (Rust and a C compiler/SDK required):

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace
cargo test --locked --workspace --all-features
cargo package --locked -p gpac-src
```

CI configuration is not a claim that every listed platform has passed. See the
crate's [platform status](gpac-src/README.md#platforms) for validation limits.
