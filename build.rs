#[path = "src/icon.rs"]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("keystone.ico");
    std::fs::write(&path, icon::app_ico()).unwrap();
    winresource::WindowsResource::new()
        .set_icon(path.to_str().unwrap())
        .set("ProductName", "Keystone")
        .set("FileDescription", "Keystone")
        .compile()
        .unwrap();
}
