//! Gives the Windows programs their icon and what Windows says about them.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../../packaging/icon.ico").set("ProductName", "Roundabout").set("FileDescription", "Roundabout").set("LegalCopyright", "MIT license");
        if let Err(e) = r.compile() {
            println!("cargo:warning=The programs get no icon: {e}");
        }
    }
}
