fn main() {
    slint_build::compile("ui/app.slint").expect("the UI compiles");

    // Give the Windows executable its icon, version details and manifest.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/app_icon.ico");
        println!("cargo:rerun-if-changed=assets/app.manifest");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/app_icon.ico")
            .set_manifest_file("assets/app.manifest")
            .set("ProductName", "Portable Authenticator")
            .set("FileDescription", "Portable Authenticator")
            .set("OriginalFilename", "portable-authenticator.exe")
            .set("LegalCopyright", "Portable Authenticator contributors");
        if let Err(error) = resource.compile() {
            // Cross-compiling without a resource compiler still produces a working app.
            if cfg!(windows) {
                panic!("could not embed Windows resources: {error}");
            }
            println!("cargo:warning=Windows resources were not embedded: {error}");
        }
    }
}
