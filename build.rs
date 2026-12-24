fn main() {
    let on = |name: &str| std::env::var_os(name).is_some();
    // `portable`: draw with Skia (or the canvas of a browser) and bring our own icons, instead
    // of using what Windows has.
    println!("cargo:rustc-check-cfg=cfg(portable)");
    if !on("CARGO_CFG_WINDOWS") || on("CARGO_FEATURE_SKIA") {
        println!("cargo:rustc-cfg=portable");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if on("CARGO_CFG_WINDOWS") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico").set("ProductName", "HexaSlides").set("FileDescription", "HexaSlides");
        r.compile().expect("the icon could not be compiled into the program");
    }
}
