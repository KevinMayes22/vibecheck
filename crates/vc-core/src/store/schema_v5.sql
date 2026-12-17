-- Schema v5 (VC-21): per-root indexing state, for model re-indexing and grouping-rules re-plans.
--
-- A row says "the last *completed* scan of this root embedded everything with `model_id` and grouped it with rules
-- version `rules_version`". A root without a row has never completed a scan under this tracking (every root of a
-- library made before v5): its next scan re-plans. The active and target models live in `meta`
-- (`active_model`, `active_model_revision`, `target_model`, `target_model_revision`).

CREATE TABLE root_index (
    root_id       INTEGER PRIMARY KEY REFERENCES roots(id) ON DELETE CASCADE,
    model_id      TEXT NOT NULL,
    rules_version INTEGER NOT NULL,
    completed_at  INTEGER NOT NULL
);
