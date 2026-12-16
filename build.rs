fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        res.set_icon("Assets/GlassDock.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "GlassDock");
        res.set("FileDescription", "GlassDock v3.0.0 — Native Rust macOS Dock, Dynamic Island & Magic Lamp");
        res.set("CompanyName", "Salman89007");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winres compile warning: {e}");
        }
    }
    println!("cargo:rerun-if-changed=Assets/GlassDock.ico");
    println!("cargo:rerun-if-changed=app.manifest");
}
