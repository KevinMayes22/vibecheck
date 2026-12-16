//! Tauri app shell. All logic lives in `vc-core`; the frontend only renders.

/// Build and run the Tauri application.
pub fn run() {
    let result = tauri::Builder::default().run(tauri::generate_context!());
    if let Err(err) = result {
        eprintln!("error while running {}: {err}", vc_core::APP_NAME);
        std::process::exit(1);
    }
}
