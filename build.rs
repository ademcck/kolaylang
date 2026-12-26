//! Gives kolay.exe its icon.
fn main() {
    println!("cargo::rerun-if-changed=docs/images/kolay.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new().set_icon("docs/images/kolay.ico").compile().expect("the icon could not be added");
    }
}
