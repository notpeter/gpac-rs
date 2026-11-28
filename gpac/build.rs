fn main() {
    // One explicit release: the bridge and library always use matching headers.
    let artifacts = gpac_src::Build::new(gpac_src::Version::V26_07_0).build();
    cc::Build::new()
        .files(["src/bridge.c", "src/output.c"])
        .include(artifacts.include_dir())
        .compile("gpac_rs_bridge");
    artifacts.print_cargo_metadata();
    println!("cargo:rerun-if-changed=src/bridge.c");
    println!("cargo:rerun-if-changed=src/output.c");
    println!("cargo:rerun-if-changed=build.rs");
}
