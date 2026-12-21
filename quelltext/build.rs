fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // Windows: Programmsymbol in die .exe
    if os == "windows" {
        let _ = embed_resource::compile("paket/windows/ws-video.rc", embed_resource::NONE);
    }
    // Windows und macOS melden Schriften anders an (siehe src/plattform.rs)
    if os != "linux" { return; }
    // für das Neuladen der Schriften nach dem Installieren (siehe src/fonts.rs)
    println!("cargo:rustc-link-lib=pangoft2-1.0");
    println!("cargo:rustc-link-lib=fontconfig");
}
