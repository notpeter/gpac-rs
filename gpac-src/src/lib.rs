//! Build a static libgpac and matching headers from a Cargo build script.
//!
//! This crate provides build tooling only, not Rust bindings to GPAC.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// An explicitly selected upstream release; no additive Cargo version features.
#[derive(Clone, Copy, Debug)]
pub enum Version {
    V26_02_0,
    V26_07_0,
}

impl Version {
    fn release(self) -> &'static str {
        match self {
            Self::V26_02_0 => "26.02.0",
            Self::V26_07_0 => "26.07.0",
        }
    }

    fn revision(self) -> &'static str {
        match self {
            Self::V26_02_0 => "118e60a905878e56dc4f9c5b309143c5f447c702",
            Self::V26_07_0 => "a07cbfff238a331233e11e916f9fb185d5da8604",
        }
    }
}

/// Configuration for one GPAC source build.
pub struct Build {
    version: Version,
    source: Option<PathBuf>,
}

impl Build {
    pub fn new(version: Version) -> Self {
        Self {
            version,
            source: None,
        }
    }

    /// Use an experimental local checkout instead of the vendored release.
    /// The source tree is copied, never configured or modified in place.
    pub fn source_dir(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.source = Some(path.into());
        self
    }

    /// Compile for Cargo's TARGET using the compiler/archiver selected by `cc`.
    /// Panics on unsupported targets, I/O failures, or compiler errors.
    pub fn build(&self) -> Artifacts {
        let os = env::var("CARGO_CFG_TARGET_OS").expect("run from a Cargo build script");
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        assert!(
            arch != "wasm32" && arch != "wasm64",
            "Wasm/WASI require a GPAC platform port"
        );
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("gpac-src");
        let source = out.join("source");
        if source.exists() {
            fs::remove_dir_all(&source).unwrap();
        }
        fs::create_dir_all(&source).unwrap();
        if let Some(custom) = &self.source {
            for directory in ["include", "src", "modules/dektec_out"] {
                copy_tree(&custom.join(directory), &source.join(directory));
            }
            println!("cargo:rerun-if-changed={}", custom.display());
        } else {
            let archive = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("vendor")
                .join(format!("gpac-{}.tar.gz", self.version.release()));
            println!("cargo:rerun-if-changed={}", archive.display());
            tar::Archive::new(flate2::read::GzDecoder::new(
                fs::File::open(archive).unwrap(),
            ))
            .unpack(&source)
            .unwrap();
        }
        let include = source.join("include");
        let mut config = include_str!("configuration.h").to_owned();
        let mut define = |name: &str| config.push_str(&format!("\n#define {name} 1\n"));
        let platform = match os.as_str() {
            "windows" => "WIN32",
            "linux" => "LINUX",
            "android" => "ANDROID",
            "macos" | "ios" | "tvos" | "watchos" | "visionos" => "DARWIN",
            "freebsd" => "FREEBSD",
            "illumos" | "solaris" => "SUNOS",
            _ => "GENERIC",
        };
        define(&format!("GPAC_CONFIG_{platform}"));
        if matches!(os.as_str(), "ios" | "tvos" | "watchos" | "visionos") {
            define("GPAC_CONFIG_IOS");
        }
        if env::var("CARGO_CFG_TARGET_POINTER_WIDTH").unwrap() == "64" {
            define("GPAC_64_BITS");
        }
        if env::var("CARGO_CFG_TARGET_ENDIAN").unwrap() == "big" {
            define("GPAC_BIG_ENDIAN");
        }
        if matches!(arch.as_str(), "arm" | "aarch64") {
            define("GPAC_CONFIG_ARM");
        }
        if os != "windows" {
            for name in [
                "GPAC_HAS_IPV6",
                "GPAC_HAS_POLL",
                "GPAC_HAS_SOCK_UN",
                "GPAC_HAS_IFADDRS",
            ] {
                define(name);
            }
        }
        config.push_str("\n#endif\n");
        fs::write(include.join("gpac/configuration.h"), config).unwrap();
        let revision = if self.source.is_some() {
            "custom"
        } else {
            self.version.revision()
        };
        fs::write(
            include.join("gpac/revision.h"),
            format!("#define GPAC_GIT_REVISION \"{revision}\"\n"),
        )
        .unwrap();

        // Collect explicitly listed objects, not arbitrary .c files or Make rules.
        // Optional features are preprocessor-gated by configuration.h.
        let makefile = fs::read_to_string(source.join("src/Makefile")).unwrap();
        let mut files = BTreeSet::new();
        for line in makefile.lines() {
            if !line.starts_with("LIBGPAC_")
                || line.starts_with("LIBGPAC_QUICKJS")
                || line.starts_with("LIBGPAC_JSMODS")
            {
                continue;
            }
            if let Some((_, objects)) = line.split_once('=') {
                for object in objects.split_whitespace().filter(|s| s.ends_with(".o")) {
                    let file = source.join("src").join(object).with_extension("c");
                    assert!(file.is_file(), "missing GPAC source: {}", file.display());
                    files.insert(file);
                }
            }
        }
        assert!(!files.is_empty(), "no GPAC sources found");
        let lib = out.join("lib");
        fs::create_dir_all(&lib).unwrap();
        let mut compiler = cc::Build::new();
        compiler
            .files(files)
            .include(&include)
            .out_dir(&lib)
            .warnings(false)
            .cargo_metadata(false)
            .flag_if_supported("-std=gnu99")
            .define("_FILE_OFFSET_BITS", "64")
            .define("_LARGEFILE_SOURCE", None);
        if os == "windows" {
            compiler
                .define("WIN32", None)
                .define("WIN32_LEAN_AND_MEAN", None)
                .define("_CRT_SECURE_NO_WARNINGS", None);
        } else {
            compiler
                .define("_GNU_SOURCE", None)
                .flag_if_supported("-pthread");
        }
        compiler.compile("gpac");
        Artifacts { include, lib, os }
    }
}

/// Paths and transitive system libraries for the completed static build.
pub struct Artifacts {
    include: PathBuf,
    lib: PathBuf,
    os: String,
}

impl Artifacts {
    pub fn include_dir(&self) -> &Path {
        &self.include
    }
    pub fn lib_dir(&self) -> &Path {
        &self.lib
    }

    /// Emit this after any consumer C archive that refers to GPAC symbols.
    pub fn print_cargo_metadata(&self) {
        println!("cargo:rustc-link-search=native={}", self.lib.display());
        println!("cargo:rustc-link-lib=static=gpac");
        let libraries: &[&str] = match self.os.as_str() {
            "windows" => &[
                "ws2_32", "winmm", "advapi32", "shell32", "ole32", "uuid", "iphlpapi", "psapi",
            ],
            "macos" | "ios" | "tvos" | "watchos" | "visionos" => &["m", "pthread"],
            "android" => &["m", "dl", "log"],
            "illumos" | "solaris" => &["m", "pthread", "dl", "socket", "nsl"],
            "freebsd" | "openbsd" | "netbsd" | "dragonfly" => &["m", "pthread"],
            _ => &["m", "pthread", "dl"],
        };
        for library in libraries {
            println!("cargo:rustc-link-lib={library}");
        }
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let destination = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &destination);
        } else {
            fs::copy(entry.path(), destination).unwrap();
        }
    }
}
