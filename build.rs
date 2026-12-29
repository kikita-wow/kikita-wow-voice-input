fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=addon");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set_manifest_file("assets/app.manifest")
        .append_rc_content(
            &std::fs::read_to_string("assets/install.rc").expect("assets/install.rc"),
        )
        .set("ProductName", "Kikita WoW Voice Input")
        .set("FileDescription", "Kikita WoW Voice Input")
        .compile()
        .expect("ресурсы Windows");
}
