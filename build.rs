fn main() {
    println!("cargo:rerun-if-changed=build/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("build/icon.ico")
        .set("ProductName", "Tern")
        .set("FileDescription", "Tern")
        .compile()
        .expect("the Windows icon and version details should compile");
}
