use gpac::{Graph, Runtime};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths: Vec<_> = std::env::args_os().skip(1).collect();
    if paths.len() != 2 {
        return Err("usage: cargo run -p gpac --example remux -- INPUT OUTPUT".into());
    }
    let runtime = Runtime::new()?;
    let mut graph = Graph::new();
    let source = graph.source(&paths[0])?;
    let destination = graph.destination(&paths[1])?;
    graph.connect(&source, &destination)?;
    runtime.session(graph)?.run()?;
    Ok(())
}
