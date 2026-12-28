fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=addon");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set_manifest_file("assets/app.manifest")
        .set("ProductName", "Kikita WoW Voice")
        .set("FileDescription", "Kikita WoW Voice")
        .compile()
        .expect("ресурсы Windows");
}
