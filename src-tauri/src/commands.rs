//! Tauri commands: thin async wrappers. Each runs its [`Core`] method on a blocking thread, so nothing that touches
//! disk, drives, the network or the models ever runs on the UI thread or the async executor.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::core::Core;
use crate::dto::{
    AppError, DeviceInfoDto, EngineStateDto, EnqueuedDto, EvictReportDto, ExtractCacheInfoDto,
    ImportOutcomeDto, LocationOnlineDto, ModelStatusDto, ModelUpdateDto, ModelsOverviewDto,
    MoreLikeThisRequestDto, PackDto, PreparedAudioDto, RootAddDto, RootDto, ScanErrorDto,
    ScanQueueDto, SearchRequestDto, SearchResponseDto, SerialMatchDto, ShortlistEntryDto,
    TrackKindDto, WindowStripDto, path_string,
};
use crate::settings::{DeviceSetting, Settings};

type CoreState<'a> = State<'a, Arc<Core>>;

/// Runs `f` on a blocking thread with the core.
async fn blocking<T, F>(core: &CoreState<'_>, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&Arc<Core>) -> Result<T, AppError> + Send + 'static,
{
    let core = Arc::clone(core.inner());
    tauri::async_runtime::spawn_blocking(move || f(&core))
        .await
        .map_err(|e| AppError::other(format!("the task failed: {e}")))?
}

// ---- models -----------------------------------------------------------------------------------------------------

/// Status of every model, the models folder and whether a Hugging Face token is stored.
#[tauri::command]
pub async fn models_overview(core: CoreState<'_>) -> Result<ModelsOverviewDto, AppError> {
    blocking(&core, |c| c.models_overview()).await
}

/// Status of one model.
#[tauri::command]
pub async fn model_status(
    core: CoreState<'_>,
    model_id: String,
) -> Result<ModelStatusDto, AppError> {
    blocking(&core, move |c| c.model_status(&model_id)).await
}

/// Downloads the missing or corrupt files of a model (the user's consent is the click). Resolves when it is done,
/// cancelled or failed; `model-download-progress` events report progress meanwhile.
#[tauri::command]
pub async fn model_download(
    core: CoreState<'_>,
    model_id: String,
) -> Result<ModelStatusDto, AppError> {
    blocking(&core, move |c| c.model_download(&model_id)).await
}

/// The model update prompt and its progress (VC-21).
#[tauri::command]
pub async fn model_update_state(core: CoreState<'_>) -> Result<ModelUpdateDto, AppError> {
    blocking(&core, |c| c.model_update_state()).await
}

/// "Update" (or resume): downloads the new model (the user's consent is the click), then re-indexes the library in
/// the background while search keeps the current model. Resolves when the download ends; `model-update-changed`
/// events report the rest.
#[tauri::command]
pub async fn model_update_start(core: CoreState<'_>) -> Result<ModelUpdateDto, AppError> {
    blocking(&core, |c| c.model_update_start()).await
}

/// "Later": hides the prompt until the next start.
#[tauri::command]
pub async fn model_update_later(core: CoreState<'_>) -> Result<ModelUpdateDto, AppError> {
    blocking(&core, |c| c.model_update_later()).await
}

/// "Switch now, re-index offline drives later": swaps in the new model once every online folder is done.
#[tauri::command]
pub async fn model_update_switch_now(core: CoreState<'_>) -> Result<ModelUpdateDto, AppError> {
    blocking(&core, |c| c.model_update_switch_now()).await
}

/// Cancels the running download, verification or import of a model; a partial download resumes next time.
#[tauri::command]
pub async fn model_cancel(core: CoreState<'_>, model_id: String) -> Result<(), AppError> {
    blocking(&core, move |c| {
        c.model_cancel(&model_id);
        Ok(())
    })
    .await
}

/// Re-hashes the model's files (`full`) or only the ones not hashed yet.
#[tauri::command]
pub async fn model_verify(
    core: CoreState<'_>,
    model_id: String,
    full: bool,
) -> Result<ModelStatusDto, AppError> {
    blocking(&core, move |c| c.model_verify(&model_id, full)).await
}

/// Imports model files (or folders holding them) the user already has: the offline fallback.
#[tauri::command]
pub async fn model_import(
    core: CoreState<'_>,
    model_id: String,
    paths: Vec<String>,
) -> Result<ImportOutcomeDto, AppError> {
    blocking(&core, move |c| c.model_import(&model_id, &paths)).await
}

/// Stores the Hugging Face token in Windows Credential Manager.
#[tauri::command]
pub async fn token_set(core: CoreState<'_>, token: String) -> Result<(), AppError> {
    blocking(&core, move |c| c.token_set(&token)).await
}

/// Removes the stored token.
#[tauri::command]
pub async fn token_clear(core: CoreState<'_>) -> Result<(), AppError> {
    blocking(&core, |c| c.token_clear()).await
}

// ---- engine, device, settings -----------------------------------------------------------------------------------

/// Where the search engine is (no model / loading / ready / failed) and its device.
#[tauri::command]
pub async fn engine_state(core: CoreState<'_>) -> Result<EngineStateDto, AppError> {
    blocking(&core, |c| Ok(c.engine_state())).await
}

/// The device override and the device actually running.
#[tauri::command]
pub async fn device_get(core: CoreState<'_>) -> Result<DeviceInfoDto, AppError> {
    blocking(&core, |c| Ok(c.device_info())).await
}

/// Changes the device override; the text encoder reloads in the background (`engine-state-changed`).
#[tauri::command]
pub async fn device_set(
    core: CoreState<'_>,
    device: DeviceSetting,
) -> Result<DeviceInfoDto, AppError> {
    blocking(&core, move |c| c.device_set(device)).await
}

/// The settings.
#[tauri::command]
pub async fn settings_get(core: CoreState<'_>) -> Result<Settings, AppError> {
    blocking(&core, |c| Ok(c.settings())).await
}

/// Saves the settings and returns them as stored.
#[tauri::command]
pub async fn settings_set(core: CoreState<'_>, settings: Settings) -> Result<Settings, AppError> {
    blocking(&core, move |c| c.settings_set(settings)).await
}

/// Opens a model's Hugging Face page in the browser (the Setup screen's "Open model page").
#[tauri::command]
pub async fn open_model_page(core: CoreState<'_>, model_id: String) -> Result<(), AppError> {
    blocking(&core, move |c| c.open_model_page(&model_id)).await
}

/// Opens the models folder in Explorer.
#[tauri::command]
pub async fn open_models_folder(core: CoreState<'_>) -> Result<(), AppError> {
    blocking(&core, |c| c.open_models_folder()).await
}

/// Opens the logs folder in Explorer.
#[tauri::command]
pub async fn open_logs_folder(core: CoreState<'_>) -> Result<(), AppError> {
    blocking(&core, |c| c.open_logs_folder()).await
}

/// Opens the third-party notices installed next to the executable (Settings → About).
#[tauri::command]
pub async fn open_notices(app: AppHandle) -> Result<(), AppError> {
    let notices = crate::notices::notices_path().map_err(AppError::other)?;
    tauri_plugin_opener::OpenerExt::opener(&app)
        .open_path(notices.to_string_lossy(), None::<&str>)
        .map_err(|e| AppError::other(format!("cannot open the notices: {e}")))
}

// ---- library ----------------------------------------------------------------------------------------------------

/// Every root with its state, drive label and track count.
#[tauri::command]
pub async fn roots_list(core: CoreState<'_>) -> Result<Vec<RootDto>, AppError> {
    blocking(&core, |c| c.roots_list()).await
}

/// Adds a folder as a root. Returns a rebind proposal instead when its drive looks like a stored one.
#[tauri::command]
pub async fn root_add(
    core: CoreState<'_>,
    path: String,
    serial_match: Option<SerialMatchDto>,
) -> Result<RootAddDto, AppError> {
    blocking(&core, move |c| {
        c.root_add(&path, serial_match.unwrap_or_default())
    })
    .await
}

/// "Yes, it is the same disk": moves the stored volume to the connected drive; adds `then_add` right after.
#[tauri::command]
pub async fn rebind_confirm(
    core: CoreState<'_>,
    volume_id: i64,
    key: String,
    then_add: Option<String>,
) -> Result<Option<RootAddDto>, AppError> {
    blocking(&core, move |c| {
        c.rebind_confirm(volume_id, &key, then_add.as_deref())
    })
    .await
}

/// Removes a root and the tracks only it held.
#[tauri::command]
pub async fn root_remove(core: CoreState<'_>, root_id: i64) -> Result<(), AppError> {
    blocking(&core, move |c| c.root_remove(root_id)).await
}

/// "Yes, that folder is gone": removes a root whose folder vanished from a connected drive.
#[tauri::command]
pub async fn root_confirm_missing(core: CoreState<'_>, root_id: i64) -> Result<(), AppError> {
    blocking(&core, move |c| c.root_confirm_missing(root_id)).await
}

/// Every pack with its kind and size.
#[tauri::command]
pub async fn packs_list(core: CoreState<'_>) -> Result<Vec<PackDto>, AppError> {
    blocking(&core, |c| c.packs_list()).await
}

/// Forces a pack to Music or SFX (`None` clears the override).
#[tauri::command]
pub async fn pack_kind_override(
    core: CoreState<'_>,
    pack: String,
    kind: Option<TrackKindDto>,
) -> Result<(), AppError> {
    blocking(&core, move |c| c.pack_kind_override(&pack, kind)).await
}

/// The per-file scan errors recorded for a root.
#[tauri::command]
pub async fn scan_errors_list(
    core: CoreState<'_>,
    root_id: i64,
) -> Result<Vec<ScanErrorDto>, AppError> {
    blocking(&core, move |c| c.scan_errors_list(root_id)).await
}

/// Queues a scan of one root (the Re-scan button). Needs the search model: `no_model` otherwise.
#[tauri::command]
pub async fn scan_root(core: CoreState<'_>, root_id: i64) -> Result<EnqueuedDto, AppError> {
    blocking(&core, move |c| c.scan_root(root_id)).await
}

/// Queues a scan of every root whose drive is connected. Returns how many were queued.
#[tauri::command]
pub async fn scan_all(core: CoreState<'_>) -> Result<u32, AppError> {
    blocking(&core, |c| c.scan_all()).await
}

/// Cancels the scan of a root: removed from the queue, or the running scan stops after the file in flight (what it
/// saved stays). Returns whether anything was cancelled.
#[tauri::command]
pub async fn scan_cancel(core: CoreState<'_>, root_id: i64) -> Result<bool, AppError> {
    blocking(&core, move |c| c.scan_cancel(root_id)).await
}

/// Empties the queue and cancels the running scan.
#[tauri::command]
pub async fn scan_cancel_all(core: CoreState<'_>) -> Result<(), AppError> {
    blocking(&core, |c| c.scan_cancel_all()).await
}

/// The queue as it is now (after a UI reload; later changes arrive as `scan-queue` events).
#[tauri::command]
pub async fn scan_queue(core: CoreState<'_>) -> Result<ScanQueueDto, AppError> {
    blocking(&core, |c| c.scan_queue()).await
}

/// "Keep it": the user decided to keep a root whose folder is gone (nothing is deleted).
#[tauri::command]
pub async fn root_keep_missing(core: CoreState<'_>, root_id: i64) -> Result<(), AppError> {
    blocking(&core, move |c| c.root_keep_missing(root_id)).await
}

/// Adds a row to the shortlist.
#[tauri::command]
pub async fn star(core: CoreState<'_>, group_id: i64) -> Result<(), AppError> {
    blocking(&core, move |c| c.star(group_id)).await
}

/// Removes a row from the shortlist.
#[tauri::command]
pub async fn unstar(core: CoreState<'_>, group_id: i64) -> Result<(), AppError> {
    blocking(&core, move |c| c.unstar(group_id)).await
}

/// The shortlist, most recently starred first.
#[tauri::command]
pub async fn shortlist_list(core: CoreState<'_>) -> Result<Vec<ShortlistEntryDto>, AppError> {
    blocking(&core, |c| c.shortlist_list()).await
}

// ---- search -----------------------------------------------------------------------------------------------------

/// Vibe search with an optional tag-text filter and filters. A newer search supersedes an older one still waiting
/// (`superseded` error: ignore it).
#[tauri::command]
pub async fn search(
    core: CoreState<'_>,
    request: SearchRequestDto,
) -> Result<SearchResponseDto, AppError> {
    blocking(&core, move |c| c.search(&request)).await
}

/// More like this: search by a row's own embedding.
#[tauri::command]
pub async fn more_like_this(
    core: CoreState<'_>,
    request: MoreLikeThisRequestDto,
) -> Result<SearchResponseDto, AppError> {
    blocking(&core, move |c| c.more_like_this(&request)).await
}

/// The splice strip of the playing track: the match of every stored window against the query of `search_id`, whether
/// they are the Main's (`main_audio_id` = the row's own audio, for a version), and the best window's start. `null` =
/// no strip (a plain scrubber).
#[tauri::command]
pub async fn window_scores(
    core: CoreState<'_>,
    search_id: u32,
    audio_id: i64,
    main_audio_id: Option<i64>,
) -> Result<Option<WindowStripDto>, AppError> {
    blocking(&core, move |c| {
        c.window_scores(search_id, audio_id, main_audio_id)
    })
    .await
}

// ---- playback ---------------------------------------------------------------------------------------------------

/// A real file path for the track (the loose file, or an extract-cache copy for a zip entry), ready for
/// `convertFileSrc`, drag-out or reveal. For a nested pack the first call reports `prepare-pack-progress` events
/// tagged with `request_id`.
#[tauri::command]
pub async fn prepare_audio(
    core: CoreState<'_>,
    request_id: String,
    audio_id: i64,
) -> Result<PreparedAudioDto, AppError> {
    blocking(&core, move |c| c.prepare_audio(&request_id, audio_id)).await
}

/// Stops the `prepare_audio` call with this `request_id` while it is still copying a nested pack (it then fails with
/// `cancelled`; partial files are removed). Does nothing for an unknown or finished request.
#[tauri::command]
pub async fn cancel_prepare(core: CoreState<'_>, request_id: String) -> Result<(), AppError> {
    blocking(&core, move |c| {
        c.cancel_prepare(&request_id);
        Ok(())
    })
    .await
}

/// Gets the track ready for a native drag (a stable copy for a zip entry). Call it when the pointer goes down on a
/// drag handle; `start_drag_out` then starts the drag.
#[tauri::command]
pub async fn drag_out_prepare(
    core: CoreState<'_>,
    request_id: String,
    audio_id: i64,
) -> Result<(), AppError> {
    blocking(&core, move |c| c.drag_out_prepare(&request_id, audio_id)).await
}

/// Starts the native file drag of the track `drag_out_prepare` made ready. Returns when the drag ends.
#[tauri::command]
pub async fn start_drag_out(core: CoreState<'_>, audio_id: i64) -> Result<(), AppError> {
    blocking(&core, move |c| c.start_drag_out(audio_id)).await
}

/// Opens Explorer with the track selected.
#[tauri::command]
pub async fn reveal_audio(
    core: CoreState<'_>,
    request_id: String,
    audio_id: i64,
) -> Result<(), AppError> {
    blocking(&core, move |c| c.reveal_audio(&request_id, audio_id)).await
}

/// "Extract to...": a permanent copy of the track in `dest_dir` (outside the library). Returns the new file's path.
#[tauri::command]
pub async fn extract_audio_to(
    core: CoreState<'_>,
    request_id: String,
    audio_id: i64,
    dest_dir: String,
) -> Result<String, AppError> {
    blocking(&core, move |c| {
        c.extract_audio_to(&request_id, audio_id, &dest_dir)
    })
    .await
}

/// Whether the track can be played now, checked against the drives right now.
#[tauri::command]
pub async fn check_location_online(
    core: CoreState<'_>,
    audio_id: i64,
) -> Result<LocationOnlineDto, AppError> {
    blocking(&core, move |c| c.check_location_online(audio_id)).await
}

/// Size and limit of the extract cache.
#[tauri::command]
pub async fn extract_cache_info(core: CoreState<'_>) -> Result<ExtractCacheInfoDto, AppError> {
    blocking(&core, |c| c.extract_cache_info()).await
}

/// Empties the extract cache.
#[tauri::command]
pub async fn extract_cache_clear(core: CoreState<'_>) -> Result<EvictReportDto, AppError> {
    blocking(&core, |c| c.extract_cache_clear()).await
}

// ---- native dialogs (so the webview needs no dialog permission) -------------------------------------------------

/// Native folder picker (add folder, extract to...). `None` when cancelled.
#[tauri::command]
pub async fn pick_folder(
    app: AppHandle,
    title: Option<String>,
) -> Result<Option<String>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(title) = title {
            dialog = dialog.set_title(title);
        }
        dialog
            .blocking_pick_folder()
            .map(|p| p.into_path().map(|p| path_string(&p)))
            .transpose()
            .map_err(|e| AppError::other(e.to_string()))
    })
    .await
    .map_err(|e| AppError::other(format!("the task failed: {e}")))?
}

/// Native multi-file picker (model import). `None` when cancelled.
#[tauri::command]
pub async fn pick_files(
    app: AppHandle,
    title: Option<String>,
) -> Result<Option<Vec<String>>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file();
        if let Some(title) = title {
            dialog = dialog.set_title(title);
        }
        dialog
            .blocking_pick_files()
            .map(|files| {
                files
                    .into_iter()
                    .map(|f| f.into_path().map(|p: PathBuf| path_string(&p)))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(|e| AppError::other(e.to_string()))
    })
    .await
    .map_err(|e| AppError::other(format!("the task failed: {e}")))?
}
