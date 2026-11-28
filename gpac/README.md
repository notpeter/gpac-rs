# gpac

Experimental Rust interface to **bundled GPAC 26.07.0**. This unpublished crate
provides a process-global runtime guard, owned graph specifications, and
thread-confined sessions. It builds through `gpac-src` and a small private C
bridge; consumer builds need a C compiler, not libclang or an installed GPAC.
The build helper still supports 26.02.0 separately; this runtime does not yet.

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
| `Runtime::version()` | Returns the bundled native version. |
| `Graph::source(path)` / `destination(path)` | Literal UTF-8 file paths, resolved to absolute paths when added. Existing output files may be overwritten and parent directories created. |
| `Graph::source_url(url)` / `destination_url(url)` | Native GPAC URL/option syntax; no shell or subprocess. Not restricted to files. |
| `Graph::filter(spec)` | Native named-filter syntax, e.g. `mp4mx:frag`. Available filters depend on the build. |
| `Graph::connect(&source, &destination)` | Explicit directed link. IDs from other graphs are rejected. GPAC can insert adaptation filters between endpoints. |
| `Runtime::session(graph)` | Requires outgoing links for sources and incoming links for destinations, then consumes the specification and loads filters. Can already open inputs/create outputs; partial setup is cleaned up on error. No graph mutation or native filter handles are exposed afterward. Named filters may stand alone. |
| `Session::step()` | Executes one native scheduler step; returns `Pending` or sticky `Complete` when the scheduler drains/reaches EOS. May block on I/O/sleep. A failed session cannot resume. |
| `Session::run()` | Consumes the session, runs to end of stream, checks native run/connection/processing errors, then destroys it before returning. Live sources may run indefinitely. |
| `Session::cancel()` | Consumes and cancels without flushing. Partial outputs are not removed. Cancellation cannot interrupt an ongoing blocking native call. |
| `Session::drop()` | Cancels unfinished work and destroys native resources. It does not establish successful output completion. |

`Runtime`, `Session`, `Graph` and node IDs are `!Send + !Sync`. The session uses
zero additional scheduler workers, but filters may still perform blocking I/O or
use their own internal threads. Sessions retain runtime ownership, so dropping
the original runtime handle cannot shut down a live session. Global shutdown
occurs on the owner thread after the final native session has been destroyed.

Path methods reject `:`, `#`, `?`, and `%` instead of interpreting them as
options/fragments/escapes; Windows drive colons are allowed. Non-UTF8 paths and
interior NULs return errors. GPAC URL methods intentionally expose native syntax
and are not a workaround promising literal access to every unsupported filename.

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
  or create configuration directories. Filters can access files/network and use
  temporary intermediates. The graph is not an access-control boundary.
- GPAC changes process-global configuration, logging, locale and other state.
  External native consumers must not initialize/close/reconfigure GPAC while
  this crate owns it. This guard coordinates only instances of this crate.
- Native `exit`/`abort`, crashes and OOM are not contained by Rust `Result`.
  Use process/OS isolation when those boundaries are required.
- Native finalizers can report errors only through logs; `run()` cannot promise
  to capture all final write/close errors. Outputs are not transactional.
- No hard memory budget, memory-backed resources, custom filters, packet API,
  Rust callbacks, asynchronous I/O, configurable scheduler, persistent config,
  runtime ABI selection or system-library mode is exposed yet.
- This crate inherits the build helper's native target constraints. Wasm/WASI
  are currently rejected; Emscripten support upstream is not a Rust target port.

Tests use a generated AAC fixture, compare the muxed MP4 sample lengths and bytes
independently of GPAC, and extract ADTS again to check payload preservation.
They cover partial setup failure, processing/output failure, cancellation,
runtime retention/reinitialization, graph ID provenance and string conversions.
No FFmpeg executable is needed to run tests.

The Rust wrapper is MIT licensed. Linked GPAC remains LGPL-2.1-or-later; static
distribution still carries applicable source/relinking and notice obligations.
