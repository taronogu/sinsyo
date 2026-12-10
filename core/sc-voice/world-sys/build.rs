//! Compiles the vendored WORLD sources and the C shim into one static library.
//! 取り込んだ WORLD のソースと C の橋渡しを、1 つの静的ライブラリにする。

const WORLD_SRC: &str = "vendor/World/src";
const SHIM: &str = "shim/shim.cpp";
const WORLD_FILES: [&str; 7] = [
    "cheaptrick.cpp",
    "common.cpp",
    "d4c.cpp",
    "fft.cpp",
    "harvest.cpp",
    "matlabfunctions.cpp",
    "synthesis.cpp",
];

fn main() {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++11")
        // Always optimised: unoptimised, the tests take minutes.
        // 常に最適化する。最適化なしでは試験に何分もかかる。
        .opt_level(3)
        .include(WORLD_SRC)
        .warnings(false)
        .flag_if_supported("-fno-exceptions")
        .flag_if_supported("-fno-rtti")
        .file(SHIM);

    for file in WORLD_FILES {
        build.file(format!("{WORLD_SRC}/{file}"));
    }

    // The app ships one .so, so the C++ runtime goes inside it.
    // アプリは .so を 1 つだけ載せるので、C++ のランタイムも中に入れる。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        build.cpp_link_stdlib("c++_static");
        println!("cargo:rustc-link-lib=c++abi");
    }

    build.compile("scworld");
    println!("cargo:rerun-if-changed={WORLD_SRC}");
    println!("cargo:rerun-if-changed={SHIM}");
}
