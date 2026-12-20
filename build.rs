fn main() {
    println!("cargo:rerun-if-changed=assets/luma.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/luma.ico")
        .set("ProductName", "Luma")
        .set("FileDescription", "Luma")
        .set("OriginalFilename", "Luma.exe")
        .set("InternalName", "Luma")
        .set("CompanyName", "Luma Player")
        .set("LegalCopyright", "Copyright 2026 wlxj1992");
    res.compile().expect("Windows SDK resource compiler");
}
