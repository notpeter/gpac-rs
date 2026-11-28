# gpac-src

Build-script helper that compiles a vendored GPAC release into a static library.
It provides no runtime bindings and does not declare `links = "gpac"`; a future
sys crate should own that Cargo linkage identity.

## Releases

| Selection | GPAC tag | ABI |
|---|---|---|
| `Version::V26_02_0` | v26.02.0 | 16.5 |
| `Version::V26_07_0` | v26.07.0 | 16.21 |

Version selection is explicit, not additive Cargo features. A consuming sys crate
must select one ABI for its dependency graph.

## Build API

Example consumer `build.rs`:

```rust,ignore
fn main() {
    let artifacts = gpac_src::Build::new(gpac_src::Version::V26_07_0).build();
    // artifacts.include_dir(): configured public C headers
    // artifacts.lib_dir(): static archive directory
    artifacts.print_cargo_metadata();
}
```

`Build::source_dir(path)` substitutes an experimental local checkout. It copies
`include`, `src`, and `modules/dektec_out` into `OUT_DIR` and never modifies the
checkout. Its layout must remain compatible with these releases. The selected
`Version` is ignored for source selection when a checkout is supplied; the
checkout's version header controls its ABI and the revision is labeled `custom`.
Arbitrary remote revisions/forks are not fetched automatically.

`Artifacts::print_cargo_metadata()` emits the static archive search path and
target system libraries. Call it after emitting consumer C archives that reference
GPAC. Build failures panic with the underlying I/O/compiler diagnostic.

## Build profile

The fixed profile includes built-in media/container parsing, ISO BMFF read/write,
filter engine, networking, threads, and built-in crypto. Optional external codecs,
TLS, zlib, graphics and font dependencies are not detected or enabled. QuickJS,
compositor, 3D, fonts, audio resampling, and remote monitoring are disabled. The
internal software rasterizer and scene support needed by built-in filters remain.
Static module registration is used; external modules are not bundled.

Compilation uses Cargo target OS, architecture, pointer width, and byte order,
not host probes. Sources are the union of explicit `LIBGPAC_*` object assignments
in upstream `src/Makefile`, excluding QuickJS/JS module objects. This is not a
general Make interpreter; custom layouts and changes to Makefile syntax may need
a port. Optional implementations are preprocessor-gated by the fixed profile.

Extraction uses Rust `tar`/`flate2`; C compilation uses `cc`. A normal build needs
no GPAC network download, upstream configure script, Make, shell, external tar,
or executed target programs. Cargo dependencies must already be cached for a
fully offline build.

## Platforms

Both releases have been compiled, linked, and run locally on ARM64 macOS.
Both also cross-compile and link for ARM64, i686, and big-endian PowerPC64 Linux
musl and x86-64 Windows GNU. GPAC 26.07 additionally cross-compiles and links for
Intel macOS, ARM64 iOS Simulator, and ARM64 Mac Catalyst. These cross-built
executables have not been run locally. Other platforms remain unverified until
their CI jobs pass.

Configured CI checks both releases on:

| Target | Validation configured |
|---|---|
| Linux, macOS, Windows hosted runners | Native build, link and runtime tests |
| ARM64, i686, big-endian PowerPC64 Linux musl | Zig compile/link; QEMU runtime |
| x86-64 Windows GNU | Zig compile/link only |
| x86-64 FreeBSD 14.3 | vmactions VM native compile/link/runtime |
| x86-64 OmniOS r151054 (illumos) | vmactions VM native compile/link/runtime |
| ARM64 and x86-64 Android, API 24 | NDK r27c compile/link only; no emulator |

The `cc` crate's compiler/archiver overrides (`CC_<target>`, `AR_<target>`,
`CFLAGS_<target>`) and Cargo linker configuration apply. Cross-compilers and
SDKs are supplied by the caller; cargo-zigbuild can supply compatible Zig targets.
Android requires an NDK; Apple targets require Xcode SDKs. No caller-side pointer
width or endian adjustment is needed.

Other BSDs, AIX, RISC-V, Windows ARM64, Apple simulator/device/Catalyst variants,
and historical i686 macOS are not promised working. Some need nonstandard Rust
toolchains or platform ports. **WASI and bare Wasm are explicitly rejected**:
GPAC currently requires POSIX/process/network APIs not supplied by those targets.

## Source and license

Vendored archives contain the source, public/internal headers, Makefile and
upstream license notices. Provenance and reproducible regeneration details are
in [`vendor/README.md`](vendor/README.md).

The Rust build helper is MIT licensed. GPAC is LGPL-2.1-or-later and retains its
upstream notices. Static linking does not remove LGPL source/relinking obligations;
distributors must assess and comply with the applicable license terms.
