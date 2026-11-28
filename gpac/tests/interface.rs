use gpac::{Error, Graph, Progress, Runtime};
use std::fs;
use std::path::PathBuf;

const AAC: &[u8] = include_bytes!("fixtures/tone.aac");

// These fixtures only use ordinary 32-bit BMFF boxes. Parse independently of
// GPAC so a no-op copy, truncated mux, or dropped samples cannot pass the test.
fn box_body<'a>(mut data: &'a [u8], name: &[u8; 4]) -> &'a [u8] {
    while !data.is_empty() {
        let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        assert!(size >= 8 && size <= data.len());
        if &data[4..8] == name {
            return &data[8..size];
        }
        data = &data[size..];
    }
    panic!("missing BMFF box {name:?}");
}

fn aac_payloads(mut data: &[u8]) -> (Vec<u8>, Vec<u32>) {
    let mut payload = Vec::new();
    let mut sizes = Vec::new();
    while !data.is_empty() {
        assert_eq!(data[0], 0xff);
        assert_eq!(data[1] & 0xf1, 0xf1); // sync, no CRC
        let size = ((usize::from(data[3]) & 3) << 11)
            | (usize::from(data[4]) << 3)
            | (usize::from(data[5]) >> 5);
        payload.extend_from_slice(&data[7..size]);
        sizes.push((size - 7) as u32);
        data = &data[size..];
    }
    (payload, sizes)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("gpac-rs-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn graph_rejects_foreign_ids_and_ambiguous_strings() {
    let mut first = Graph::new();
    let a = first.source("input.aac").unwrap();
    let b = first.destination("output.m4a").unwrap();
    first.connect(&a, &b).unwrap();

    let mut other = Graph::new();
    let foreign = other.filter("inspect").unwrap();
    assert!(matches!(
        first.connect(&a, &foreign),
        Err(Error::ForeignNode)
    ));
    assert!(matches!(
        other.connect(&a, &foreign),
        Err(Error::ForeignNode)
    ));
    assert!(matches!(
        first.filter("bad\0filter"),
        Err(Error::InteriorNul(_))
    ));
    assert!(matches!(
        first.source_url("bad\0url"),
        Err(Error::InteriorNul(_))
    ));
    for c in [':', '#', '?', '%'] {
        let path = format!("name{c}option.aac");
        assert!(matches!(first.source(&path), Err(Error::ReservedPathCharacter(got)) if got == c));
        assert!(
            matches!(first.destination(&path), Err(Error::ReservedPathCharacter(got)) if got == c)
        );
    }
    for format in ["", ".mp4", "mp4:frag", "a/b", "a\0b", "é", "abcdefghij"] {
        assert!(matches!(
            first.destination_bytes(format, 1024),
            Err(Error::InvalidOutputFormat)
        ));
    }
    assert!(matches!(
        first.destination_bytes("mp4", usize::MAX),
        Err(Error::InvalidOutputLimit)
    ));

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let invalid = std::ffi::OsStr::from_bytes(b"invalid-\xff.aac");
        assert!(matches!(first.source(invalid), Err(Error::NonUtf8Path)));
    }
}

// Keep native scenarios in one test: the public contract intentionally permits
// only one process runtime, including across concurrently executing tests.
#[test]
fn remux_preserves_samples_and_owns_native_lifetimes() -> Result<(), Box<dyn std::error::Error>> {
    let scratch = Scratch::new();
    let input = scratch.0.join("tone with spaces é.aac");
    let output = scratch.0.join("nested/output with spaces é.m4a");
    fs::write(&input, AAC)?;

    let runtime = Runtime::new()?;
    assert!(runtime.version().starts_with("26.07"));
    assert!(matches!(Runtime::new(), Err(Error::RuntimeInUse)));
    assert!(
        std::thread::spawn(|| matches!(Runtime::new(), Err(Error::RuntimeInUse)))
            .join()
            .unwrap()
    );
    assert!(matches!(
        runtime.session(Graph::new()),
        Err(Error::EmptyGraph)
    ));

    // Failure after a source has loaded must clean up the partial native graph.
    let mut invalid = Graph::new();
    let source = invalid.source_bytes(AAC.to_vec())?;
    let filter = invalid.filter("no_such_gpac_rs_filter")?;
    invalid.connect(&source, &filter)?;
    assert!(matches!(runtime.session(invalid), Err(Error::Native { code, .. }) if code < 0));

    let mut missing = Graph::new();
    let source = missing.source(scratch.0.join("missing.aac"))?;
    let destination = missing.destination(scratch.0.join("missing.m4a"))?;
    missing.connect(&source, &destination)?;
    assert!(matches!(runtime.session(missing), Err(Error::Native { code, .. }) if code < 0));

    let mut graph = Graph::new();
    let source = graph.source(&input)?;
    let mux = graph.filter("mp4mx")?;
    let destination = graph.destination(&output)?;
    graph.connect(&source, &mux)?;
    graph.connect(&mux, &destination)?;
    let mut session = runtime.session(graph)?;
    let mut second = Graph::new();
    let source = second.source_bytes(AAC.to_vec())?;
    let destination = second.destination(scratch.0.join("cancelled.m4a"))?;
    second.connect(&source, &destination)?;
    let second = runtime.session(second)?;
    // Sessions retain global initialization even after the user's handle drops.
    drop(runtime);
    second.cancel()?;
    assert!(matches!(Runtime::new(), Err(Error::RuntimeInUse)));
    let mut complete = false;
    for _ in 0..10_000 {
        if session.step()? == Progress::Complete {
            complete = true;
            break;
        }
    }
    assert!(complete, "finite media did not reach EOS");
    assert_eq!(session.step()?, Progress::Complete);
    session.run()?; // also closes output before the independent checks below

    let mp4 = fs::read(&output)?;
    let (payload, sizes) = aac_payloads(AAC);
    assert_eq!(sizes.len(), 4);
    assert_eq!(box_body(&mp4, b"mdat"), payload);
    let mut stsz = box_body(&mp4, b"moov");
    for name in [b"trak", b"mdia", b"minf", b"stbl", b"stsz"] {
        stsz = box_body(stsz, name);
    }
    assert_eq!(u32::from_be_bytes(stsz[4..8].try_into()?), 0); // variable-size samples
    assert_eq!(u32::from_be_bytes(stsz[8..12].try_into()?), 4);
    let (entries, remainder) = stsz[12..].as_chunks::<4>();
    assert!(remainder.is_empty());
    let stored_sizes: Vec<u32> = entries
        .iter()
        .map(|bytes| u32::from_be_bytes(*bytes))
        .collect();
    assert_eq!(stored_sizes, sizes);

    // Reinitialization and the auto-resolved graph path.
    let runtime = Runtime::new()?;
    let roundtrip = scratch.0.join("roundtrip.aac");
    let mut graph = Graph::new();
    let source = graph.source_bytes(mp4)?;
    let destination = graph.destination(&roundtrip)?;
    graph.connect(&source, &destination)?;
    runtime.session(graph)?.run()?;
    assert_eq!(
        aac_payloads(&fs::read(roundtrip)?),
        (payload.clone(), sizes)
    );

    // A slice is copied: callers can mutate/drop it before the session exists.
    // A nameless ADTS source must be detected by content rather than extension.
    let memory_output = scratch.0.join("from-memory.m4a");
    let mut graph = Graph::new();
    let mut bytes = AAC.to_vec();
    let source = graph.source_bytes(bytes.as_slice())?;
    bytes.fill(0);
    drop(bytes);
    let destination = graph.destination(&memory_output)?;
    graph.connect(&source, &destination)?;
    let session = runtime.session(graph)?;
    drop(runtime);
    session.run()?;
    assert_eq!(box_body(&fs::read(memory_output)?, b"mdat"), payload);

    // Drop must also tear down memory resources if no processing occurs.
    let runtime = Runtime::new()?;
    let mut graph = Graph::new();
    let source = graph.source_bytes(AAC)?;
    let destination = graph.destination(scratch.0.join("dropped.m4a"))?;
    graph.connect(&source, &destination)?;
    drop(runtime.session(graph)?);

    // No implicit connections: accidentally omitting connect must not succeed
    // with an empty output and discard the input silently.
    let mut unlinked = Graph::new();
    unlinked.source(&input)?;
    unlinked.destination(scratch.0.join("unlinked.m4a"))?;
    assert!(matches!(
        runtime.session(unlinked),
        Err(Error::UnconnectedEndpoint { .. })
    ));
    assert!(!scratch.0.join("unlinked.m4a").exists());

    let mut unlinked = Graph::new();
    unlinked.source_bytes(AAC)?;
    assert!(matches!(
        runtime.session(unlinked),
        Err(Error::UnconnectedEndpoint { .. })
    ));

    // An output-open failure may surface during loading or only while running.
    let blocked = scratch.0.join("directory-not-file.m4a");
    fs::create_dir(&blocked)?;
    let mut graph = Graph::new();
    let source = graph.source(&input)?;
    let destination = graph.destination(&blocked)?;
    graph.connect(&source, &destination)?;
    let failure = runtime.session(graph).and_then(|session| session.run());
    assert!(
        matches!(failure, Err(Error::Native { code, .. }) if code < 0),
        "{failure:?}"
    );

    // All-memory fan-out: captures must stay distinct even after native teardown
    // and must not retain global initialization. Fast-start must insert metadata
    // before media even when all media fits within the muxer's output buffer.
    let mut graph = Graph::new();
    let source = graph.source_bytes(AAC)?;
    let mux = graph.filter("mp4mx:store=fstart")?;
    let mp4 = graph.destination_bytes("m4a", 16_384)?;
    let aac = graph.destination_bytes("aac", 2048)?;
    graph.connect(&source, &mux)?;
    graph.connect(&mux, &mp4)?;
    graph.connect(&source, &aac)?;
    let session = runtime.session(graph)?;
    drop(runtime);
    let mut outputs = session.run()?;
    drop(Runtime::new()?);
    let mut foreign = Graph::new();
    foreign.source_bytes(AAC)?;
    foreign.filter("mp4mx:store=fstart")?;
    let foreign = foreign.destination_bytes("m4a", 16_384)?;
    assert!(outputs.take(&foreign).is_none()); // same index, different graph
    assert!(outputs.take(&source).is_none());
    let mp4_bytes = outputs.take(&mp4).expect("missing MP4 output");
    assert!(outputs.take(&mp4).is_none()); // take only once

    // Capture-mode MP4 reserves padding before its samples in mdat. Validate the
    // payload independently here, then validate sample offsets by demuxing below.
    assert!(box_body(&mp4_bytes, b"mdat").ends_with(&payload));
    assert!(box_body(&mp4_bytes, b"moov").as_ptr() < box_body(&mp4_bytes, b"mdat").as_ptr());
    let aac_bytes = outputs.take(&aac).expect("missing AAC output");
    assert_eq!(aac_payloads(&aac_bytes), aac_payloads(AAC));

    // Read back the captured MP4 entirely in memory. A truncated finalization,
    // broken patch offset or incorrect read cursor must not preserve all samples.
    let runtime = Runtime::new()?;
    let mut graph = Graph::new();
    let source = graph.source_bytes(mp4_bytes)?;
    let destination = graph.destination_bytes("aac", 2048)?;
    graph.connect(&source, &destination)?;
    let bytes = runtime.session(graph)?.run()?.take(&destination).unwrap();
    assert_eq!(aac_payloads(&bytes), aac_payloads(AAC));

    // Cross the initial 4 KiB allocation, then test both sides of the inclusive
    // limit. Earlier data must survive growth; the expected ADTS bytes come from
    // the input, not from a previous successful capture.
    let repeated = AAC.repeat(11);
    for limit in [repeated.len() - 1, repeated.len()] {
        let mut graph = Graph::new();
        let source = graph.source_bytes(repeated.as_slice())?;
        let destination = graph.destination_bytes("aac", limit)?;
        graph.connect(&source, &destination)?;
        let result = runtime.session(graph)?.run();
        if limit == repeated.len() {
            assert_eq!(result?.take(&destination).unwrap(), repeated);
        } else {
            assert!(
                matches!(result, Err(Error::OutputLimitExceeded { limit: got }) if got == limit)
            );
        }
    }

    let mut graph = Graph::new();
    let source = graph.source_bytes(AAC)?;
    let destination = graph.destination_bytes("aac", 0)?;
    graph.connect(&source, &destination)?;
    let mut session = runtime.session(graph)?;
    let mut failure = None;
    for _ in 0..10_000 {
        match session.step() {
            Ok(Progress::Pending) => {}
            Ok(Progress::Complete) => panic!("zero-capacity output unexpectedly succeeded"),
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    assert!(matches!(
        failure,
        Some(Error::OutputLimitExceeded { limit: 0 })
    ));
    assert!(matches!(session.step(), Err(Error::SessionFailed)));
    assert!(matches!(session.run(), Err(Error::SessionFailed)));

    // Output state created before a later filter-load failure must be cleaned up.
    let mut graph = Graph::new();
    let destination = graph.destination_bytes("aac", 2048)?;
    let invalid = graph.filter("no_such_gpac_rs_filter")?;
    graph.connect(&invalid, &destination)?;
    assert!(matches!(runtime.session(graph), Err(Error::Native { .. })));
    for cancel in [false, true] {
        let mut graph = Graph::new();
        let source = graph.source_bytes(AAC)?;
        let destination = graph.destination_bytes("aac", 2048)?;
        graph.connect(&source, &destination)?;
        let session = runtime.session(graph)?;
        if cancel {
            session.cancel()?;
        } else {
            drop(session);
        }
    }
    drop(runtime);
    drop(Runtime::new()?);
    Ok(())
}
