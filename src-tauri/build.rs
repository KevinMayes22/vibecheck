fn main() {
    // DirectML.dll ships next to vibecheck.exe. Delay-loading it lets the app start (and fall back to the CPU, see
    // `vc-core::model::runtime`) if the file is missing, instead of Windows refusing to start the process.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:DirectML.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    tauri_build::build();
}
