//! Serializable, typed (specta) mirrors of the engine types the UI sees, plus the command error.
//!
//! vc-core stays free of Tauri and specta, so its types are mapped here. Ids are plain numbers (SQLite row ids stay
//! far below 2^53), byte counts are numbers too (`bindings.ts` is exported with bigint-to-number casting).

use std::path::Path;

use serde::{Deserialize, Serialize};
use specta::Type;
use vc_core::archive::ArchiveError;
use vc_core::model::{ActiveDevice, Device, ModelError};
use vc_core::models::{
    FileRole, FileState, FileStatus, ImportRejection, ImportReport, ModelStatus, ModelsError,
    Phase, Progress,
};
use vc_core::search::{
    KindFilter, MatchScale, ResultRow, RowMember, SearchError, SearchResults, WindowScore,
};
use vc_core::store::{GroupType, StoreError, TrackKind};
use vc_core::volumes::{PendingRebind, VolumeError};

use crate::settings::DeviceSetting;

pub(crate) fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---- errors -----------------------------------------------------------------------------------------------------

/// Why a command failed. `kind` tells the UI what to show; `message` is always safe to display (it never contains the
/// Hugging Face token or a URL query string).
#[derive(Debug, Clone, PartialEq, Serialize, Type, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AppError {
    /// Anything without a dedicated kind.
    #[error("{message}")]
    Other {
        /// What went wrong.
        message: String,
    },
    /// The caller passed something unusable.
    #[error("{message}")]
    InvalidArgument {
        /// What is wrong.
        message: String,
    },
    /// The model is not installed (search and scan are disabled until it is).
    #[error("the search model is not installed")]
    NoModel,
    /// The text encoder or the search index is still loading.
    #[error("the search index is still loading")]
    EngineLoading,
    /// Loading the text encoder or the index failed.
    #[error("the search engine could not start: {message}")]
    EngineFailed {
        /// The failure.
        message: String,
    },
    /// The query text is empty.
    #[error("type something to search for")]
    EmptyQuery,
    /// A newer search replaced this one before it finished.
    #[error("search superseded by a newer one")]
    Superseded,
    /// The search results this request refers to are no longer kept.
    #[error("those search results are no longer available")]
    StaleSearch,
    /// A row, root or audio does not exist.
    #[error("{what} not found")]
    NotFound {
        /// What was looked up.
        what: String,
    },
    /// Every location of the audio is on a drive that is not connected.
    #[error("Connect {volume_label} to play")]
    Offline {
        /// The drive to connect.
        volume_label: String,
    },
    /// The drive is there but the file or zip is not (moved or deleted since the last scan).
    #[error("file not found: {path}")]
    FileMissing {
        /// Where it was expected.
        path: String,
    },
    /// Adding a folder inside an existing root.
    #[error("already covered by {existing}")]
    Covered {
        /// Display path of the covering root.
        existing: String,
    },
    /// "Extract to..." into a library folder (the library is never written to).
    #[error("{path} is inside a library folder; choose a folder outside your library")]
    DestinationInLibrary {
        /// The refused destination.
        path: String,
    },
    /// The operation was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// Another operation on the same model is running.
    #[error("another operation on this model is already running")]
    Busy,
    /// Hugging Face answered 401/403: the model needs accepted terms or a token.
    #[error("{model_id} requires accepting its terms on Hugging Face")]
    NeedsTermsOrToken {
        /// The model.
        model_id: String,
        /// The page where the terms are accepted.
        model_page_url: String,
        /// Whether a token was sent (and rejected) as opposed to none being configured.
        token_sent: bool,
    },
}

impl AppError {
    /// A generic error.
    pub fn other(message: impl Into<String>) -> Self {
        Self::Other {
            message: message.into(),
        }
    }

    /// A bad argument.
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidArgument {
            message: message.into(),
        }
    }

    /// Something that does not exist.
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound { what: what.into() }
    }
}

impl From<ModelsError> for AppError {
    fn from(e: ModelsError) -> Self {
        match e {
            ModelsError::Cancelled => Self::Cancelled,
            ModelsError::Busy { .. } => Self::Busy,
            ModelsError::NeedsTermsOrToken {
                model_id,
                model_page_url,
                token_sent,
            } => Self::NeedsTermsOrToken {
                model_id,
                model_page_url,
                token_sent,
            },
            ModelsError::UnknownModel(id) => Self::NotFound {
                what: format!("model {id}"),
            },
            other => Self::other(other.to_string()),
        }
    }
}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::RootCovered { existing } => Self::Covered { existing },
            StoreError::NotFound(what) => Self::not_found(what),
            other => Self::other(other.to_string()),
        }
    }
}

impl From<VolumeError> for AppError {
    fn from(e: VolumeError) -> Self {
        match e {
            VolumeError::Covered { existing } => Self::Covered { existing },
            VolumeError::Store(inner) => inner.into(),
            other => Self::other(other.to_string()),
        }
    }
}

impl From<SearchError> for AppError {
    fn from(e: SearchError) -> Self {
        match e {
            SearchError::EmptyQuery => Self::EmptyQuery,
            SearchError::UnknownGroup(_) => Self::not_found("group"),
            SearchError::NoVectors(_) => Self::invalid("this track has no searchable audio yet"),
            SearchError::Store(inner) => inner.into(),
            other => Self::other(other.to_string()),
        }
    }
}

impl From<ModelError> for AppError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::Missing(_) => Self::NoModel,
            ModelError::TextTooLong { .. } => Self::invalid(e.to_string()),
            other => Self::other(other.to_string()),
        }
    }
}

impl From<ArchiveError> for AppError {
    fn from(e: ArchiveError) -> Self {
        Self::other(e.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::other(e.to_string())
    }
}

// ---- models -----------------------------------------------------------------------------------------------------

/// State of one model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FileStateDto {
    /// Not on disk.
    Missing,
    /// Being downloaded.
    Downloading,
    /// Being hashed (or on disk and waiting to be).
    Verifying,
    /// On disk and verified.
    Ready,
    /// On disk but wrong; downloading again replaces it.
    Corrupt,
}

impl From<FileState> for FileStateDto {
    fn from(s: FileState) -> Self {
        match s {
            FileState::Missing => Self::Missing,
            FileState::Downloading => Self::Downloading,
            FileState::Verifying => Self::Verifying,
            FileState::Ready => Self::Ready,
            FileState::Corrupt => Self::Corrupt,
        }
    }
}

/// What a model file is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum FileRoleDto {
    /// The audio encoder.
    AudioEncoder,
    /// The text encoder.
    TextEncoder,
    /// `tokenizer.json`.
    Tokenizer,
    /// `preprocessor_config.json`.
    PreprocessorConfig,
}

impl From<FileRole> for FileRoleDto {
    fn from(r: FileRole) -> Self {
        match r {
            FileRole::AudioEncoder => Self::AudioEncoder,
            FileRole::TextEncoder => Self::TextEncoder,
            FileRole::Tokenizer => Self::Tokenizer,
            FileRole::PreprocessorConfig => Self::PreprocessorConfig,
        }
    }
}

/// One model file as the Setup screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct FileStatusDto {
    /// What the file is for.
    pub role: FileRoleDto,
    /// Path inside the model folder.
    pub path: String,
    /// Pinned size in bytes.
    pub size: u64,
    /// Current state.
    pub state: FileStateDto,
    /// Bytes of an interrupted download that resume.
    pub partial_bytes: u64,
}

impl From<FileStatus> for FileStatusDto {
    fn from(f: FileStatus) -> Self {
        Self {
            role: f.role.into(),
            path: f.path,
            size: f.size,
            state: f.state.into(),
            partial_bytes: f.partial_bytes,
        }
    }
}

/// Status of one model (PLAN section 3: `Missing | Downloading | Verifying | Ready | Corrupt`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ModelStatusDto {
    /// Manifest id.
    pub id: String,
    /// Name to show.
    pub display_name: String,
    /// Pinned revision.
    pub revision: String,
    /// Total size of all files in bytes.
    pub total_size: u64,
    /// Bytes still to download (partial downloads count as fetched).
    pub bytes_to_download: u64,
    /// Worst state across the files.
    pub state: FileStateDto,
    /// The files.
    pub files: Vec<FileStatusDto>,
}

impl From<ModelStatus> for ModelStatusDto {
    fn from(s: ModelStatus) -> Self {
        Self {
            id: s.id,
            display_name: s.display_name,
            revision: s.revision,
            total_size: s.total_size,
            bytes_to_download: s.bytes_to_download,
            state: s.state.into(),
            files: s.files.into_iter().map(Into::into).collect(),
        }
    }
}

/// Everything the Setup screen and the Models panel need in one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ModelsOverviewDto {
    /// The model the app searches with.
    pub default_model_id: String,
    /// Where model files live (shown in Settings).
    pub models_dir: String,
    /// Whether a Hugging Face token is stored (the token itself is never returned).
    pub token_set: bool,
    /// Status of every model in the manifest.
    pub models: Vec<ModelStatusDto>,
}

/// What a progress report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PhaseDto {
    /// Bytes arriving.
    Downloading,
    /// Hashing a file.
    Verifying,
    /// Copying an imported file.
    Importing,
}

impl From<Phase> for PhaseDto {
    fn from(p: Phase) -> Self {
        match p {
            Phase::Downloading => Self::Downloading,
            Phase::Verifying => Self::Verifying,
            Phase::Importing => Self::Importing,
        }
    }
}

/// Progress of a model operation (per file and overall).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ModelProgressDto {
    /// The model.
    pub model_id: String,
    /// The file (manifest path).
    pub path: String,
    /// What is happening to it.
    pub phase: PhaseDto,
    /// Bytes of this file done.
    pub file_done: u64,
    /// Size of this file.
    pub file_total: u64,
    /// Bytes done across the operation.
    pub overall_done: u64,
    /// Bytes the operation covers.
    pub overall_total: u64,
}

impl From<&Progress> for ModelProgressDto {
    fn from(p: &Progress) -> Self {
        Self {
            model_id: p.model_id.clone(),
            path: p.path.clone(),
            phase: p.phase.into(),
            file_done: p.file_done,
            file_total: p.file_total,
            overall_done: p.overall_done,
            overall_total: p.overall_total,
        }
    }
}

/// A file that was offered for import but refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ImportRejectionDto {
    /// The manifest file it was supposed to be.
    pub file: String,
    /// Where it was found.
    pub source: String,
    /// Why it was refused.
    pub reason: String,
}

impl From<ImportRejection> for ImportRejectionDto {
    fn from(r: ImportRejection) -> Self {
        Self {
            file: r.file,
            source: path_string(&r.source),
            reason: r.reason,
        }
    }
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ImportOutcomeDto {
    /// Files copied in and verified.
    pub imported: Vec<String>,
    /// Files that were already ready.
    pub already_ready: Vec<String>,
    /// Candidates that failed the size or hash check.
    pub rejected: Vec<ImportRejectionDto>,
    /// Files for which nothing usable was found.
    pub not_found: Vec<String>,
    /// The model's status afterwards.
    pub status: ModelStatusDto,
}

impl ImportOutcomeDto {
    pub(crate) fn new(report: ImportReport, status: ModelStatus) -> Self {
        Self {
            imported: report.imported,
            already_ready: report.already_ready,
            rejected: report.rejected.into_iter().map(Into::into).collect(),
            not_found: report.not_found,
            status: status.into(),
        }
    }
}

// ---- device and engine ------------------------------------------------------------------------------------------

/// The execution provider a model session runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKindDto {
    /// DirectML (GPU).
    DirectMl,
    /// CPU.
    Cpu,
}

/// The active device and why it is not the preferred one, if so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ActiveDeviceDto {
    /// Where inference runs.
    pub device: DeviceKindDto,
    /// Text to show ("DirectML (GPU)", "CPU").
    pub label: String,
    /// Set when Auto fell back to the CPU: the DirectML error.
    pub fallback_reason: Option<String>,
}

impl From<&ActiveDevice> for ActiveDeviceDto {
    fn from(d: &ActiveDevice) -> Self {
        Self {
            device: match d.device {
                Device::DirectMl => DeviceKindDto::DirectMl,
                Device::Cpu => DeviceKindDto::Cpu,
            },
            label: d.device.to_string(),
            fallback_reason: d.fallback_reason.clone(),
        }
    }
}

/// The device setting plus what is actually running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct DeviceInfoDto {
    /// The user's override.
    pub preference: DeviceSetting,
    /// The device of the loaded text encoder (`None` until a model is loaded).
    pub active: Option<ActiveDeviceDto>,
    /// Hardware ONNX Runtime sees, for the Models panel.
    pub available: Vec<String>,
}

/// Where the search engine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum EnginePhase {
    /// The model is not installed (or not verified yet): search is disabled.
    NoModel,
    /// Loading the text encoder and the vector index.
    Loading,
    /// Search works.
    Ready,
    /// Loading failed (see `message`).
    Failed,
}

/// What is loading while the phase is `Loading`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum EngineStage {
    /// Checking the model files.
    Verifying,
    /// Opening the text encoder.
    TextEncoder,
    /// Reading the vectors into memory (2-4 s for a big library).
    Index,
}

/// State of the search engine: the UI shows "index loading" from this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct EngineStateDto {
    /// Overall phase.
    pub phase: EnginePhase,
    /// What is loading, while `phase` is `loading`.
    pub stage: Option<EngineStage>,
    /// Failure text, while `phase` is `failed`.
    pub message: Option<String>,
    /// The model the engine runs.
    pub model_id: String,
    /// The text encoder's device, once loaded.
    pub device: Option<ActiveDeviceDto>,
    /// Audio files with vectors in the index.
    pub indexed_audio: u32,
    /// Window vectors in the index.
    pub indexed_windows: u32,
}

// ---- roots ------------------------------------------------------------------------------------------------------

/// A drive that looks like a stored one (same serial and label, other id): ask the user if it is the same disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct RebindProposalDto {
    /// The stored volume.
    pub volume_id: i64,
    /// Key of the mounted look-alike (pass it to `rebind_confirm`).
    pub key: String,
    /// The disk's serial number.
    pub serial: Option<String>,
    /// The disk's label.
    pub label: String,
    /// Where it is mounted now.
    pub base_path: String,
}

impl From<&PendingRebind> for RebindProposalDto {
    fn from(p: &PendingRebind) -> Self {
        Self {
            volume_id: p.volume_id.0,
            key: p.key.clone(),
            serial: p.serial.clone(),
            label: p.label.clone(),
            base_path: path_string(&p.base_path),
        }
    }
}

/// What a root looks like right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RootStateDto {
    /// Connected and readable.
    Online,
    /// The drive is not connected; its tracks stay in the library.
    Offline,
    /// The drive is connected but the folder is gone: ask whether to remove the root.
    Missing,
    /// The drive is connected but the folder cannot be read.
    Unreadable,
    /// Readable on a look-alike drive that the user has not confirmed (see `rebind`).
    Unconfirmed,
}

/// A library root with its current state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct RootDto {
    /// Root id.
    pub id: i64,
    /// Volume id.
    pub volume_id: i64,
    /// Name to show for the drive ("Connect {volume_label} to play").
    pub volume_label: String,
    /// Path as it was when the root was added.
    pub display_path: String,
    /// Where the folder is now (drive letters change); `None` when it cannot be reached.
    pub current_path: Option<String>,
    /// Current state.
    pub state: RootStateDto,
    /// Error text for `unreadable`.
    pub error: Option<String>,
    /// The drive to confirm, for `unconfirmed`.
    pub rebind: Option<RebindProposalDto>,
    /// When a scan of the root last completed (unix seconds).
    pub last_scanned_at: Option<i64>,
    /// Files and archive entries recorded under the root.
    pub track_count: u32,
}

/// What to do when the folder is on a drive that looks like a stored one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SerialMatchDto {
    /// Return a rebind proposal and change nothing.
    #[default]
    Propose,
    /// The user said it is a different disk: register it as a new one.
    NewVolume,
}

/// Outcome of adding a root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RootAddDto {
    /// A new root. Roots below it were merged into it; their tracks and vectors are kept.
    Added {
        /// The new root.
        root_id: i64,
        /// Roots that were merged.
        absorbed: Vec<i64>,
        /// Its current path.
        path: String,
    },
    /// The same folder is already a root.
    AlreadyAdded {
        /// The existing root.
        root_id: i64,
        /// Its current path.
        path: String,
    },
    /// The folder is on a drive that may be a stored one: ask "Is {label} at {base_path} the same disk as before?".
    /// Yes: `rebind_confirm` (with this path to add it right away). No: add again with `new_volume`.
    RebindProposed {
        /// The drive.
        rebind: RebindProposalDto,
        /// The folder that was to be added.
        path: String,
    },
}

// ---- search -----------------------------------------------------------------------------------------------------

/// Music or SFX.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TrackKindDto {
    /// Music.
    Music,
    /// Sound effects and voice-over.
    Sfx,
}

impl From<TrackKind> for TrackKindDto {
    fn from(k: TrackKind) -> Self {
        match k {
            TrackKind::Music => Self::Music,
            TrackKind::Sfx => Self::Sfx,
        }
    }
}

impl From<TrackKindDto> for TrackKind {
    fn from(k: TrackKindDto) -> Self {
        match k {
            TrackKindDto::Music => Self::Music,
            TrackKindDto::Sfx => Self::Sfx,
        }
    }
}

/// The All / Music / SFX toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum KindFilterDto {
    /// Everything.
    #[default]
    All,
    /// Music only.
    Music,
    /// SFX only.
    Sfx,
}

impl From<KindFilterDto> for KindFilter {
    fn from(k: KindFilterDto) -> Self {
        match k {
            KindFilterDto::All => Self::All,
            KindFilterDto::Music => Self::Music,
            KindFilterDto::Sfx => Self::Sfx,
        }
    }
}

/// How a row is presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum GroupTypeDto {
    /// A song with versions.
    Song,
    /// Takes of one sound.
    Takes,
    /// A file on its own.
    Single,
}

impl From<GroupType> for GroupTypeDto {
    fn from(t: GroupType) -> Self {
        match t {
            GroupType::Song => Self::Song,
            GroupType::Takes => Self::Takes,
            GroupType::Single => Self::Single,
        }
    }
}

/// Result filters.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct FiltersDto {
    /// Shortest duration in seconds.
    pub min_duration_sec: Option<f64>,
    /// Longest duration in seconds.
    pub max_duration_sec: Option<f64>,
    /// Only these roots ("folder" filter).
    pub root_ids: Option<Vec<i64>>,
    /// Only these packs.
    pub packs: Option<Vec<String>>,
    /// All / Music / SFX.
    pub kind: KindFilterDto,
    /// Only tracks on a connected drive.
    pub online_only: bool,
}

/// A vibe search ("rainy day in a graveyard") with an optional tag-text filter.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct SearchRequestDto {
    /// The vibe query. Required: tag text alone cannot rank.
    pub query: String,
    /// Keep only tracks whose title / artist / album / name contain every word (a filter, not a score).
    pub tag_text: Option<String>,
    /// Filters.
    pub filters: FiltersDto,
    /// How many rows to return (default 100).
    pub top_k: Option<u32>,
}

/// More like this: search by a track's own embedding.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct MoreLikeThisRequestDto {
    /// The row to start from.
    pub group_id: i64,
    /// A specific member (e.g. the take being shown); the row's representative when `None`.
    pub audio_id: Option<i64>,
    /// Keep only tracks whose title / artist / album / name contain every word.
    pub tag_text: Option<String>,
    /// Filters.
    pub filters: FiltersDto,
    /// How many rows to return (default 100).
    pub top_k: Option<u32>,
}

/// Min-max range of the raw cosines of a result set (Vibe Match % is relative to it).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub struct MatchScaleDto {
    /// Lowest cosine.
    pub min: f32,
    /// Highest cosine.
    pub max: f32,
}

impl From<MatchScale> for MatchScaleDto {
    fn from(s: MatchScale) -> Self {
        Self {
            min: s.min,
            max: s.max,
        }
    }
}

/// One member of a row (a song's Main and versions, or a take group's takes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct RowMemberDto {
    /// The audio.
    pub audio_id: i64,
    /// Main, Intensity 2, Cut 30, A, 01, ...
    pub label: String,
    /// Duration in seconds.
    pub duration_sec: Option<f64>,
    /// Whether it is searched (versions are not).
    pub embedded: bool,
    /// On a connected drive.
    pub online: bool,
    /// The member the row ranked by.
    pub is_best: bool,
    /// Its raw cosine for this query.
    pub cosine: Option<f32>,
}

impl From<RowMember> for RowMemberDto {
    fn from(m: RowMember) -> Self {
        Self {
            audio_id: m.audio_id.0,
            label: m.label,
            duration_sec: m.duration_sec,
            embedded: m.embedded,
            online: m.online,
            is_best: m.is_best,
            cosine: m.cosine,
        }
    }
}

/// One result row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ResultRowDto {
    /// 1-based rank.
    pub rank: u32,
    /// The song / take group / single.
    pub group_id: i64,
    /// Which of the three.
    pub group_type: GroupTypeDto,
    /// Song or sound name.
    pub name: String,
    /// Vendor pack.
    pub pack: String,
    /// Music or SFX.
    pub kind: TrackKindDto,
    /// The audio the row plays first (pass it to `prepare_audio`).
    pub audio_id: i64,
    /// Its label.
    pub label: String,
    /// Its duration in seconds.
    pub duration_sec: Option<f64>,
    /// Tag title.
    pub title: Option<String>,
    /// Tag artist.
    pub artist: Option<String>,
    /// Tag album.
    pub album: Option<String>,
    /// Tagged BPM.
    pub bpm: Option<f64>,
    /// Raw cosine (tooltip).
    pub cosine: f32,
    /// Vibe Match, 0..=100, relative to this result set.
    pub match_percent: f32,
    /// Where the best window starts (seek here).
    pub best_start_sec: f32,
    /// On a connected drive (otherwise greyed out).
    pub online: bool,
    /// In the shortlist.
    pub starred: bool,
    /// All members, in order (`members.len() - 1` = "+N versions").
    pub members: Vec<RowMemberDto>,
}

impl ResultRowDto {
    pub(crate) fn new(row: ResultRow, starred: bool) -> Self {
        Self {
            rank: u32::try_from(row.rank).unwrap_or(u32::MAX),
            group_id: row.group_id.0,
            group_type: row.group_type.into(),
            name: row.name,
            pack: row.pack,
            kind: row.kind.into(),
            audio_id: row.audio_id.0,
            label: row.label,
            duration_sec: row.duration_sec,
            title: row.title,
            artist: row.artist,
            album: row.album,
            bpm: row.bpm,
            cosine: row.cosine,
            match_percent: row.match_percent,
            best_start_sec: row.best_start_sec,
            online: row.online,
            starred,
            members: row.members.into_iter().map(Into::into).collect(),
        }
    }
}

/// The rows of one search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct SearchResponseDto {
    /// Identifies this result set for `window_scores` (the backend keeps the query and scale of the latest few).
    pub search_id: u32,
    /// Ranked rows, best first.
    pub rows: Vec<ResultRowDto>,
    /// The scale behind the match percentages.
    pub scale: Option<MatchScaleDto>,
}

impl SearchResponseDto {
    pub(crate) fn new(
        search_id: u32,
        results: SearchResults,
        starred: &dyn Fn(i64) -> bool,
    ) -> Self {
        Self {
            search_id,
            scale: results.scale.map(Into::into),
            rows: results
                .rows
                .into_iter()
                .map(|r| {
                    let starred = starred(r.group_id.0);
                    ResultRowDto::new(r, starred)
                })
                .collect(),
        }
    }
}

/// Match of one stored window of the playing track (the splice strip).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub struct WindowScoreDto {
    /// Window start in seconds.
    pub start_sec: f32,
    /// Window length in seconds.
    pub len_sec: f32,
    /// Match in 0..=1 on the result set's scale.
    pub s: f32,
    /// Raw cosine.
    pub cosine: f32,
}

impl From<WindowScore> for WindowScoreDto {
    fn from(w: WindowScore) -> Self {
        Self {
            start_sec: w.start_sec,
            len_sec: w.len_sec,
            s: w.s,
            cosine: w.cosine,
        }
    }
}

// ---- library ----------------------------------------------------------------------------------------------------

/// A starred row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ShortlistEntryDto {
    /// The song / take group / single.
    pub group_id: i64,
    /// Which of the three.
    pub group_type: GroupTypeDto,
    /// Name.
    pub name: String,
    /// Pack.
    pub pack: String,
    /// Music or SFX.
    pub kind: TrackKindDto,
    /// The audio to play.
    pub audio_id: i64,
    /// Its label.
    pub label: String,
    /// Its duration in seconds.
    pub duration_sec: Option<f64>,
    /// Tag title.
    pub title: Option<String>,
    /// Tag artist.
    pub artist: Option<String>,
    /// Tag album.
    pub album: Option<String>,
    /// Tagged BPM.
    pub bpm: Option<f64>,
    /// On a connected drive.
    pub online: bool,
    /// Members of the group.
    pub member_count: u32,
    /// When it was starred (unix seconds).
    pub starred_at: i64,
}

/// A vendor pack with its kind, for the pack filter and the Music/SFX override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PackDto {
    /// Pack name.
    pub pack: String,
    /// Kind after the override.
    pub kind: TrackKindDto,
    /// Whether the user overrode the kind.
    pub overridden: bool,
    /// Rows (songs / take groups / singles) in the pack.
    pub group_count: u32,
}

/// A recorded per-file scan error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ScanErrorDto {
    /// Error id.
    pub id: i64,
    /// Root being scanned.
    pub root_id: i64,
    /// Path, or `zip > entry`.
    pub location: String,
    /// What went wrong.
    pub error: String,
    /// When (unix seconds).
    pub at: i64,
}

// ---- playback ---------------------------------------------------------------------------------------------------

/// Where a playable file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PreparedSourceDto {
    /// The loose file in the library (on disk, never copied).
    Loose,
    /// A copy in the extract cache (from a zip).
    ExtractCache,
}

/// A real file path ready for `convertFileSrc`, drag-out or reveal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct PreparedAudioDto {
    /// The audio.
    pub audio_id: i64,
    /// Absolute path of a file on disk.
    pub path: String,
    /// Where it came from.
    pub source: PreparedSourceDto,
}

/// Whether an audio can be played right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct LocationOnlineDto {
    /// Some location is on a connected drive.
    pub online: bool,
    /// The drive to connect when it is not.
    pub volume_label: Option<String>,
}

/// Size and limit of the extract cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct ExtractCacheInfoDto {
    /// Bytes in the cache.
    pub bytes: u64,
    /// Size limit in bytes.
    pub limit_bytes: u64,
    /// The folder.
    pub dir: String,
}

/// What clearing or trimming the cache removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct EvictReportDto {
    /// Files removed.
    pub removed: u32,
    /// Bytes freed.
    pub freed: u64,
    /// Bytes left.
    pub remaining: u64,
}
