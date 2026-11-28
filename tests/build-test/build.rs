fn main() {
    let version = if cfg!(feature = "gpac-26-02") {
        gpac_src::Version::V26_02_0
    } else {
        gpac_src::Version::V26_07_0
    };
    let artifacts = gpac_src::Build::new(version).build();
    cc::Build::new()
        .file("smoke.c")
        .include(artifacts.include_dir())
        .compile("smoke");
    artifacts.print_cargo_metadata();
    println!("cargo:rerun-if-changed=smoke.c");
    println!("cargo:rerun-if-changed=build.rs");
}
