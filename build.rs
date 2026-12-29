//! On Windows, gives `desk-gate.exe` its version information: the product
//! name, the version and the description that Explorer's Properties shows.
//! A code-signing service checks that they are there and that they match the
//! release being signed. Every other platform builds nothing here.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // File and product version, description and original file name come
        // from Cargo.toml by default; the names are said here.
        let mut resource = winresource::WindowsResource::new();
        resource
            .set("ProductName", "desk-gate")
            .set("InternalName", "desk-gate");
        resource
            .compile()
            .expect("embedding desk-gate.exe's version information");
    }
}
