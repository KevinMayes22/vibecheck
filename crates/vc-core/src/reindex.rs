//! Model updates and grouping-rules re-plans (VC-21, PLAN section 3 "Model updates"): move a library to a new model
//! without ever mixing vectors or losing search.
//!
//! # Model update
//! 1. The manifest's `default_model` is not the library's **active** model ([`Store::active_model`]): offer the
//!    update ([`IndexStatus::offer`]).
//! 2. The user accepts: the new model becomes the **target** ([`Store::set_target_model`]) and is downloaded.
//! 3. Once its files are ready, scans embed with the target ([`IndexStatus::scan_model`]). A scan embeds whatever
//!    lacks vectors for its model, so scanning a root *is* its re-index; it resumes from what was committed when
//!    interrupted. Search keeps using the active model's vectors and text encoder all along; the target's vectors
//!    are stored under their own model id and never enter the active index.
//! 4. A completed scan records its model per root ([`Store::set_root_indexed`]). When every root is done
//!    ([`IndexStatus::target_complete`]) the app swaps: [`Store::swap_active_model`] in one commit, and the in-memory
//!    index and text encoder together ([`crate::search::SharedIndex::reload_with`]). The user may also swap when only
//!    offline roots are left ([`IndexStatus::online_complete`]); their tracks have no vectors for the new model, so
//!    they are not searchable until their drive reconnects and is scanned (with the now active model).
//! 5. After the swap the old model's vectors ([`Store::delete_embeddings_except`]) and files
//!    ([`crate::models::ModelManager::delete_model`]) are deleted.
//!
//! # Rules re-plan
//! A root recorded with an older [`RULES_VERSION`] (or none) is re-planned by its next scan (see `scan`), with no
//! download and no re-embedding; [`IndexStatus::roots_to_scan`] lists it, like a root that needs re-indexing.

use std::collections::HashSet;

pub use crate::archive::grouping::RULES_VERSION;
use crate::models::Manifest;
use crate::store::{ModelRef, Result, RootId, RootIndexState, Store};

/// What [`init_active_model`] did (for the log).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveInit {
    /// The recorded active model stays.
    Kept,
    /// Nothing was recorded; the manifest default was.
    Recorded,
    /// The recorded model had no vectors, so the default replaced it (`from` was the old one).
    Switched {
        /// The model that had nothing indexed.
        from: ModelRef,
    },
    /// The default has the active id with another revision (unsupported manifest change); the revision was updated.
    RevisionChanged {
        /// The revision recorded before.
        from: String,
    },
}

/// Makes sure the library records an active model, and returns it.
///
/// * None recorded (a library made before VC-21): the app always searched with the manifest default, so that is it.
/// * The active model has no vectors and is not the default (nothing was indexed with it): there is nothing to
///   re-index, so the default becomes active directly and any target is dropped.
/// * Same id as the default with another revision: a manifest that changed a revision in place (not supported, see
///   [`crate::models::ModelSpec::dir`]); logged, and the new revision recorded.
pub fn init_active_model(store: &Store, manifest: &Manifest) -> Result<(ModelRef, ActiveInit)> {
    let default = manifest
        .models
        .iter()
        .find(|m| m.id == manifest.default_model)
        .map(crate::models::ModelSpec::model_ref);
    let Some(default) = default else {
        // A validated manifest always has its default; fall back to whatever is recorded.
        let active = store
            .active_model()?
            .unwrap_or_else(|| ModelRef::new(&manifest.default_model, ""));
        return Ok((active, ActiveInit::Kept));
    };
    store.atomic(|s| {
        let Some(active) = s.active_model()? else {
            s.set_active_model(&default)?;
            return Ok((default, ActiveInit::Recorded));
        };
        if active.id == default.id {
            if active.revision != default.revision {
                s.set_active_model(&default)?;
                return Ok((
                    default,
                    ActiveInit::RevisionChanged {
                        from: active.revision,
                    },
                ));
            }
            return Ok((active, ActiveInit::Kept));
        }
        if s.embedding_count(&active.id)? == 0 {
            s.set_active_model(&default)?;
            s.set_target_model(None)?;
            return Ok((default, ActiveInit::Switched { from: active }));
        }
        Ok((active, ActiveInit::Kept))
    })
}

/// One root's progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootProgress {
    /// The root.
    pub root_id: RootId,
    /// Its files can be read now.
    pub available: bool,
    /// Its last completed scan, if any.
    pub state: Option<RootIndexState>,
    /// Done for the target model (`false` when there is no target).
    pub reindexed: bool,
    /// Embedded tracks with a location in it that have no vectors for the target yet (0 without a target).
    pub tracks_left: u64,
}

impl RootProgress {
    /// Its next scan must re-plan (grouped with older rules, or never completed under this tracking).
    pub fn needs_replan(&self) -> bool {
        self.state
            .as_ref()
            .is_none_or(|s| s.rules_version < RULES_VERSION)
    }
}

/// Where the library stands: active model, accepted update, offered update, and per-root progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStatus {
    /// The model search uses.
    pub active: ModelRef,
    /// The accepted update being re-indexed to.
    pub target: Option<ModelRef>,
    /// The manifest default, when it is neither the active model nor the target: offer it.
    pub offer: Option<ModelRef>,
    /// The model scans embed with now: the target once its files are ready, else the active model.
    pub scan_model: String,
    /// Every root, by id.
    pub roots: Vec<RootProgress>,
}

impl IndexStatus {
    /// Reads the status. `target_ready`: the target's files are all verified (from the model manager);
    /// `available`: the roots that can be read now.
    pub fn read(
        store: &Store,
        manifest: &Manifest,
        target_ready: bool,
        available: &HashSet<RootId>,
    ) -> Result<Self> {
        store.atomic(|s| {
            let active = match s.active_model()? {
                Some(active) => active,
                None => init_active_model(s, manifest)?.0,
            };
            let target = s.target_model()?;
            let default = manifest
                .models
                .iter()
                .find(|m| m.id == manifest.default_model)
                .map(crate::models::ModelSpec::model_ref);
            let offer = default
                .filter(|d| d.id != active.id && target.as_ref().is_none_or(|t| t.id != d.id));
            let scan_model = match &target {
                Some(t) if target_ready => t.id.clone(),
                _ => active.id.clone(),
            };
            let states = s.root_index_states()?;
            let left = match &target {
                Some(t) => s.missing_embeddings_by_root(&t.id)?,
                None => Vec::new(),
            };
            let roots = s
                .list_roots()?
                .into_iter()
                .map(|root| {
                    let state = states.iter().find(|st| st.root_id == root.id).cloned();
                    let reindexed = match (&target, &state) {
                        (Some(t), Some(st)) => st.model_id == t.id,
                        _ => false,
                    };
                    RootProgress {
                        root_id: root.id,
                        available: available.contains(&root.id),
                        reindexed,
                        tracks_left: left
                            .iter()
                            .find(|(r, _)| *r == root.id)
                            .map_or(0, |(_, n)| *n),
                        state,
                    }
                })
                .collect();
            Ok(Self {
                active,
                target,
                offer,
                scan_model,
                roots,
            })
        })
    }

    /// Available roots whose next scan has work to do: not completed with [`IndexStatus::scan_model`], or grouped
    /// with older rules. Queue these (in order) to re-index / re-plan.
    pub fn roots_to_scan(&self) -> Vec<RootId> {
        self.roots
            .iter()
            .filter(|r| r.available)
            .filter(|r| {
                r.needs_replan()
                    || r.state
                        .as_ref()
                        .is_none_or(|s| s.model_id != self.scan_model)
            })
            .map(|r| r.root_id)
            .collect()
    }

    /// The target is downloaded and every root (online or not) completed a scan with it: swap now.
    pub fn target_complete(&self, target_ready: bool) -> bool {
        self.target.is_some() && target_ready && self.roots.iter().all(|r| r.reindexed)
    }

    /// The target is downloaded and every *available* root is done: the user may "switch now, re-index offline
    /// drives later".
    pub fn online_complete(&self, target_ready: bool) -> bool {
        self.target.is_some()
            && target_ready
            && self
                .roots
                .iter()
                .filter(|r| r.available)
                .all(|r| r.reindexed)
    }

    /// Roots the target still waits for that cannot be read now.
    pub fn offline_pending(&self) -> Vec<RootId> {
        if self.target.is_none() {
            return Vec::new();
        }
        self.roots
            .iter()
            .filter(|r| !r.available && !r.reindexed)
            .map(|r| r.root_id)
            .collect()
    }
}
