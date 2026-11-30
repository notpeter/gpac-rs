//! A small, session-owned interface to bundled GPAC 26.07.
//!
//! Build a [`Graph`], connect its nodes explicitly, then create a [`Session`]
//! with [`Runtime::session`]. No native filter pointers escape graph setup.
//! All handles are confined to their creating thread; no Rust callbacks or
//! externally owned packet buffers are exposed yet.
//!
//! # Runtime effects
//!
//! GPAC initialization changes process-global configuration, locale and logging.
//! The ephemeral configuration used here **can still access the filesystem**
//! and remove legacy GPAC configuration files.
//! Native failures can terminate the process; `Result` does not contain C
//! `exit`/`abort`, OOM, or crashes. This is not a sandbox for untrusted graphs or
//! media. Coordinate any other native GPAC consumers: they must not initialize,
//! close, or reconfigure GPAC while this crate owns it.
//!
//! ```no_run
//! use gpac::{Graph, Runtime};
//!
//! let runtime = Runtime::new()?;
//! let mut graph = Graph::new();
//! let source = graph.source("input.aac")?;
//! let destination = graph.destination("output.m4a")?;
//! graph.connect(&source, &destination)?;
//! runtime.session(graph)?.run()?;
//! # Ok::<(), gpac::Error>(())
//! ```

use std::ffi::{c_char, c_void, CStr, CString};
use std::fmt;
use std::path::Path;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

mod ffi {
    use super::{c_char, c_void};

    extern "C" {
        pub fn gpac_rs_init(temp_directory: *const c_char) -> i32;
        pub fn gpac_rs_close();
        pub fn gpac_rs_version() -> *const c_char;
        pub fn gpac_rs_error(code: i32) -> *const c_char;
        pub fn gpac_rs_session_new() -> *mut c_void;
        pub fn gpac_rs_session_del(session: *mut c_void);
        pub fn gpac_rs_load(
            session: *mut c_void,
            kind: i32,
            spec: *const c_char,
            error: *mut i32,
        ) -> *mut c_void;
        pub fn gpac_rs_load_bytes(
            session: *mut c_void,
            data: *const u8,
            size: u32,
            input: *mut *mut c_void,
            error: *mut i32,
        ) -> *mut c_void;
        pub fn gpac_rs_input_close(input: *mut c_void);
        pub fn gpac_rs_load_output(
            session: *mut c_void,
            name: *const c_char,
            limit: usize,
            output: *mut *mut c_void,
            error: *mut i32,
        ) -> *mut c_void;
        pub fn gpac_rs_output_status(output: *mut c_void) -> i32;
        pub fn gpac_rs_output_data(output: *mut c_void, size: *mut usize) -> *const u8;
        pub fn gpac_rs_output_del(output: *mut c_void);
        pub fn gpac_rs_connect(source: *mut c_void, destination: *mut c_void) -> i32;
        pub fn gpac_rs_step(session: *mut c_void) -> i32;
        pub fn gpac_rs_cancel(session: *mut c_void) -> i32;
    }
}

/// Setup, conversion, or native processing failure.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Another runtime (or one of its sessions) is still alive in this process.
    RuntimeInUse,
    /// The graph contains no filters.
    EmptyGraph,
    /// A node belongs to a different graph.
    ForeignNode,
    /// A source has no outgoing link, or a destination has no incoming link.
    UnconnectedEndpoint { index: usize },
    /// A string contains an interior NUL.
    InteriorNul(std::ffi::NulError),
    /// GPAC's path interface currently requires UTF-8.
    NonUtf8Path,
    /// A path character could be interpreted as GPAC URL/options syntax.
    ReservedPathCharacter(char),
    /// Resolving a relative path failed.
    Path(std::io::Error),
    /// A byte input exceeds the native memory-file limit of `u32::MAX` bytes.
    InputTooLarge,
    /// A memory-output extension is not 1–9 ASCII alphanumeric characters.
    InvalidOutputFormat,
    /// A memory-output limit exceeds `isize::MAX`.
    InvalidOutputLimit,
    /// A memory output attempted to write or seek beyond its byte limit.
    OutputLimitExceeded { limit: usize },
    /// A buffer or native object could not be allocated.
    Allocation,
    /// The session has already failed and cannot be resumed.
    SessionFailed,
    /// A GPAC status, preserved numerically even if not known to this wrapper.
    Native { operation: &'static str, code: i32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RuntimeInUse => f.write_str("a GPAC runtime or session is already alive"),
            Self::EmptyGraph => f.write_str("the graph contains no filters"),
            Self::ForeignNode => f.write_str("the node belongs to another graph"),
            Self::UnconnectedEndpoint { index } => {
                write!(f, "graph endpoint {index} is not connected")
            }
            Self::InteriorNul(e) => write!(f, "GPAC string: {e}"),
            Self::NonUtf8Path => f.write_str("GPAC paths must be valid UTF-8"),
            Self::ReservedPathCharacter(c) => write!(f, "unsupported GPAC path character: {c:?}"),
            Self::Path(e) => write!(f, "could not resolve path: {e}"),
            Self::InputTooLarge => f.write_str("GPAC memory inputs cannot exceed u32::MAX bytes"),
            Self::InvalidOutputFormat => {
                f.write_str("memory output format must be 1–9 ASCII alphanumeric characters")
            }
            Self::InvalidOutputLimit => {
                f.write_str("memory output limit cannot exceed isize::MAX bytes")
            }
            Self::OutputLimitExceeded { limit } => {
                write!(f, "memory output exceeded its {limit}-byte limit")
            }
            Self::Allocation => f.write_str("could not allocate a GPAC object or output buffer"),
            Self::SessionFailed => f.write_str("the GPAC session has already failed"),
            Self::Native { operation, code } => {
                // SAFETY: the bridge returns a static string for any GF_Err code;
                // this lookup needs no initialized runtime or native object.
                let message = unsafe { CStr::from_ptr(ffi::gpac_rs_error(*code)) };
                write!(f, "{operation}: {} ({code})", message.to_string_lossy())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InteriorNul(e) => Some(e),
            Self::Path(e) => Some(e),
            _ => None,
        }
    }
}

fn cstring(value: &str) -> Result<CString, Error> {
    CString::new(value).map_err(Error::InteriorNul)
}

fn path_string(path: &Path) -> Result<CString, Error> {
    // Absolute paths also disambiguate names like "stdin", "null", and URLs.
    let path = std::path::absolute(path).map_err(Error::Path)?;
    let text = path.to_str().ok_or(Error::NonUtf8Path)?;
    for (i, c) in text.char_indices() {
        let drive_colon = cfg!(windows) && i == 1 && text.as_bytes()[0].is_ascii_alphabetic();
        if matches!(c, '#' | '?' | '%') || (c == ':' && !drive_colon) {
            return Err(Error::ReservedPathCharacter(c));
        }
    }
    cstring(text)
}

fn check(code: i32, operation: &'static str) -> Result<(), Error> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::Native { operation, code })
    }
}

static RUNTIME_IN_USE: AtomicBool = AtomicBool::new(false);

/// Exclusive process-global GPAC owner, using ephemeral (not filesystem-free) config.
///
/// Only one runtime can exist at a time, including sessions retaining its state.
/// Sessions may outlive this handle. Final native shutdown happens on the owner
/// thread after the final session is destroyed. Unrelated C consumers are not
/// coordinated by this guard. There are no background Rust runtime constructors.
pub struct Runtime {
    inner: Rc<RuntimeInner>,
}

struct RuntimeInner;

impl Runtime {
    /// Acquire and initialize GPAC, or fail immediately if already acquired.
    pub fn new() -> Result<Self, Error> {
        Self::initialize(None)
    }

    /// Initialize GPAC with an explicit directory for its temporary-file helper.
    ///
    /// The literal UTF-8 path is resolved to an absolute path now and copied by
    /// GPAC. It applies to all sessions retaining this runtime. Keep the storage
    /// available until those sessions are destroyed. This constructor does not
    /// create or check the directory; native file opening may create missing
    /// directories or fail later if storage is unavailable.
    ///
    /// This sets GPAC's `core/tmp`, not its download cache. It does not change
    /// environment variables, redirect initialization, override filter-specific
    /// paths, impose a storage quota, or restrict other filesystem access.
    pub fn with_temp_directory(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = std::path::absolute(path).map_err(Error::Path)?;
        let path = cstring(path.to_str().ok_or(Error::NonUtf8Path)?)?;
        Self::initialize(Some(&path))
    }

    fn initialize(temp_directory: Option<&CStr>) -> Result<Self, Error> {
        RUNTIME_IN_USE
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Error::RuntimeInUse)?;
        // SAFETY: the atomic lease serializes initialization and shutdown across
        // all instances of this crate. No native children exist before init. The
        // optional C string lives through this call and GPAC copies its value.
        // The bridge rolls back initialization if configuring the path fails.
        let path = temp_directory.map_or(std::ptr::null(), CStr::as_ptr);
        if let Err(error) = check(unsafe { ffi::gpac_rs_init(path) }, "initialize GPAC") {
            RUNTIME_IN_USE.store(false, Ordering::Release);
            return Err(error);
        }
        Ok(Self {
            inner: Rc::new(RuntimeInner),
        })
    }

    /// The version of the bundled native library.
    pub fn version(&self) -> String {
        // SAFETY: GPAC returns a static NUL-terminated version string.
        unsafe { CStr::from_ptr(ffi::gpac_rs_version()) }
            .to_string_lossy()
            .into_owned()
    }

    /// Instantiate a graph. Loading can already open inputs and create outputs.
    ///
    /// Uses zero extra scheduler workers, explicit links and strict PID linking.
    /// Native filters may perform blocking I/O or use their own internal threads.
    /// Graph strings/resources are retained through native destruction.
    /// Sources need an outgoing link and destinations an incoming link; named
    /// filters may stand alone (for example a server).
    pub fn session(&self, graph: Graph) -> Result<Session, Error> {
        if graph.nodes.is_empty() {
            return Err(Error::EmptyGraph);
        }
        // GPAC can silently ignore entirely unlinked endpoints, even with
        // FULL_LINK. Reject this before loading can create/truncate output files.
        for (index, node) in graph.nodes.iter().enumerate() {
            let connected = match node {
                Node::Source(_) | Node::Bytes(_) => {
                    graph.links.iter().any(|&(source, _)| source == index)
                }
                Node::Destination(_) | Node::Capture { .. } => graph
                    .links
                    .iter()
                    .any(|&(_, destination)| destination == index),
                Node::Filter(_) => true, // named filters can be standalone sources/servers
            };
            if !connected {
                return Err(Error::UnconnectedEndpoint { index });
            }
        }
        // SAFETY: self retains the initialized runtime on this thread.
        let native =
            NonNull::new(unsafe { ffi::gpac_rs_session_new() }).ok_or(Error::Allocation)?;
        let mut session = Session {
            native: Some(native),
            state: State::Ready,
            inputs: Vec::new(),
            outputs: Vec::new(),
            _runtime: Rc::clone(&self.inner),
            _graph: graph,
        };
        let mut filters = Vec::with_capacity(session._graph.nodes.len());
        for (index, node) in session._graph.nodes.iter().enumerate() {
            let mut code = 0;
            // SAFETY: the session owns native and retains all strings/bytes.
            // Byte sizes were checked before insertion; backing allocations
            // never move or mutate. Register even partially loaded memory inputs
            // before checking errors, so they outlive native session destruction.
            let filter = unsafe {
                match node {
                    Node::Bytes(bytes) => {
                        let mut input = std::ptr::null_mut();
                        let filter = ffi::gpac_rs_load_bytes(
                            native.as_ptr(),
                            bytes.as_ptr(),
                            bytes.len() as u32,
                            &mut input,
                            &mut code,
                        );
                        if let Some(input) = NonNull::new(input) {
                            session.inputs.push(input);
                        }
                        filter
                    }
                    Node::Source(spec) => {
                        ffi::gpac_rs_load(native.as_ptr(), 0, spec.as_ptr(), &mut code)
                    }
                    Node::Destination(spec) => {
                        ffi::gpac_rs_load(native.as_ptr(), 1, spec.as_ptr(), &mut code)
                    }
                    Node::Capture { name, limit } => {
                        let mut output = std::ptr::null_mut();
                        let filter = ffi::gpac_rs_load_output(
                            native.as_ptr(),
                            name.as_ptr(),
                            *limit,
                            &mut output,
                            &mut code,
                        );
                        if let Some(native) = NonNull::new(output) {
                            session.outputs.push(Capture {
                                node: NodeId {
                                    identity: Rc::clone(&session._graph.identity),
                                    index,
                                },
                                native,
                                limit: *limit,
                            });
                        }
                        filter
                    }
                    Node::Filter(spec) => {
                        ffi::gpac_rs_load(native.as_ptr(), 2, spec.as_ptr(), &mut code)
                    }
                }
            };
            session.check_outputs()?;
            check(code, "load filter")?;
            filters.push(NonNull::new(filter).ok_or(Error::Allocation)?);
        }
        for &(source, destination) in &session._graph.links {
            // SAFETY: connect validates graph identity; nodes are append-only.
            // No execution/removal occurs while these setup pointers are used.
            check(
                unsafe {
                    ffi::gpac_rs_connect(filters[source].as_ptr(), filters[destination].as_ptr())
                },
                "connect filters",
            )?;
        }
        Ok(session)
    }
}

impl Drop for RuntimeInner {
    fn drop(&mut self) {
        // SAFETY: Rc keeps the runtime alive until after every native session's
        // Drop body. Rc also prevents transferring final shutdown across threads.
        unsafe { ffi::gpac_rs_close() };
        RUNTIME_IN_USE.store(false, Ordering::Release);
    }
}

/// An owned, append-only graph specification. Construction does not call GPAC.
///
/// GPAC may insert demuxers/muxers between explicitly connected nodes. This does
/// not imply external codecs, TLS, or every upstream filter is compiled in.
#[derive(Default)]
pub struct Graph {
    identity: Rc<()>,
    nodes: Vec<Node>,
    links: Vec<(usize, usize)>,
}

enum Node {
    Source(CString),
    Destination(CString),
    Filter(CString),
    Bytes(Box<[u8]>),
    Capture { name: CString, limit: usize },
}

/// A setup-only node identifier. It carries graph identity, never a C pointer.
#[derive(Clone, Debug)]
pub struct NodeId {
    identity: Rc<()>,
    index: usize,
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a local input path. Relative paths resolve now, not at execution.
    ///
    /// Currently requires UTF-8 and rejects `:`, `#`, `?`, `%` rather than silently
    /// interpreting them as options/URL escapes (Windows drive colons allowed).
    pub fn source(&mut self, path: impl AsRef<Path>) -> Result<NodeId, Error> {
        Ok(self.add(Node::Source(path_string(path.as_ref())?)))
    }

    /// Add a complete, owned byte input, with format detected from its contents.
    ///
    /// Passing a `Vec<u8>` transfers ownership; passing a slice copies it. Bytes
    /// remain alive and immutable until after native session teardown. No input
    /// file is created, but initialization, other filters and intermediates may
    /// still access the filesystem. Does not support sibling resources such as
    /// files referenced by manifests, or incremental input.
    ///
    /// Limited to `u32::MAX` bytes by GPAC's built-in memory file. Its seek support
    /// is narrower than `std::io::Seek`: negative relative seeks are unsupported.
    pub fn source_bytes(&mut self, bytes: impl Into<Vec<u8>>) -> Result<NodeId, Error> {
        let bytes = bytes.into();
        u32::try_from(bytes.len()).map_err(|_| Error::InputTooLarge)?;
        Ok(self.add(Node::Bytes(bytes.into_boxed_slice())))
    }

    /// Add a local output path; uses the same restrictions as [`Self::source`].
    /// Existing files can be overwritten; GPAC may create parent directories.
    pub fn destination(&mut self, path: impl AsRef<Path>) -> Result<NodeId, Error> {
        Ok(self.add(Node::Destination(path_string(path.as_ref())?)))
    }

    /// Capture a single output file in memory, selected by extension (`"m4a"`,
    /// `"aac"`, etc.). The format must be 1–9 ASCII alphanumeric characters.
    ///
    /// `max_bytes` bounds this capture's native byte-buffer capacity and length,
    /// not total GPAC memory. Zero is allowed; limits above `isize::MAX` are not.
    /// Reads, seeks, patching and independent reopen cursors are supported, but
    /// attempts to create additional files fail. No output file is created by
    /// this sink; other filters/initialization/intermediates may still use files.
    ///
    /// Retrieve the final bytes with [`Outputs::take`] after [`Session::run`].
    /// Retrieval copies GPAC-allocated storage into a Rust-owned `Vec<u8>`;
    /// both allocations coexist during the copy. Cancel/drop discard the bytes.
    pub fn destination_bytes(&mut self, format: &str, max_bytes: usize) -> Result<NodeId, Error> {
        if format.is_empty()
            || format.len() > 9
            || !format.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(Error::InvalidOutputFormat);
        }
        if max_bytes > isize::MAX as usize {
            return Err(Error::InvalidOutputLimit);
        }
        Ok(self.add(Node::Capture {
            name: cstring(&format!("memory.{format}"))?,
            limit: max_bytes,
        }))
    }

    /// Add a GPAC source URL, including its native option syntax if needed.
    /// Unlike `source`, this is not a literal-path interface or an access policy.
    pub fn source_url(&mut self, url: &str) -> Result<NodeId, Error> {
        Ok(self.add(Node::Source(cstring(url)?)))
    }

    /// Add a GPAC destination URL, including native options. May overwrite files.
    pub fn destination_url(&mut self, url: &str) -> Result<NodeId, Error> {
        Ok(self.add(Node::Destination(cstring(url)?)))
    }

    /// Add a named filter and optional GPAC options, e.g. `mp4mx:frag`.
    /// This is the native filter grammar, not shell syntax; no process is spawned.
    pub fn filter(&mut self, specification: &str) -> Result<NodeId, Error> {
        Ok(self.add(Node::Filter(cstring(specification)?)))
    }

    /// Connect source → destination. IDs from other graphs are rejected.
    pub fn connect(&mut self, source: &NodeId, destination: &NodeId) -> Result<(), Error> {
        if !Rc::ptr_eq(&self.identity, &source.identity)
            || !Rc::ptr_eq(&self.identity, &destination.identity)
        {
            return Err(Error::ForeignNode);
        }
        self.links.push((source.index, destination.index));
        Ok(())
    }

    fn add(&mut self, node: Node) -> NodeId {
        let index = self.nodes.len();
        self.nodes.push(node);
        NodeId {
            identity: Rc::clone(&self.identity),
            index,
        }
    }
}

#[derive(Clone, Copy)]
enum State {
    Ready,
    Complete,
    Failed,
}

/// Outcome of one scheduler step, not a guarantee that native I/O did not block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// More work remains. GPAC can regulate/sleep inside the call.
    Pending,
    /// The scheduler has drained or reached EOS, with no recorded native error.
    Complete,
}

/// Finalized, Rust-owned memory outputs. These do not retain the GPAC runtime.
#[derive(Debug, Default)]
pub struct Outputs {
    bytes: Vec<(NodeId, Vec<u8>)>,
}

impl Outputs {
    /// Take an output once. Returns `None` for a foreign graph, non-memory node,
    /// or output already taken. Returned bytes may move to another thread.
    pub fn take(&mut self, node: &NodeId) -> Option<Vec<u8>> {
        let index = self.bytes.iter().position(|(id, _)| {
            id.index == node.index && Rc::ptr_eq(&id.identity, &node.identity)
        })?;
        Some(self.bytes.swap_remove(index).1)
    }
}

struct Capture {
    node: NodeId,
    native: NonNull<c_void>,
    limit: usize,
}

/// Owns a native session and retains the runtime through native teardown.
///
/// Dropping an unfinished session cancels without flushing: output may be partial
/// or invalid. Use [`Self::run`] to finish processing and report native errors.
/// This is an in-process, thread-confined runner, not an async I/O runtime.
pub struct Session {
    native: Option<NonNull<c_void>>,
    state: State,
    inputs: Vec<NonNull<c_void>>,
    outputs: Vec<Capture>,
    _runtime: Rc<RuntimeInner>,
    _graph: Graph,
}

impl Session {
    /// Process one native scheduler step. Completion is sticky; failure cannot
    /// be resumed because a native graph may already have been partially torn down.
    pub fn step(&mut self) -> Result<Progress, Error> {
        match self.state {
            State::Complete => return Ok(Progress::Complete),
            State::Failed => return Err(Error::SessionFailed),
            State::Ready => {}
        }
        // SAFETY: exclusive access to a live native session on its owner thread.
        let code = unsafe { ffi::gpac_rs_step(self.native.unwrap().as_ptr()) };
        if let Err(error) = self.check_outputs() {
            self.state = State::Failed;
            return Err(error);
        }
        match code {
            0 => Ok(Progress::Pending),
            1 => {
                self.state = State::Complete;
                Ok(Progress::Complete)
            }
            code => {
                self.state = State::Failed;
                Err(Error::Native {
                    operation: "run session",
                    code,
                })
            }
        }
    }

    /// Run to end of stream and destroy the session before returning.
    /// Live/network sources may never finish. Error checking covers run/connection/
    /// process statuses and memory-sink errors through finalization, not every
    /// native finalizer (which can report only via logs for other resource types).
    /// Returns memory captures keyed by their graph nodes, or no captures for a
    /// file-only graph. Outputs are copied after native teardown and memory-sink
    /// error checks. Success does not guarantee that the media itself is valid.
    pub fn run(mut self) -> Result<Outputs, Error> {
        while self.step()? != Progress::Complete {}
        self.close_native();
        self.check_outputs()?;
        let mut outputs = Outputs::default();
        for capture in &self.outputs {
            let mut size = 0;
            // SAFETY: native session deletion has completed, so no further writes
            // can occur. Capture storage remains live until this Session drops.
            let data = unsafe { ffi::gpac_rs_output_data(capture.native.as_ptr(), &mut size) };
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(size)
                .map_err(|_| Error::Allocation)?;
            if size != 0 {
                // SAFETY: C reports initialized bytes within its retained buffer;
                // successful reservation also proves size fits Rust slice limits.
                bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(data, size) });
            }
            outputs.bytes.push((capture.node.clone(), bytes));
        }
        Ok(outputs)
    }

    /// Cancel and destroy without flushing. Partial output is not removed.
    /// Cancellation is cooperative between steps, not an interrupt for blocking I/O.
    pub fn cancel(mut self) -> Result<(), Error> {
        // SAFETY: this owns a live session; Drop performs the final native delete.
        check(
            unsafe { ffi::gpac_rs_cancel(self.native.unwrap().as_ptr()) },
            "cancel session",
        )?;
        self.state = State::Complete;
        Ok(())
    }

    fn check_outputs(&self) -> Result<(), Error> {
        for capture in &self.outputs {
            // SAFETY: capture state is retained through native finalization.
            let code = unsafe { ffi::gpac_rs_output_status(capture.native.as_ptr()) };
            if code == 1 {
                return Err(Error::OutputLimitExceeded {
                    limit: capture.limit,
                });
            }
            check(code, "capture output")?;
        }
        Ok(())
    }

    fn close_native(&mut self) {
        if let Some(native) = self.native.take() {
            // SAFETY: take prevents repeated deletion; all callback resources
            // and graph allocations remain alive through abort and finalization.
            unsafe {
                if !matches!(self.state, State::Complete) {
                    ffi::gpac_rs_cancel(native.as_ptr());
                }
                ffi::gpac_rs_session_del(native.as_ptr());
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close_native();
        // SAFETY: this is the only owner. Native finalizers must finish before
        // closing memory-file owners, and those close before graph bytes or the
        // runtime are dropped. No native input URL or pointer escapes to callers.
        unsafe {
            for input in &self.inputs {
                ffi::gpac_rs_input_close(input.as_ptr());
            }
            for output in &self.outputs {
                ffi::gpac_rs_output_del(output.native.as_ptr());
            }
        }
    }
}
