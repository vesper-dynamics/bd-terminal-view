//! Link against the system `libghostty-vt` shared library.

fn main() {
    println!("cargo:rustc-link-lib=ghostty-vt");
    println!("cargo:rerun-if-changed=build.rs");
}
