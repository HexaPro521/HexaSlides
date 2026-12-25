#[path = "vendor/hexa-ui/build/exe.rs"]
mod exe;

fn main() {
    let on = |name: &str| std::env::var_os(name).is_some();
    // `portable`: draw with Skia (or the canvas of a browser) and bring our own icons, instead
    // of using what Windows has.
    println!("cargo:rustc-check-cfg=cfg(portable)");
    if !on("CARGO_CFG_WINDOWS") || on("CARGO_FEATURE_SKIA") {
        println!("cargo:rustc-cfg=portable");
    }
    exe::describe("HexaSlides", "HexaSlides presentations");
}
