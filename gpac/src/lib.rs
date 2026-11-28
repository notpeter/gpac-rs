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
//! The ephemeral configuration used here **can still access the filesystem**.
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
        pub fn gpac_rs_init() -> i32;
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
    /// A native object could not be allocated.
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
            Self::Allocation => f.write_str("GPAC could not allocate a native object"),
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
        RUNTIME_IN_USE
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Error::RuntimeInUse)?;
        // SAFETY: the atomic lease serializes initialization and shutdown across
        // all instances of this crate. No native children exist before init.
        if let Err(error) = check(unsafe { ffi::gpac_rs_init() }, "initialize GPAC") {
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
            let connected = match node.kind {
                0 => graph.links.iter().any(|&(source, _)| source == index),
                1 => graph
                    .links
                    .iter()
                    .any(|&(_, destination)| destination == index),
                _ => true, // named filters can be standalone sources/servers
            };
            if !connected {
                return Err(Error::UnconnectedEndpoint { index });
            }
        }
        // SAFETY: self retains the initialized runtime on this thread.
        let native =
            NonNull::new(unsafe { ffi::gpac_rs_session_new() }).ok_or(Error::Allocation)?;
        let session = Session {
            native,
            state: State::Ready,
            _runtime: Rc::clone(&self.inner),
            _graph: graph,
        };
        let mut filters = Vec::with_capacity(session._graph.nodes.len());
        for node in &session._graph.nodes {
            let mut code = 0;
            // SAFETY: native is owned by session. The bridge copies the string
            // before calling GPAC; filters remain native-owned during setup.
            let filter = unsafe {
                ffi::gpac_rs_load(native.as_ptr(), node.kind, node.spec.as_ptr(), &mut code)
            };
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

struct Node {
    kind: i32,
    spec: CString,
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
        Ok(self.add(0, path_string(path.as_ref())?))
    }

    /// Add a local output path; uses the same restrictions as [`Self::source`].
    /// Existing files can be overwritten; GPAC may create parent directories.
    pub fn destination(&mut self, path: impl AsRef<Path>) -> Result<NodeId, Error> {
        Ok(self.add(1, path_string(path.as_ref())?))
    }

    /// Add a GPAC source URL, including its native option syntax if needed.
    /// Unlike `source`, this is not a literal-path interface or an access policy.
    pub fn source_url(&mut self, url: &str) -> Result<NodeId, Error> {
        Ok(self.add(0, cstring(url)?))
    }

    /// Add a GPAC destination URL, including native options. May overwrite files.
    pub fn destination_url(&mut self, url: &str) -> Result<NodeId, Error> {
        Ok(self.add(1, cstring(url)?))
    }

    /// Add a named filter and optional GPAC options, e.g. `mp4mx:frag`.
    /// This is the native filter grammar, not shell syntax; no process is spawned.
    pub fn filter(&mut self, specification: &str) -> Result<NodeId, Error> {
        Ok(self.add(2, cstring(specification)?))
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

    fn add(&mut self, kind: i32, spec: CString) -> NodeId {
        let index = self.nodes.len();
        self.nodes.push(Node { kind, spec });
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

/// Owns a native session and retains the runtime through native teardown.
///
/// Dropping an unfinished session cancels without flushing: output may be partial
/// or invalid. Use [`Self::run`] to finish processing and report native errors.
/// This is an in-process, thread-confined runner, not an async I/O runtime.
pub struct Session {
    native: NonNull<c_void>,
    state: State,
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
        let code = unsafe { ffi::gpac_rs_step(self.native.as_ptr()) };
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
    /// process statuses, not every native finalizer (which can report only via logs).
    pub fn run(mut self) -> Result<(), Error> {
        while self.step()? != Progress::Complete {}
        Ok(())
    }

    /// Cancel and destroy without flushing. Partial output is not removed.
    /// Cancellation is cooperative between steps, not an interrupt for blocking I/O.
    pub fn cancel(mut self) -> Result<(), Error> {
        // SAFETY: this owns a live session; Drop performs the final native delete.
        check(
            unsafe { ffi::gpac_rs_cancel(self.native.as_ptr()) },
            "cancel session",
        )?;
        self.state = State::Complete;
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: this is the only owner. All graph strings and the runtime are
        // still alive; no Rust callback state or native pointer escapes exist.
        unsafe {
            if !matches!(self.state, State::Complete) {
                ffi::gpac_rs_cancel(self.native.as_ptr());
            }
            ffi::gpac_rs_session_del(self.native.as_ptr());
        }
    }
}
