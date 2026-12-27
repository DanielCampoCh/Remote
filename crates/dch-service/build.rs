//! Nombre y versión que muestra Windows en las propiedades del archivo; la firma los exige.
#[cfg(windows)]
fn main() -> std::io::Result<()> {
    let mut r = tauri_winres::WindowsResource::new();
    r.set("ProductName", "DCH Remote")
        .set("FileDescription", "Servicio de DCH Remote")
        .set("CompanyName", "DCH")
        .set("OriginalFilename", "dch-service.exe")
        .set("LegalCopyright", "Copyright (C) 2026 DCH. AGPL-3.0-only");
    r.compile()
}
#[cfg(not(windows))]
fn main() {}
