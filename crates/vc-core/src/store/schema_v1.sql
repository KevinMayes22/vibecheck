-- Schema v1. Timestamps are unix seconds. Sizes are bytes. See `store/mod.rs` for the semantics.

CREATE TABLE volumes (
    id           INTEGER PRIMARY KEY,
    volume_guid  TEXT NOT NULL UNIQUE,
    serial       TEXT,
    label        TEXT NOT NULL DEFAULT '',
    last_seen_at INTEGER NOT NULL
);

CREATE TABLE roots (
    id              INTEGER PRIMARY KEY,
    -- RESTRICT: a volume that still has roots can never be deleted implicitly.
    volume_id       INTEGER NOT NULL REFERENCES volumes(id) ON DELETE RESTRICT,
    rel_path        TEXT NOT NULL,          -- normalised, '/'-separated, '' = volume top
    display_path    TEXT NOT NULL,
    added_at        INTEGER NOT NULL,
    last_scanned_at INTEGER,
    -- Last scan generation that ran to completion; prune_unseen accepts only this one.
    completed_gen   INTEGER,
    UNIQUE (volume_id, rel_path)
);

-- On-disk zips (rel_path set, relative to the owning root) and inner zips (parent_container_id +
-- entry_path set).
-- size/mtime NULL means "scan not completed": the zip is re-read next time.
CREATE TABLE containers (
    id                  INTEGER PRIMARY KEY,
    root_id             INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    rel_path            TEXT,
    parent_container_id INTEGER REFERENCES containers(id) ON DELETE CASCADE,
    entry_path          TEXT,
    size                INTEGER,
    mtime               INTEGER,
    seen_gen            INTEGER NOT NULL DEFAULT 0,
    CHECK (
        (rel_path IS NOT NULL AND parent_container_id IS NULL AND entry_path IS NULL)
        OR (rel_path IS NULL AND parent_container_id IS NOT NULL AND entry_path IS NOT NULL)
    )
);
CREATE UNIQUE INDEX containers_on_disk ON containers (root_id, rel_path) WHERE rel_path IS NOT NULL;
CREATE UNIQUE INDEX containers_inner ON containers (parent_container_id, entry_path)
    WHERE parent_container_id IS NOT NULL;
CREATE INDEX containers_root ON containers (root_id);

-- Audio content, identified by (size, crc32). Embedded once however many locations it has.
CREATE TABLE audio (
    id           INTEGER PRIMARY KEY,
    size         INTEGER NOT NULL,
    crc32        INTEGER NOT NULL,
    duration_sec REAL,
    sample_rate  INTEGER,
    title        TEXT,
    artist       TEXT,
    album        TEXT,
    bpm          REAL,
    UNIQUE (size, crc32)
);

CREATE TABLE locations (
    id           INTEGER PRIMARY KEY,
    audio_id     INTEGER NOT NULL REFERENCES audio(id) ON DELETE CASCADE,
    root_id      INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL CHECK (kind IN ('loose', 'zip', 'nested')),
    rel_path     TEXT,                      -- loose files: relative to the owning root
    container_id INTEGER REFERENCES containers(id) ON DELETE CASCADE,
    entry_path   TEXT,
    size         INTEGER NOT NULL,
    mtime        INTEGER NOT NULL,
    seen_gen     INTEGER NOT NULL DEFAULT 0,
    CHECK (
        (kind = 'loose' AND rel_path IS NOT NULL AND container_id IS NULL AND entry_path IS NULL)
        OR (kind <> 'loose' AND rel_path IS NULL AND container_id IS NOT NULL
            AND entry_path IS NOT NULL)
    )
);
CREATE INDEX locations_audio ON locations (audio_id);
CREATE INDEX locations_root ON locations (root_id);
CREATE UNIQUE INDEX locations_loose ON locations (root_id, rel_path) WHERE kind = 'loose';
CREATE UNIQUE INDEX locations_entry ON locations (container_id, entry_path)
    WHERE container_id IS NOT NULL;

-- Content-level (not per root): the same song seen through a zip and an extracted copy is one group.
-- Every audio belongs to at most one group (UNIQUE audio_id).
CREATE TABLE groups (
    id             INTEGER PRIMARY KEY,
    type           TEXT NOT NULL CHECK (type IN ('song', 'takes', 'single')),
    pack           TEXT NOT NULL,
    name           TEXT NOT NULL,
    kind           TEXT NOT NULL CHECK (kind IN ('music', 'sfx')),
    main_audio_id  INTEGER REFERENCES audio(id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX groups_main ON groups (main_audio_id) WHERE main_audio_id IS NOT NULL;

CREATE TABLE group_members (
    group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    audio_id INTEGER NOT NULL UNIQUE REFERENCES audio(id) ON DELETE CASCADE,
    label    TEXT NOT NULL,
    sort     INTEGER NOT NULL,
    embedded INTEGER NOT NULL CHECK (embedded IN (0, 1)),
    PRIMARY KEY (group_id, audio_id)
);

-- vector: 512 little-endian IEEE-754 binary16 values = 1024 bytes.
CREATE TABLE embeddings (
    audio_id   INTEGER NOT NULL REFERENCES audio(id) ON DELETE CASCADE,
    model_id   TEXT NOT NULL,
    window_idx INTEGER NOT NULL,
    start_sec  REAL NOT NULL,
    vector     BLOB NOT NULL,
    PRIMARY KEY (audio_id, model_id, window_idx)
);
CREATE INDEX embeddings_model ON embeddings (model_id);

CREATE TABLE pack_overrides (
    pack TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('music', 'sfx'))
);

CREATE TABLE stars (
    group_id   INTEGER PRIMARY KEY REFERENCES groups(id) ON DELETE CASCADE,
    starred_at INTEGER NOT NULL
);

CREATE TABLE scan_errors (
    id       INTEGER PRIMARY KEY,
    root_id  INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    location TEXT NOT NULL,                 -- relative to the owning root; 'zip > entry' for entries
    error    TEXT NOT NULL,
    at       INTEGER NOT NULL
);
CREATE INDEX scan_errors_root ON scan_errors (root_id);

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
