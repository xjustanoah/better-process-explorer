//! Bettet Icon und Versionsangaben in die .exe ein.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("FileDescription", "Better Process Explorer")
        .set("ProductName", "Better Process Explorer");
    if let Err(e) = res.compile() {
        println!("cargo:warning=Icon nicht eingebettet: {e}");
    }
}
