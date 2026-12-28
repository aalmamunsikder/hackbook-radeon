//! Says where LLVM is, as shader/build.rs does.
fn main() {
    let lib = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/tools/mac/lib").canonicalize().expect("kext/get.sh fetches the tools");
    println!("cargo:rustc-link-arg={}", lib.join("libLLVM.so.22.1").display());
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
}
