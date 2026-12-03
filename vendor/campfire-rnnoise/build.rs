// Static RNNoise v0.2 + full embedded model. No build-time downloads.
use std::{
    env,
    path::{Path, PathBuf},
};

const SOURCES: &[&str] = &[
    "denoise.c",
    "rnn.c",
    "pitch.c",
    "kiss_fft.c",
    "celt_lpc.c",
    "nnet.c",
    "nnet_default.c",
    "parse_lpcnet_weights.c",
    "rnnoise_data.c",
    "rnnoise_tables.c",
    "x86/x86_dnn_map.c",
    "x86/x86cpu.c",
];

fn configured(source: &Path, msvc: bool) -> cc::Build {
    let mut build = cc::Build::new();
    build
        .include(source.join("include"))
        .include(source.join("src"))
        .std("c11")
        .opt_level(3)
        .debug(false)
        .define("RNNOISE_BUILD", "1")
        .define("HAVE_STDINT_H", "1")
        .define("DISABLE_DEBUG_FLOAT", "1")
        .define("RNN_ENABLE_X86_RTCD", "1");
    if env::var_os("CARGO_FEATURE_TEST_SUPPORT").is_some() {
        build.define("CAMPFIRE_RNNOISE_TEST_SUPPORT", "1");
    }
    if msvc {
        // x64 already guarantees SSE2. MSVC does not declare GCC's feature
        // macros, which RNNoise uses to select its portable SSE2 baseline.
        build
            .define("__SSE__", "1")
            .define("__SSE2__", "1")
            .define("restrict", "__restrict")
            .define("_CRT_SECURE_NO_WARNINGS", "1")
            .flag("/fp:precise");
    } else {
        build.define("CPU_INFO_BY_C", "1").flag("-fno-fast-math");
    }
    build
}

fn main() {
    let source_directory = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("native");
    let source = source_directory.as_path();
    assert_eq!(
        env::var("CARGO_CFG_TARGET_ARCH").unwrap(),
        "x86_64",
        "Campfire RNNoise currently supports x86_64 only"
    );
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    assert!(msvc || env::var("CARGO_CFG_TARGET_OS").unwrap() == "linux");
    for directory in ["src", "include"] {
        println!(
            "cargo:rerun-if-changed={}",
            source.join(directory).display()
        );
    }

    // Compile feature-specific translation units separately. Neither the Rust
    // executable nor RNNoise's baseline translation units require AVX2.
    let mut sse = configured(source, msvc);
    sse.cargo_metadata(false)
        .file(source.join("src/x86/nnet_sse4_1.c"));
    if msvc {
        sse.define("__SSE4_1__", "1");
    } else {
        sse.flag("-msse4.1");
    }
    let mut objects = sse.compile_intermediates();
    let mut avx = configured(source, msvc);
    avx.cargo_metadata(false)
        .file(source.join("src/x86/nnet_avx2.c"));
    if msvc {
        avx.flag("/arch:AVX2");
    } else {
        avx.flag("-mavx").flag("-mavx2").flag("-mfma");
    }
    objects.extend(avx.compile_intermediates());

    let mut baseline = configured(source, msvc);
    baseline.files(SOURCES.iter().map(|name| source.join("src").join(name)));
    baseline.objects(objects);
    baseline.compile("campfire_rnnoise_native");
    if !msvc {
        println!("cargo:rustc-link-lib=m");
    }
}
