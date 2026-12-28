//! Compiles the small maths library for the card, and says where LLVM is.
use std::{env, path::PathBuf, process::Command};

fn main() {
    let tools = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../target/tools/mac").canonicalize().expect("kext/get.sh fetches the tools");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("card.bc");
    let done = Command::new(tools.join("bin/clang"))
        .args(["-target", "amdgcn--", "-O2", "-Wall", "-ffp-contract=fast", "-fno-math-errno", "-emit-llvm", "-c", "src/card.c", "-o"])
        .arg(out)
        .status();
    assert!(done.is_ok_and(|status| status.success()), "src/card.c does not compile");
    println!("cargo:rustc-link-search={}", tools.join("lib").display());
    println!("cargo:rustc-link-arg={}", tools.join("lib/libLLVM.so.22.1").display());
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", tools.join("lib").display());
    println!("cargo:rerun-if-changed=src/card.c");
}
