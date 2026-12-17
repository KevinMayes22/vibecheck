-- Schema v6 (VC-20). Runs with foreign keys OFF (see migrations.rs); foreign_key_check runs before the commit.
--
-- * roots ids are never reused (AUTOINCREMENT): a re-added folder must not inherit the id of a removed one (the app
--   keys queue entries, scan results and UI state by root id). Rebuilt with copy / drop / rename like v4. VC-21
--   root_index (v5) references roots(id) by name, so it survives the rebuild.
-- * decode_failures: content (size, crc32) whose audio could not be decoded. Its stored copies have no vectors by
--   design, so they must not make a zip look "unfinished" and be re-opened by every rescan.

CREATE TABLE roots_v6 (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    -- RESTRICT: a volume that still has roots can never be deleted implicitly.
    volume_id       INTEGER NOT NULL REFERENCES volumes(id) ON DELETE RESTRICT,
    rel_path        TEXT NOT NULL,
    display_path    TEXT NOT NULL,
    added_at        INTEGER NOT NULL,
    last_scanned_at INTEGER,
    completed_gen   INTEGER,
    UNIQUE (volume_id, rel_path)
);
INSERT INTO roots_v6 (id, volume_id, rel_path, display_path, added_at, last_scanned_at, completed_gen)
    SELECT id, volume_id, rel_path, display_path, added_at, last_scanned_at, completed_gen FROM roots;
DROP TABLE roots;
ALTER TABLE roots_v6 RENAME TO roots;

CREATE TABLE decode_failures (
    size   INTEGER NOT NULL,
    crc32  INTEGER NOT NULL,
    error  TEXT NOT NULL,
    at     INTEGER NOT NULL,
    PRIMARY KEY (size, crc32)
);
