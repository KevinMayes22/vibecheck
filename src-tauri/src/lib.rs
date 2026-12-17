//! Tauri app shell. All logic lives in `vc-core`; the frontend only renders.
//!
//! * [`core::Core`] owns the engine state and implements what the commands do (testable without Tauri).
//! * `commands` are thin async wrappers; `events` are the typed pushes; both are exported to `src/bindings.ts` by
//!   tauri-specta (on every debug start, and checked by the `bindings_are_up_to_date` test, which CI runs).

mod commands;
mod core;
mod dto;
mod events;
mod host;
mod logging;
mod notices;
mod paths;
mod settings;

use std::sync::Arc;

use specta_typescript::Typescript;
use tauri::Manager;
use tauri_specta::{Builder, collect_commands, collect_events};
use vc_core::models::{CredentialManagerStore, ModelsError, Secret, TokenStore};
use vc_core::volumes::SystemVolumes;

use crate::core::{Core, CoreConfig};
use crate::host::TauriHost;
use crate::paths::AppPaths;

/// Where the generated TypeScript client lives, relative to this crate.
pub const BINDINGS_FILE: &str = "../src/bindings.ts";

/// The tauri-specta builder: every command and event the UI can use.
pub fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            commands::models_overview,
            commands::model_status,
            commands::model_download,
            commands::model_cancel,
            commands::model_verify,
            commands::model_import,
            commands::token_set,
            commands::token_clear,
            commands::engine_state,
            commands::device_get,
            commands::device_set,
            commands::settings_get,
            commands::settings_set,
            commands::open_logs_folder,
            commands::roots_list,
            commands::root_add,
            commands::rebind_confirm,
            commands::root_remove,
            commands::root_confirm_missing,
            commands::packs_list,
            commands::pack_kind_override,
            commands::scan_errors_list,
            commands::scan_root,
            commands::scan_all,
            commands::scan_cancel,
            commands::scan_cancel_all,
            commands::scan_queue,
            commands::root_keep_missing,
            commands::star,
            commands::unstar,
            commands::shortlist_list,
            commands::search,
            commands::more_like_this,
            commands::window_scores,
            commands::prepare_audio,
            commands::cancel_prepare,
            commands::reveal_audio,
            commands::extract_audio_to,
            commands::drag_out_prepare,
            commands::start_drag_out,
            commands::check_location_online,
            commands::extract_cache_info,
            commands::extract_cache_clear,
            commands::open_model_page,
            commands::open_models_folder,
            commands::open_notices,
            commands::pick_folder,
            commands::pick_files,
            commands::model_update_state,
            commands::model_update_start,
            commands::model_update_later,
            commands::model_update_switch_now,
        ])
        .events(collect_events![
            events::ModelDownloadProgress,
            events::ModelStatusChanged,
            events::EngineStateChanged,
            events::RootOnline,
            events::RootOffline,
            events::RootMissing,
            events::RootUnconfirmed,
            events::LibraryChanged,
            events::PreparePackProgress,
            events::ScanQueue,
            events::ScanProgress,
            events::ScanFinished,
            events::ModelUpdateChanged,
        ])
        // Byte counts and row ids stay far below 2^53.
        .dangerously_cast_bigints_to_number()
        // One TypeScript type per Rust type: no separate `_Serialize` / `_Deserialize` shapes (which exist only because a
        // float can serialise as null).
        .disable_serde_phases()
}

/// Writes the TypeScript client to `path`.
pub fn export_bindings(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    specta_builder().export(Typescript::default(), path)?;
    Ok(())
}

/// The token store when Windows Credential Manager cannot be opened: nothing is kept anywhere else.
struct UnavailableTokenStore(String);

impl TokenStore for UnavailableTokenStore {
    fn get(&self) -> Result<Option<Secret>, ModelsError> {
        Ok(None)
    }

    fn set(&self, _token: &Secret) -> Result<(), ModelsError> {
        Err(ModelsError::Token(format!(
            "Windows Credential Manager is not available: {}",
            self.0
        )))
    }

    fn clear(&self) -> Result<(), ModelsError> {
        Ok(())
    }
}

fn token_store() -> Arc<dyn TokenStore> {
    match CredentialManagerStore::new() {
        Ok(store) => Arc::new(store),
        Err(e) => {
            tracing::warn!(error = %e, "Credential Manager is not available; tokens cannot be stored");
            Arc::new(UnavailableTokenStore(e.to_string()))
        }
    }
}

/// Keeps the log writer alive (see `run`).
struct LogGuard(#[allow(dead_code)] Option<tracing_appender::non_blocking::WorkerGuard>);

/// What the "cannot start" dialog says.
fn startup_error_text(error: &str, logs: &std::path::Path) -> String {
    let app = vc_core::APP_NAME;
    let logs = logs.display();
    format!(
        "{app} could not open its library, so it cannot start.\n\n{error}\n\n\
         Close any other copy of {app} that may be running and try again. If it keeps happening, the log in {logs} \
         has details."
    )
}

/// A native error box, shown before the app exits because the engine could not start (a locked or corrupt library
/// database would otherwise make the app vanish without a word). Works without the event loop.
fn show_startup_error(error: &str, logs: &std::path::Path) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(vc_core::APP_NAME)
        .set_description(startup_error_text(error, logs))
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Build and run the Tauri application.
pub fn run() {
    let Some(paths) = AppPaths::from_env() else {
        eprintln!(
            "{} needs the LOCALAPPDATA and APPDATA folders",
            vc_core::APP_NAME
        );
        std::process::exit(1);
    };
    if let Err(e) = paths.create_all() {
        eprintln!("cannot create {}: {e}", paths.local.display());
        std::process::exit(1);
    }
    let logs = paths.logs();

    let builder = specta_builder();
    let result = tauri::Builder::default()
        // Must be first. Two processes would share `models\*.part` and the database; the second launch focuses the
        // first one's window instead.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            // The log starts here, not before the builder: a second launch exits inside the single-instance plugin
            // (above) and must not log "starting" or rotate the running app's log. The guard lives as long as the app:
            // dropping it stops the log writer.
            app.manage(LogGuard(logging::init(&logs)));
            tracing::info!(version = vc_core::version(), "starting");
            #[cfg(debug_assertions)]
            {
                let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(BINDINGS_FILE);
                if let Err(e) = builder.export(Typescript::default(), &target) {
                    tracing::warn!(error = %e, "cannot write src/bindings.ts");
                }
            }
            builder.mount_events(app)?;
            let core = match Core::new(CoreConfig {
                paths,
                host: Arc::new(TauriHost::new(app.handle().clone())),
                token: token_store(),
                volumes: Arc::new(SystemVolumes),
                manifest: None,
            }) {
                Ok(core) => core,
                Err(e) => {
                    // No window would work without the engine (the library may be locked or damaged): say why.
                    tracing::error!(error = %e, "cannot start the engine");
                    show_startup_error(&e.to_string(), &logs);
                    return Err(e.into());
                }
            };
            core.start();
            app.manage(core);
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(err) = result {
        tracing::error!(error = %err, "the app stopped with an error");
        eprintln!("error while running {}: {err}", vc_core::APP_NAME);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn the_startup_error_names_the_problem_and_the_log() {
        let text = startup_error_text("database is locked", std::path::Path::new("C:\\logs"));
        assert!(text.contains("database is locked"));
        assert!(text.contains("C:\\logs"));
    }
}

#[cfg(test)]
mod bindings_tests {
    use super::*;

    fn normalised(text: &str) -> String {
        text.replace("\r\n", "\n")
    }

    /// `src/bindings.ts` must be what the current commands and types generate. Regenerate with
    /// `VC_UPDATE_BINDINGS=1 cargo test -p vibecheck bindings_are_up_to_date` (a debug `pnpm tauri dev` does it too).
    #[test]
    fn bindings_are_up_to_date() {
        let committed = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(BINDINGS_FILE);
        let tmp = tempfile::tempdir().unwrap();
        let generated_path = tmp.path().join("bindings.ts");
        export_bindings(&generated_path).unwrap();
        let generated = std::fs::read_to_string(&generated_path).unwrap();
        if std::env::var_os("VC_UPDATE_BINDINGS").is_some() {
            std::fs::write(&committed, &generated).unwrap();
            return;
        }
        let current = std::fs::read_to_string(&committed).unwrap_or_default();
        assert!(
            normalised(&current) == normalised(&generated),
            "src/bindings.ts is stale: run `VC_UPDATE_BINDINGS=1 cargo test -p vibecheck bindings_are_up_to_date` \
             (or start the app with `pnpm tauri dev`) and commit the result"
        );
    }
}
