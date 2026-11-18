fn main() {
    println!("cargo:rerun-if-changed=assets/Campfire.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/Campfire.ico")
            .set("ProductName", "Campfire")
            .set("FileDescription", "Campfire — общение с друзьями")
            .compile()
            .expect("Could not embed Campfire icon");
    }
}
