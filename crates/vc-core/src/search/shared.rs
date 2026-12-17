//! [`SharedIndex`]: one search index shared by searchers (read lock) and updaters (the scan writer, the app after a
//! pack override / root change / removal), with every update serialized through one updater mutex.
//!
//! An update is: the caller commits to the store, then calls one method here, which takes the updater mutex and
//! (1) sets vectors under the write lock, (2) reads the catalog delta under the read lock (searches keep running
//! while SQLite is read), (3) applies it under the write lock. Because every mutation goes through the updater, a
//! delta is never read before its commit, never applied out of order and never held across another update (the
//! index's generation guard turns a violation into [`SearchError::StaleDelta`] instead of a silent corruption).
//!
//! Lock order: the caller's store (if it is shared behind a mutex) → updater → index. Never call these methods while
//! holding a read guard from [`SharedIndex::read`].

use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use super::{CatalogDelta, Result, SearchIndex};
use crate::audio::WindowConfig;
use crate::store::{AudioId, GcReport, GroupId, Store, WindowEmbedding};

/// A [`SearchIndex`] behind a read/write lock with a serialized updater (see the module docs).
#[derive(Debug)]
pub struct SharedIndex {
    updater: Mutex<()>,
    index: RwLock<SearchIndex>,
    /// The first error of an update since the last [`SharedIndex::take_failure`]: the in-memory index may be behind
    /// the store (the store is right), so the owner should schedule a full reload.
    failure: Mutex<Option<String>>,
}

impl SharedIndex {
    /// Wraps a loaded index.
    pub fn new(index: SearchIndex) -> Self {
        Self {
            updater: Mutex::new(()),
            index: RwLock::new(index),
            failure: Mutex::new(None),
        }
    }

    /// Remembers a failed update (see the `failure` field) and passes the result on.
    fn track<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(e) = &result {
            self.failure
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_or_insert_with(|| e.to_string());
        }
        result
    }

    /// Reads a delta under the read lock, then applies it under the write lock (the caller holds the updater).
    fn apply_read(
        &self,
        read_delta: impl FnOnce(&SearchIndex) -> Result<CatalogDelta>,
    ) -> Result<()> {
        let delta = read_delta(&self.read())?;
        self.write().apply_delta(delta)
    }

    /// The first failed update since the last call, if any. When it returns `Some`, the in-memory index may be
    /// behind the committed store: call [`SharedIndex::reload`].
    pub fn take_failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    /// Read access for searching. Keep the guard short; never update while holding it.
    pub fn read(&self) -> RwLockReadGuard<'_, SearchIndex> {
        self.index.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, SearchIndex> {
        self.index.write().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_updater(&self) -> MutexGuard<'_, ()> {
        self.updater.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The model whose vectors the index holds.
    pub fn model_id(&self) -> String {
        self.read().model_id().to_owned()
    }

    /// Replaces the whole index with one loaded elsewhere. Prefer [`SharedIndex::reload`] while a scan may be
    /// committing: an index loaded before taking the updater can miss a commit that lands in between.
    pub fn replace(&self, index: SearchIndex) {
        let _updater = self.lock_updater();
        *self.write() = index;
    }

    /// Loads a fresh index of `model_id` from the store **under the updater** (model swap, full reload), so every
    /// commit is either in the loaded snapshot or applied after it. Searches keep using the old index meanwhile.
    pub fn reload(&self, store: &Store, model_id: &str, windows: WindowConfig) -> Result<()> {
        let _updater = self.lock_updater();
        let index = SearchIndex::load(store, model_id, windows)?;
        *self.write() = index;
        Ok(())
    }

    /// The model swap (VC-21): loads an index of `model_id` under the updater (searches keep using the old one), then
    /// calls `install` and, only if it succeeds, replaces the index **before releasing the updater**. `install` runs
    /// after the load, so it can commit the swap to the store and take whatever lock pairs the new index with its
    /// text encoder (its result, e.g. that guard, is handed back still held). A failed load or `install` leaves the
    /// old index in place. Lock order: updater, then what `install` takes, then the index write lock.
    pub fn reload_with<T>(
        &self,
        store: &Store,
        model_id: &str,
        windows: WindowConfig,
        install: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let _updater = self.lock_updater();
        let index = SearchIndex::load(store, model_id, windows)?;
        let installed = install()?;
        *self.write() = index;
        Ok(installed)
    }

    /// After tracks were committed: sets the vectors of `vectors` (ignored unless `model_id` is the index's model),
    /// then refreshes the catalog of `audio` (pass every member of each upserted group, and any audio a re-pointed
    /// location held before) and of the groups they belong or belonged to. Vectors refused by the index (wrong
    /// length, non-finite) are reported after the catalog was refreshed.
    pub fn commit_tracks(
        &self,
        store: &Store,
        model_id: &str,
        vectors: &[(AudioId, &[WindowEmbedding])],
        audio: &[AudioId],
    ) -> Result<()> {
        let _updater = self.lock_updater();
        self.track(self.commit_tracks_locked(store, model_id, vectors, audio))
    }

    fn commit_tracks_locked(
        &self,
        store: &Store,
        model_id: &str,
        vectors: &[(AudioId, &[WindowEmbedding])],
        audio: &[AudioId],
    ) -> Result<()> {
        let mut refused = None;
        {
            let mut index = self.write();
            if index.model_id() == model_id {
                for (id, windows) in vectors {
                    if let Err(e) = index.set_vectors(*id, windows) {
                        refused.get_or_insert(e);
                    }
                }
            }
        }
        let delta = self.read().audio_delta(store, audio)?;
        self.write().apply_delta(delta)?;
        refused.map_or(Ok(()), Err)
    }

    /// After a store call returned a [`GcReport`] (prune, removal, `gc_orphans`), even one that deleted nothing.
    pub fn commit_gc(&self, store: &Store, report: &GcReport) -> Result<()> {
        let _updater = self.lock_updater();
        self.track(self.apply_read(|ix| ix.gc_delta(store, report)))
    }

    /// After groups changed without new audio.
    pub fn commit_groups(&self, store: &Store, groups: &[GroupId]) -> Result<()> {
        let _updater = self.lock_updater();
        self.track(self.apply_read(|ix| ix.groups_delta(store, groups)))
    }

    /// After a pack override change or a root being added / absorbed: re-reads the whole catalog (vectors kept).
    pub fn reload_catalog(&self, store: &Store) -> Result<()> {
        let _updater = self.lock_updater();
        self.track(self.apply_read(|ix| ix.reload_delta(store)))
    }
}
