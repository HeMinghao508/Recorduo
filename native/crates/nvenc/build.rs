//! Static bitfield adapter only. The driver itself is loaded on demand.
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/abi.c");
    println!("cargo:rerun-if-changed=vendor/nvEncodeAPI.h");
    let header = fs::read("vendor/nvEncodeAPI.h").unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(header)),
        "4fe4094541ef0f8a13249d97a8692dc5f835a6e9dd42eeadb3e2f7321d54dc7e"
    );
    println!("cargo:rerun-if-env-changed=RECORDUO_LLVM_BIN");
    // An empty prefix lets Command resolve LLVM tools from PATH.
    let bin = env::var_os("RECORDUO_LLVM_BIN").map(PathBuf::from).unwrap_or_default();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let obj = out.join("nvenc-abi.o");
    assert!(
        Command::new(bin.join("clang.exe"))
            .args([
                "-std=c11",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Os",
                "-c",
                "src/abi.c",
                "-Ivendor",
                "-o"
            ])
            .arg(&obj)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(bin.join("llvm-ar.exe"))
            .arg("rcs")
            .arg(out.join("libmio_nvabi.a"))
            .arg(obj)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=mio_nvabi");
}
