fn main() {
    println!("cargo:rerun-if-changed=../../resources/icon.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("../../resources/icon.ico");
    if !icon.exists() {
        return;
    }

    let mut resource = winres::WindowsResource::new();
    resource.set_icon(icon.to_str().expect("the icon path must be valid UTF-8"));
    resource.set("FileDescription", "DBCraft");
    resource.set("ProductName", "DBCraft");
    resource.set("OriginalFilename", "dbcraft.exe");
    resource.set("LegalCopyright", "MIT");
    resource
        .compile()
        .expect("failed to embed the Windows icon resource");

    // winres packs resource.o into libresource.a and emits `-lresource`, but
    // GNU ld only extracts archive members that satisfy an undefined symbol.
    // The resource object defines no symbols, so it is silently dropped and
    // the executable keeps only rustc's default manifest (no icon/version).
    // Link the compiled object directly for GNU targets.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let object = std::path::PathBuf::from(
            std::env::var("OUT_DIR").expect("OUT_DIR is set by Cargo"),
        )
        .join("resource.o");
        println!("cargo:rustc-link-arg-bins={}", object.display());
    }
}
