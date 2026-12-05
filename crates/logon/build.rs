//! Link-time hardening for the SYSTEM binary.
//!
//! `/DEPENDENTLOADFLAG:0x800` (`LOAD_LIBRARY_SEARCH_SYSTEM32`) makes the loader resolve this
//! exe's statically imported DLLs from System32 only, never from the exe folder. Runtime
//! `LoadLibrary` calls are covered by `SetDefaultDllDirectories` at the top of `main`.
//! Applied to the binary only (`-bins`), MSVC linker only.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc");
    if msvc {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
