fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico").set("ProductName", "HexaSlides").set("FileDescription", "HexaSlides");
    r.compile().expect("the icon could not be compiled into the program");
}
