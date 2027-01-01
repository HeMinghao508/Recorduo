use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=recorduo.rc");
    println!("cargo:rerun-if-changed=recorduo.manifest");
    println!("cargo:rerun-if-changed=../../Program/Recorduo.ico");

    // native/env.ps1 puts the project's LLVM MinGW tools on PATH.
    let obj = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("recorduo-icon.o");
    let status = Command::new("windres.exe")
        .arg(format!("-DAPP_VERSION_NUM={},{},{},0", env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"), env!("CARGO_PKG_VERSION_PATCH")))
        .arg(format!("-DAPP_VERSION_TEXT={}", env!("CARGO_PKG_VERSION")))
        .args(["-i", "recorduo.rc", "-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .expect("failed to run LLVM windres");
    assert!(status.success(), "failed to compile the Recorduo window resources");
    println!("cargo:rustc-link-arg-bin=recorduo-desktop={}", obj.display());
}
