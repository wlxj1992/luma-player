fn main() {
    winresource::WindowsResource::new()
        .set("ProductName", "Luma")
        .set("FileDescription", "Luma decoder setup")
        .set("OriginalFilename", "luma-setup.exe")
        .set("InternalName", "luma-setup")
        .set("LegalCopyright", "Copyright 2026 wlxj1992")
        .compile()
        .expect("Windows SDK resource compiler");
}
