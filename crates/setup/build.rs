//! The NSIS installer to embed comes from `SOFA_SETUP_PAYLOAD` (set by build-installer.ps1).
//! Without it the app builds with no payload (workspace builds, CI) and says so when run.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=SOFA_SETUP_PAYLOAD");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("payload.exe");
    match std::env::var_os("SOFA_SETUP_PAYLOAD") {
        Some(path) => {
            println!("cargo:rerun-if-changed={}", path.to_string_lossy());
            std::fs::copy(&path, &out).expect("copying SOFA_SETUP_PAYLOAD");
        }
        None => std::fs::write(&out, []).expect("writing an empty payload"),
    }
    tauri_build::build()
}
