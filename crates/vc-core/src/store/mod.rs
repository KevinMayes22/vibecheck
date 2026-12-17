//! SQLite persistence for the library: volumes, roots, deduplicated audio content, its locations
//! (loose file / entry in an on-disk zip / entry in a nested zip), songs and takes, window
//! embeddings, stars and scan errors.
//!
//! # Model
//! * **Audio** is content, identified by `(size, crc32)`. It is embedded once however many places
//!   it lives. **Locations** are the physical places it was seen; removing a location keeps the
//!   audio while any other location remains, and removing the last one garbage-collects the audio
//!   together with its vectors and group membership.
//! * **Groups** are content-level (not per root): a song is identified by its `Main` audio, a take
//!   group by its members. Every audio is in at most one group, so a song seen through a zip and an
//!   extracted copy is one group (and keeps one star).
//! * **Paths**: only [`Root::rel_path`] is relative to the volume root. Container (on-disk zip) and
//!   loose-file paths, and scan-error locations, are relative to the **owning root**. All are
//!   `/`-separated without leading/trailing slashes (`""` is the root/volume top). Never pass
//!   volume-relative paths for locations or containers: when a parent root is added the store
//!   prefixes the child's paths with the child's offset below the new root. Input is normalised by
//!   the store; comparisons for nesting use case-insensitive components (NTFS). Zip entry paths are
//!   stored verbatim.
//!
//! # Data safety
//! * Nothing here deletes implicitly. Rows disappear only through explicit calls
//!   ([`Store::remove_location`], [`Store::remove_container`], [`Store::remove_root`]) or
//!   [`Store::prune_unseen`], which **refuses** unless the caller states the root is available
//!   (volume online and root present). See [`RootAvailability`].
//! * A container's `size`/`mtime` are only written by [`Store::complete_container`] after its
//!   entries were fully scanned, so an interrupted zip scan is retried instead of skipped.
//! * `upsert_group` never drops members; audio leaves a group only by being taken by a
//!   higher-precedence group spec (song > takes > single) or by garbage collection.
//!
//! # Scan contract
//! A scan of a root runs under one [`Generation`] from [`Store::begin_generation`]. Every
//! file, zip and entry the scan reaches must be marked seen: upserts mark themselves,
//! [`Store::mark_locations_seen`] / [`Store::mark_container_seen`] cover skipped-unchanged items,
//! and **every error path** (unreadable directory, zip that fails to open, ...) must call
//! [`Store::mark_subtree_seen`] or [`Store::mark_container_seen`] for what it could not read,
//! otherwise [`Store::prune_unseen`] would delete rows of files that merely failed to scan.
//! Only after the whole root was walked call [`Store::finish_root_scan`]; `prune_unseen` refuses
//! any generation that was not finished (so pruning after a cancel is impossible). Orphaned audio
//! (no location left) is only collected by prune / `gc_orphans` / explicit removals, never as a
//! side effect of re-pointing a location, so content that moved keeps its vectors, group and star.
//! Collection is scoped: prune and removals delete only audio that lost a location in that very
//! operation, plus audio that a scan of the same root orphaned by re-pointing (marked with the
//! root and generation), so a cancelled scan of another root never loses its content to a prune.
//! [`Store::gc_orphans`] is the explicit, global maintenance call.
//!
//! # Embedding blob layout
//! `embeddings.vector` is [`EMBEDDING_DIM`] IEEE-754 binary16 (`f16`) values, each stored as two
//! bytes **little-endian**, dimension 0 first: exactly `EMBEDDING_DIM * 2` = 1024 bytes.
//!
//! # Concurrency
//! [`Store`] wraps one `rusqlite::Connection` (`Send`, not `Sync`). The DB is in WAL mode, so a
//! reader can open its own `Store` on the same file. Use [`Store::atomic`] to group several calls
//! into one commit (nestable; implemented with savepoints).

mod content;
mod embeddings;
mod groups;
mod index_state;
mod meta;
mod migrations;
mod prune;
pub mod relpath;
mod roots;
mod stats;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::path::Path;

use rusqlite::Connection;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};

pub use content::{
    Audio, AudioFacts, AudioSpec, Container, ContainerSource, GcReport, Location, LocationSource,
    RecordedTrack,
};
pub use embeddings::{EMBEDDING_DIM, EmbeddingMatrix, WindowEmbedding};
pub use groups::{Group, GroupMember, GroupMemberSpec, GroupSpec};
pub use index_state::{ModelRef, RootIndexState};
pub use meta::ScanError;
pub use prune::{PruneReport, RootAvailability};
pub use roots::{AddRootOutcome, Root, Volume};
pub use stats::LibraryStats;

/// Result alias for store operations.
pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// Errors from the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Underlying SQLite failure.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The database was written by a newer app version.
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew {
        /// Version found in the file.
        found: i64,
        /// Newest version this build understands.
        supported: i64,
    },
    /// Adding a root that an existing root already covers (equal or ancestor).
    #[error("already covered by {existing}")]
    RootCovered {
        /// Display path of the covering root.
        existing: String,
    },
    /// A referenced row does not exist.
    #[error("{0} not found")]
    NotFound(&'static str),
    /// The caller passed inconsistent or out-of-range arguments.
    #[error("invalid argument: {0}")]
    Invalid(String),
    /// A pruning request was refused to protect data.
    #[error("refusing to prune: {0}")]
    PruneRefused(RootAvailability),
    /// Stored data does not have the expected shape (e.g. a vector blob of the wrong length).
    #[error("corrupt data: {0}")]
    Corrupt(String),
}

macro_rules! id_type {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub i64);

        impl ToSql for $name {
            fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
                a.assign_int(self.0)
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                i64::column_result(value).map(Self)
            }
        }
    )+};
}

id_type! {
    /// Row id of a volume.
    VolumeId,
    /// Row id of a root folder.
    RootId,
    /// Row id of a zip container (on-disk or inner).
    ContainerId,
    /// Row id of deduplicated audio content.
    AudioId,
    /// Row id of one physical location of an audio.
    LocationId,
    /// Row id of a song / take group / single.
    GroupId,
    /// Monotonic scan generation used to mark rows as seen (see [`Store::begin_generation`]).
    Generation,
}

macro_rules! sql_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident => $s:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($(#[$vdoc])* $variant),+ }

        impl $name {
            /// The string stored in the database.
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),+ }
            }

            /// Parse the stored string.
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$variant),)+ _ => None }
            }
        }

        impl ToSql for $name {
            fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
                a.assign_transient_text(self.as_str())
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let s = value.as_str()?;
                Self::parse(s).ok_or_else(|| {
                    FromSqlError::Other(format!("unknown {}: {s}", stringify!($name)).into())
                })
            }
        }
    };
}

sql_enum! {
    /// Where a location lives. Declaration order is playback preference (best first).
    LocationKind {
        /// A plain file on disk.
        Loose => "loose",
        /// An entry of an on-disk zip.
        Zip => "zip",
        /// An entry of a zip that is itself an entry of an on-disk zip.
        Nested => "nested",
    }
}

sql_enum! {
    /// How a group is presented.
    GroupType {
        /// Main + versions; only Main is embedded.
        Song => "song",
        /// Takes of one sound; all embedded.
        Takes => "takes",
        /// A file on its own.
        Single => "single",
    }
}

sql_enum! {
    /// Music or sound effect.
    TrackKind {
        /// Music.
        Music => "music",
        /// Sound effect / voice-over.
        Sfx => "sfx",
    }
}

/// The library database.
pub struct Store {
    conn: Connection,
    /// Number of open [`Store::atomic`] units.
    depth: Cell<usize>,
}

/// Rolls the innermost `vc_sp` savepoint back when dropped while armed, and tracks nesting depth.
struct SavepointGuard<'a> {
    store: &'a Store,
    armed: bool,
}

impl Drop for SavepointGuard<'_> {
    fn drop(&mut self) {
        let depth = self.store.depth.get();
        self.store.depth.set(depth.saturating_sub(1));
        if self.armed {
            // Best effort: the original error (or panic) is the interesting one.
            let conn = &self.store.conn;
            let _ = conn.execute_batch("ROLLBACK TO vc_sp; RELEASE vc_sp");
            // The outermost level must not leave a transaction open, whatever the batch managed.
            if depth <= 1 && !conn.is_autocommit() {
                let _ = conn.execute_batch("ROLLBACK");
            }
        }
    }
}

impl Store {
    /// Open (creating if needed) the database at `path`, enable WAL + foreign keys and migrate.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::from_connection(conn)
    }

    /// Open a fresh in-memory database (tests, tools).
    pub fn open_in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let store = Self {
            conn,
            depth: Cell::new(0),
        };
        migrations::migrate(&store.conn)?;
        store.sync_decoder_version(crate::audio::DECODER_VERSION)?;
        Ok(store)
    }

    /// Current schema version (`PRAGMA user_version`).
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    /// Run `f` as one atomic unit: all-or-nothing, nestable (savepoints). The writer should wrap
    /// "audio + location + embeddings + group" for one track in a single call.
    ///
    /// The savepoint is rolled back on `Err`, on panic and when the final `RELEASE` fails.
    pub fn atomic<T>(&self, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("SAVEPOINT vc_sp")?;
        self.depth.set(self.depth.get() + 1);
        let mut guard = SavepointGuard {
            store: self,
            armed: true,
        };
        let value = f(self)?;
        self.conn.execute_batch("RELEASE vc_sp")?;
        guard.armed = false;
        Ok(value)
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}
