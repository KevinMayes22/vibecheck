//! What the core needs from the outside world: pushing events to the UI, widening the asset-protocol scope, and
//! opening Explorer. The app implements it with Tauri; tests with a recorder.

use std::path::Path;

use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_opener::OpenerExt;
use tauri_specta::Event;

use crate::events::AppEvent;

/// The shell's side of the engine.
pub trait Host: Send + Sync + 'static {
    /// Pushes an event to the UI. Failures are logged by the implementation, never returned.
    fn emit(&self, event: AppEvent);
    /// Lets the asset protocol serve files below `dir` (a library root, or the extract cache).
    fn allow_asset_dir(&self, dir: &Path);
    /// Opens Explorer with `path` selected.
    fn reveal(&self, path: &Path) -> Result<(), String>;
    /// Opens a folder in Explorer.
    fn open_folder(&self, dir: &Path) -> Result<(), String>;
    /// Opens a web page in the default browser (only ever a manifest's model page).
    fn open_url(&self, url: &str) -> Result<(), String>;
    /// Starts a native file drag of `path` out of the main window (returns when the drag ends).
    fn start_drag(&self, path: &Path) -> Result<(), String>;
}

/// The picture under the cursor while dragging (the app icon).
const DRAG_ICON: &[u8] = include_bytes!("../icons/32x32.png");

/// [`Host`] on a running Tauri app.
pub struct TauriHost<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> TauriHost<R> {
    /// Wraps the app handle.
    pub fn new(app: AppHandle<R>) -> Self {
        Self { app }
    }
}

fn log_emit<T>(name: &str, result: tauri::Result<T>) {
    if let Err(e) = result {
        tracing::warn!(event = name, error = %e, "cannot emit event");
    }
}

impl<R: Runtime> Host for TauriHost<R> {
    fn emit(&self, event: AppEvent) {
        let app = &self.app;
        match event {
            AppEvent::ModelProgress(e) => log_emit("model_progress", e.emit(app)),
            AppEvent::ModelStatus(e) => log_emit("model_status", e.emit(app)),
            AppEvent::EngineState(e) => log_emit("engine_state", e.emit(app)),
            AppEvent::RootOnline(e) => log_emit("root_online", e.emit(app)),
            AppEvent::RootOffline(e) => log_emit("root_offline", e.emit(app)),
            AppEvent::RootMissing(e) => log_emit("root_missing", e.emit(app)),
            AppEvent::RootUnconfirmed(e) => log_emit("root_unconfirmed", e.emit(app)),
            AppEvent::LibraryChanged(e) => log_emit("library_changed", e.emit(app)),
            AppEvent::PreparePack(e) => log_emit("prepare_pack", e.emit(app)),
            AppEvent::ScanQueue(e) => log_emit("scan_queue", e.emit(app)),
            AppEvent::ScanProgress(e) => log_emit("scan_progress", e.emit(app)),
            AppEvent::ScanFinished(e) => log_emit("scan_finished", e.emit(app)),
            AppEvent::ModelUpdate(e) => log_emit("model_update", e.emit(app)),
        }
    }

    fn allow_asset_dir(&self, dir: &Path) {
        // The static scope in tauri.conf.json is empty; roots and the extract cache are allowed here at run time.
        // Tauri's forbidden list wins over its allowed list for good, so nothing is ever forbidden again: a removed
        // root stays readable for the rest of the session (the scope is rebuilt from the roots at the next start),
        // which beats a re-added folder being unplayable until a restart.
        if let Err(e) = self.app.asset_protocol_scope().allow_directory(dir, true) {
            tracing::warn!(dir = %dir.display(), error = %e, "cannot allow asset directory");
        }
    }

    fn reveal(&self, path: &Path) -> Result<(), String> {
        self.app
            .opener()
            .reveal_item_in_dir(path)
            .map_err(|e| e.to_string())
    }

    fn open_folder(&self, dir: &Path) -> Result<(), String> {
        self.app
            .opener()
            .open_path(dir.to_string_lossy(), None::<&str>)
            .map_err(|e| e.to_string())
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        self.app
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())
    }

    fn start_drag(&self, path: &Path) -> Result<(), String> {
        let window = self
            .app
            .get_webview_window("main")
            .ok_or_else(|| "the window is gone".to_owned())?;
        let files = vec![path.to_path_buf()];
        let (tx, rx) = std::sync::mpsc::channel();
        // The drag loop belongs to the window's thread; this one waits for it to finish.
        self.app
            .run_on_main_thread(move || {
                let result = drag::start_drag(
                    &window,
                    drag::DragItem::Files(files),
                    drag::Image::Raw(DRAG_ICON.to_vec()),
                    |_, _| {},
                    drag::Options::default(),
                )
                .map_err(|e| e.to_string());
                let _ = tx.send(result);
            })
            .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;

    /// Records everything the core asks of its host.
    #[derive(Default)]
    pub struct TestHost {
        pub events: Mutex<Vec<AppEvent>>,
        pub allowed: Mutex<Vec<PathBuf>>,
        pub revealed: Mutex<Vec<PathBuf>>,
        pub opened: Mutex<Vec<PathBuf>>,
        pub urls: Mutex<Vec<String>>,
        pub dragged: Mutex<Vec<PathBuf>>,
        /// Called with every emitted event (before it is recorded), e.g. to cancel from inside a progress report.
        #[allow(clippy::type_complexity)]
        pub on_event: Mutex<Option<Box<dyn Fn(&AppEvent) + Send + Sync>>>,
    }

    impl TestHost {
        pub fn events(&self) -> Vec<AppEvent> {
            self.events.lock().map(|e| e.clone()).unwrap_or_default()
        }
    }

    impl Host for TestHost {
        fn emit(&self, event: AppEvent) {
            if let Ok(hook) = self.on_event.lock()
                && let Some(hook) = hook.as_ref()
            {
                hook(&event);
            }
            if let Ok(mut e) = self.events.lock() {
                e.push(event);
            }
        }

        fn allow_asset_dir(&self, dir: &Path) {
            if let Ok(mut a) = self.allowed.lock() {
                a.push(dir.to_path_buf());
            }
        }

        fn reveal(&self, path: &Path) -> Result<(), String> {
            if let Ok(mut r) = self.revealed.lock() {
                r.push(path.to_path_buf());
            }
            Ok(())
        }

        fn open_folder(&self, dir: &Path) -> Result<(), String> {
            if let Ok(mut o) = self.opened.lock() {
                o.push(dir.to_path_buf());
            }
            Ok(())
        }

        fn open_url(&self, url: &str) -> Result<(), String> {
            if let Ok(mut u) = self.urls.lock() {
                u.push(url.to_string());
            }
            Ok(())
        }

        fn start_drag(&self, path: &Path) -> Result<(), String> {
            if let Ok(mut d) = self.dragged.lock() {
                d.push(path.to_path_buf());
            }
            Ok(())
        }
    }
}
