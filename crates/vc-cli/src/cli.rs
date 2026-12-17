//! Command line definition (clap). Help text lives here.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Dev harness for the VibeCheck engine: add folders, scan them, search, and evaluate retrieval quality.
///
/// Every command that touches a library database prints which one it uses. The default is the app's
/// (%LOCALAPPDATA%\VibeCheck\library.db); pass --db to work on a separate file. `eval` never uses the app database
/// unless you name it with --db.
#[derive(Debug, Parser)]
#[command(name = "vc-cli", version, max_term_width = 110)]
pub struct Cli {
    /// Library database file (created if missing).
    #[arg(long, global = true, env = "VC_DB", value_name = "FILE")]
    pub db: Option<PathBuf>,

    /// Directory holding the model folders (default: %LOCALAPPDATA%\VibeCheck\models).
    #[arg(long, global = true, env = "VC_MODELS_DIR", value_name = "DIR")]
    pub models_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

/// Which model to use.
#[derive(Debug, Args)]
pub struct ModelArgs {
    /// Model: a manifest id (e.g. xenova-clap-htsat-unfused, looked up under --models-dir), a folder name under
    /// --models-dir, or a path to a model folder (e.g. D:\src\Vibecheck\models\larger_clap_general). The embeddings
    /// are stored under the folder's / manifest's id. Default: the manifest's default model.
    #[arg(long, value_name = "ID|DIR")]
    pub model: Option<String>,

    /// Inference device.
    #[arg(long, value_enum, default_value_t = Device::Auto)]
    pub device: Device,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Device {
    /// DirectML GPU when available, else CPU.
    Auto,
    /// CPU only.
    Cpu,
}

/// Windowing of tracks into embedded windows (PLAN section 4). Embeddings depend on it.
#[derive(Debug, Args)]
pub struct WindowArgs {
    /// Seconds between window starts.
    #[arg(long, default_value_t = 10.0, value_name = "SECS")]
    pub stride: f64,

    /// Maximum windows per track (evenly spread when exceeded).
    #[arg(long, default_value_t = 24, value_name = "N")]
    pub cap: usize,
}

/// Query wording.
#[derive(Debug, Args)]
pub struct QueryArgs {
    /// Embed the query exactly as typed (the default; kept for explicitness).
    #[arg(long, conflicts_with = "template")]
    pub raw: bool,

    /// Caption template with {query}, e.g. "This is a piece of music that sounds like: {query}"; default: none (raw).
    #[arg(long, value_name = "TEXT")]
    pub template: Option<String>,

    /// Result kind filter.
    #[arg(long, value_enum, default_value_t = KindArg::All)]
    pub kind: KindArg,

    /// Only this pack (exact name).
    #[arg(long, value_name = "NAME")]
    pub pack: Option<String>,

    /// Rows to show.
    #[arg(long, default_value_t = 10, value_name = "N")]
    pub top_k: usize,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum KindArg {
    All,
    Music,
    Sfx,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show or list the model folders.
    #[command(subcommand)]
    Models(ModelsCommand),

    /// Add a library folder as a root (nothing is scanned yet; see `scan`).
    AddFolder {
        /// The folder; it is only ever read.
        path: PathBuf,
    },

    /// List the roots with their current state (online / offline / missing) and location counts.
    Roots,

    /// Scan roots: read audio (loose files and zips, one level of nesting), embed it, commit, prune. Re-scans skip
    /// unchanged files. A database is tied to one windowing: use another --db for another --stride / --cap.
    Scan {
        /// Only this root (id from `roots`); default: every root.
        #[arg(long, value_name = "ID")]
        root: Option<i64>,
        #[command(flatten)]
        model: ModelArgs,
        #[command(flatten)]
        window: WindowArgs,
    },

    /// Text search over the scanned library; prints one row per song / take group / single.
    Search {
        /// The query, e.g. "rainy day jazz".
        query: String,
        #[command(flatten)]
        model: ModelArgs,
        #[command(flatten)]
        window: WindowArgs,
        #[command(flatten)]
        query_args: QueryArgs,
    },

    /// More like this: rank rows by similarity to a row's audio (use the group id printed by `search`).
    Like {
        /// Group id.
        group: i64,
        #[command(flatten)]
        model: ModelArgs,
        #[command(flatten)]
        window: WindowArgs,
        /// Rows to show.
        #[arg(long, default_value_t = 10, value_name = "N")]
        top_k: usize,
    },

    /// List recorded scan errors.
    Errors {
        /// Only this root.
        #[arg(long, value_name = "ID")]
        root: Option<i64>,
        /// Maximum rows per root.
        #[arg(long, default_value_t = 50, value_name = "N")]
        limit: usize,
    },

    /// Library statistics: locations, unique audio, songs, versions, take groups, Music vs SFX, errors, vectors.
    Stats,

    /// Maintenance: delete audio that has no location left, and empty groups (never run automatically).
    GcOrphans,

    /// Evaluate retrieval (recall@10, MRR, per query rank, split Music / SFX) for one or several configurations.
    ///
    /// Repeat --model, --template, --stride or --cap to compare: every combination becomes one column of the
    /// comparison table. Models and templates share a database; each windowing (stride/cap) gets its own database
    /// (`--db-dir`), because embeddings depend on it. Missing embeddings are made by scanning the library first
    /// (incremental); use --no-scan to evaluate an existing database as it is.
    Eval(EvalArgs),
}

#[derive(Debug, Subcommand)]
pub enum ModelsCommand {
    /// Print the models directory (and, with --model, that model's folder).
    Path {
        /// Resolve this model too.
        #[arg(long, value_name = "ID|DIR")]
        model: Option<String>,
    },
    /// List the manifest models and the folders found under the models directory, with completeness.
    List,
}

#[derive(Debug, Args)]
pub struct EvalArgs {
    /// The query file (see eval/queries.example.toml).
    pub queries: PathBuf,

    /// Model (repeatable): manifest id, folder name under --models-dir, or a model folder path.
    #[arg(long, value_name = "ID|DIR")]
    pub model: Vec<String>,

    /// Caption template with {query} (repeatable; one column set each). Applied to both kinds unless
    /// --template-music / --template-sfx override a kind.
    #[arg(long, value_name = "TEXT")]
    pub template: Vec<String>,

    /// Add the raw-query variant (query embedded as typed).
    #[arg(long)]
    pub raw: bool,

    /// Template for music queries (overrides --template for music; applies to the default template too).
    #[arg(long, value_name = "TEXT")]
    pub template_music: Option<String>,

    /// Template for SFX queries (overrides --template for SFX; e.g. "This is a sound effect of {query}").
    #[arg(long, value_name = "TEXT")]
    pub template_sfx: Option<String>,

    /// Stride in seconds (repeatable).
    #[arg(long, value_name = "SECS")]
    pub stride: Vec<f64>,

    /// Windows cap per track (repeatable).
    #[arg(long, value_name = "N")]
    pub cap: Vec<usize>,

    /// Inference device.
    #[arg(long, value_enum, default_value_t = Device::Auto)]
    pub device: Device,

    /// Library to scan (overrides `library` in the query file).
    #[arg(long, value_name = "DIR")]
    pub library: Option<PathBuf>,

    /// Do not scan; evaluate the database as it is.
    #[arg(long)]
    pub no_scan: bool,

    /// Where per-windowing databases go when --db is not given.
    #[arg(long, value_name = "DIR")]
    pub db_dir: Option<PathBuf>,

    /// Search only the query's own kind (default: search everything, as the app does).
    #[arg(long)]
    pub kind_filter: bool,

    /// Cut-off for recall.
    #[arg(long, default_value_t = 10, value_name = "K")]
    pub k: usize,

    /// Rows searched per query (ranks beyond this show as "-").
    #[arg(long, default_value_t = 100, value_name = "N")]
    pub depth: usize,

    /// Print only the comparison summary, not the per-query table.
    #[arg(long)]
    pub summary_only: bool,
}
