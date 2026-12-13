fn main() {
    // Embed the application icon and version info in the Windows executable.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../packaging/icons/construct.ico");
        res.set("ProductName", "Construct");
        res.set("FileDescription", "Construct parametric CAD");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed the Windows icon: {e}");
        }
    }
    println!("cargo:rerun-if-changed=../../packaging/icons/construct.ico");
}
