fn main() {
    println!("cargo:rerun-if-changed=../../resources/icon.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let icon = manifest_dir.join("../../resources/icon.ico");
    if !icon.exists() {
        return;
    }

    let mut resource = winres::WindowsResource::new();
    resource.set_icon(
        icon.to_str()
            .expect("the icon path must be valid UTF-8"),
    );
    resource.set("FileDescription", "CraftDB");
    resource.set("ProductName", "CraftDB");
    resource.set("OriginalFilename", "craftdb.exe");
    resource.set("LegalCopyright", "MIT");
    resource
        .compile()
        .expect("failed to embed the Windows icon resource");
}
