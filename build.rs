fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set_manifest_file("assets/app.manifest");
        res.set("ProductName", "SecondChance");
        res.set("FileDescription", "SecondChance Ekran Gecis Araci");
        res.set("LegalCopyright", "SecondChance");
        res.set("FileVersion", "1.8.0");
        res.set("ProductVersion", "1.8.0");
        res.compile().expect("Failed to compile Windows resources");
    }
}
