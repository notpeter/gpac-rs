# gpac

Experimental Rust interface to **bundled GPAC 26.07.0**. This unpublished crate
provides a process-global runtime guard, owned graph specifications, and
thread-confined sessions. It builds through `gpac-src` and a small private C
bridge; consumer builds need a C compiler, not libclang or an installed GPAC.
The build helper still supports 26.02.0 separately; this runtime does not yet.
Native source modifications, including a fast-start output fix, are listed in
the [vendored source notes](../gpac-src/vendor/README.md).

## API

```rust,no_run
use gpac::{Graph, Runtime};

let runtime = Runtime::new()?;
let mut graph = Graph::new();
let source = graph.source("input.aac")?;
let destination = graph.destination("output.m4a")?;
graph.connect(&source, &destination)?;
runtime.session(graph)?.run()?;
# Ok::<(), gpac::Error>(())
```

| Type / operation | Contract |
|---|---|
| `Runtime::new()` | Initializes GPAC with ephemeral profile `"0"`. Returns `RuntimeInUse` while any runtime/session remains alive in the process; does not block waiting for another owner. |
| `Runtime::with_temp_directory(path)` | Initializes the same exclusive runtime with a literal UTF-8 directory for GPAC's temporary-file helper. Resolves the path now; does not check or create it during construction. |
| `Runtime::version()` | Returns the bundled native version. |
| `Graph::source(path)` / `destination(path)` | Literal UTF-8 file paths, resolved to absolute paths when added. Existing output files may be overwritten and parent directories created. |
| `Graph::source_bytes(bytes)` | Owns a complete byte input (moves a `Vec<u8>`, copies a slice). Detects format by content; no input file is created. Limited to `u32::MAX` bytes. |
| `Graph::destination_bytes(format, max_bytes)` | Captures one file selected by extension, e.g. `"m4a"`. Requires a byte-buffer limit; supports reads, seeks and patching. Additional files are rejected. |
| `Graph::source_url(url)` / `destination_url(url)` | Native GPAC URL/option syntax; no shell or subprocess. Not restricted to files. |
| `Graph::filter(spec)` | Native named-filter syntax, e.g. `mp4mx:frag`. Available filters depend on the build. |
| `Graph::connect(&source, &destination)` | Explicit directed link. IDs from other graphs are rejected. GPAC can insert adaptation filters between endpoints. |
| `Runtime::session(graph)` | Requires outgoing links for sources and incoming links for destinations, then consumes the specification and loads filters. Can already open inputs/create outputs; partial setup is cleaned up on error. No graph mutation or native filter handles are exposed afterward. Named filters may stand alone. |
| `Session::step()` | Executes one native scheduler step; returns `Pending` or sticky `Complete` when the scheduler drains/reaches EOS. May block on I/O/sleep. A failed session cannot resume. |
| `Session::run()` | Consumes the session, runs to end of stream, checks native run/connection/processing errors, destroys it, then checks memory-sink errors and returns `Outputs`. Live sources may run indefinitely. |
| `Outputs::take(&node)` | Takes a captured `Vec<u8>` once. Returns `None` for foreign IDs, non-memory nodes, or outputs already taken. Outputs do not retain the runtime. |
| `Session::cancel()` | Consumes and cancels without flushing. Partial outputs are not removed. Cancellation cannot interrupt an ongoing blocking native call. |
| `Session::drop()` | Cancels unfinished work and destroys native resources. It does not establish successful output completion. |

`Runtime`, `Session`, `Graph` and node IDs are `!Send + !Sync`. The session uses
zero additional scheduler workers, but filters may still perform blocking I/O or
use their own internal threads. Sessions retain runtime ownership, so dropping
the original runtime handle cannot shut down a live session. Global shutdown
occurs on the owner thread after the final native session has been destroyed.

Graph path methods reject `:`, `#`, `?`, and `%` instead of interpreting them as
options/fragments/escapes; Windows drive colons are allowed. Non-UTF8 paths and
interior NULs return errors. GPAC URL methods intentionally expose native syntax
and are not a workaround promising literal access to every unsupported filename.

### Temporary files

`Runtime::with_temp_directory(path)` sets GPAC's `core/tmp` option after native
initialization. The path is copied into native configuration and applies to all
sessions retaining that runtime, even after the original path and runtime handle
are dropped. `Runtime::new()` retains native defaults; a later runtime does not
inherit a previous runtime's explicit path. No environment variables are changed.

The MP4 muxer's default `store=inter` mode can temporarily spool all media to disk
even with byte inputs and outputs. The temporary-file setting is separate from
the download cache (`core/cache`). It does not redirect initialization, override
filter-specific paths, set a disk/memory quota, or restrict filesystem access.

The caller owns the directory's lifetime; the wrapper does not remove it. Keep
storage available until all sessions are destroyed. Native file opening may
create missing directories or fail when an operation needs temporary storage,
rather than during runtime construction. GPAC can report a temporary-file open
failure as `Out Of Memory`; the wrapper preserves that native status.

### Byte inputs

`source_bytes` retains immutable Rust-owned bytes until after native session
teardown. GPAC's memory-file objects borrow those bytes; they do not own or free
the Rust allocation. Each source retains an owner reference through native
finalization, including on setup failure, cancellation and drop. Reopens use
independent native cursors. Native resource URLs are not exposed as API handles;
GPAC may still include URL-derived resource identifiers in container metadata.

This is a complete, single-resource input, not a `Read`/`Seek` adapter or resource
factory. Formats must support content probing. Manifest siblings and external
media references are unsupported. GPAC's built-in memory file rejects negative
relative seeks and seeking to EOF with `SEEK_SET`, and ignores the offset for
`SEEK_END`; it does not provide general `std::io::Seek` semantics. Initialization,
other filters, outputs and temporary intermediates may still use the filesystem.

### Byte outputs

```rust,no_run
use gpac::{Graph, Runtime};

let runtime = Runtime::new()?;
let mut graph = Graph::new();
let source = graph.source_bytes(include_bytes!("tests/fixtures/tone.aac").as_slice())?;
let mux = graph.filter("mp4mx:store=flat")?;
let destination = graph.destination_bytes("m4a", 1024 * 1024)?;
graph.connect(&source, &mux)?;
graph.connect(&mux, &destination)?;
let mut outputs = runtime.session(graph)?.run()?;
let mp4: Vec<u8> = outputs.take(&destination).expect("memory output");
# Ok::<(), gpac::Error>(())
```

This example selects `store=flat` explicitly, placing `moov` after media rather
than using the auto-resolved MP4 muxer's disk-spooling `store=inter` default.
`store=fstart` places metadata before media; `store=frag` produces fragmented MP4.
With the bundled 26.07 build, AAC → MP4 → AAC memory round trips in these three
modes are tested on macOS with file reads and writes denied before runtime
initialization through teardown. This establishes independence from permitted
file access for those cases, not absence of attempted filesystem calls:
profile `"0"` still attempts home/module discovery. Other media, filters, operating
systems, and resource budgets are not covered by that test. The crate itself does
not install an OS sandbox.

The extension is 1–9 ASCII alphanumeric characters, not a GPAC option string.
Each capture is one named resource; formats requiring sibling outputs or
temporary files through that resource are unsupported. The sink supports
negative relative seeks, independent reopen cursors, truncation, appending and
zero-filled gaps. Callback objects and buffers remain alive through native
session destruction, including setup failures, cancellation and drop.

`max_bytes` bounds both the native byte-buffer allocation capacity and length,
not total memory use or the number of native objects. Zero is allowed; values
above `isize::MAX` are rejected. Attempts to write or seek past the limit report
`OutputLimitExceeded`. The first sink error is retained, even if GPAC later
returns success. On success, `run()` copies finalized native buffers into
Rust-owned vectors; native and Rust storage coexist during copying. Error,
cancellation and drop discard captures. Other filters and initialization may
still access the filesystem; memory endpoints are not a filesystem-free mode.

## Remux example

The `remux` executable takes input/output paths, with format selection and
intermediate filter resolution handled by GPAC. It does not decode/re-encode.
For example, from the workspace root:

```sh
cargo run -p gpac --example remux -- gpac/tests/fixtures/tone.aac output.m4a
```

## Limits

- The linked GPAC build includes container parsing/writing, filters, networking,
  threads and internal crypto. It excludes external codecs, TLS, zlib, QuickJS
  and compositor. Networking does **not** imply HTTPS support.
- Ephemeral configuration is **not filesystem-free**. Initialization can probe
  or create configuration directories, and on Unix-like desktop builds can
  remove a legacy `$HOME/.gpacrc`. Filters can access files/network and use
  temporary intermediates. The graph is not an access-control boundary.
- GPAC changes process-global configuration, logging, locale and other state.
  External native consumers must not initialize/close/reconfigure GPAC while
  this crate owns it. This guard coordinates only instances of this crate.
- Native `exit`/`abort`, crashes and OOM are not contained by Rust `Result`.
  Use process/OS isolation when those boundaries are required.
- Native finalizers can report errors only through logs; `run()` cannot promise
  to capture all final write/close errors. Memory-sink errors are retained through
  teardown, but success does not validate the resulting media. Outputs are not
  transactional.
- No hard memory budget, custom filters, packet API,
  Rust callbacks, asynchronous I/O, configurable scheduler, persistent config,
  runtime ABI selection or system-library mode is exposed yet.
- This crate inherits the build helper's native target constraints. Wasm/WASI
  are currently rejected; Emscripten support upstream is not a Rust target port.

Tests use a generated AAC fixture, compare the muxed MP4 sample lengths and bytes
independently of GPAC, and extract ADTS again to check payload preservation.
They cover partial setup failure, processing/output failure, cancellation,
runtime retention/reinitialization, graph ID provenance and string conversions.
Both AAC and MP4 memory inputs are exercised, including ownership transfer and
slice copying before the original allocation is changed and dropped.
Memory-output coverage includes all-memory fast-start MP4/AAC round trips,
metadata ordering, separate fan-out captures, buffer growth, inclusive byte
limits, zero capacity, output ID provenance and teardown paths.
Temporary-file tests observe MP4 spooling in an explicit directory, cleanup on
completion/cancellation/drop, unusable storage and settings across reinitialization.
A macOS child-process test denies file reads and writes before initialization,
checks that file-access controls fail, and exercises short and repeated AAC in
flat, fast-start and fragmented memory round trips.
No FFmpeg executable is needed to run tests.

The Rust wrapper is MIT licensed. Linked GPAC remains LGPL-2.1-or-later; static
distribution still carries applicable source/relinking and notice obligations.
