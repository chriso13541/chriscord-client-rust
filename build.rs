// Links the system libraries by soname, so building needs no -dev packages
// beyond a C linker: the runtime libraries every desktop has are enough.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for lib in [
        "libcrypto.so.3", "libssl.so.3", "libX11.so.6", "libcairo.so.2",
        "libpango-1.0.so.0", "libpangocairo-1.0.so.0", "libgobject-2.0.so.0",
        "libglib-2.0.so.0", "libgdk_pixbuf-2.0.so.0", "libfontconfig.so.1",
    ] {
        println!("cargo:rustc-link-arg=-l:{lib}");
    }
}
