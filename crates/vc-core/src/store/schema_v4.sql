-- Schema v4 (VC-09). Runs with foreign keys OFF (see migrations.rs), so rebuilding a table does not
-- cascade into the rows that reference it; foreign_key_check runs before the commit.
--
-- * audio and groups ids are never reused (AUTOINCREMENT): the app holds ids across garbage
--   collection (now playing, result rows, window scores, stars), and a reused id would silently
--   point at another track. Rebuilt with the standard copy / drop / rename steps.
-- * Index for scoped garbage collection of orphaned audio (VC-05 review F2).
-- * scan_errors.container_id: errors found inside an on-disk zip belong to it, so they survive scans
--   that skip the unchanged zip and go when the zip is re-scanned or pruned.

CREATE TABLE audio_v4 (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    size             INTEGER NOT NULL,
    crc32            INTEGER NOT NULL,
    duration_sec     REAL,
    sample_rate      INTEGER,
    title            TEXT,
    artist           TEXT,
    album            TEXT,
    bpm              REAL,
    orphaned_root_id INTEGER,
    orphaned_gen     INTEGER,
    UNIQUE (size, crc32)
);
INSERT INTO audio_v4 (id, size, crc32, duration_sec, sample_rate, title, artist, album, bpm,
                      orphaned_root_id, orphaned_gen)
    SELECT id, size, crc32, duration_sec, sample_rate, title, artist, album, bpm,
           orphaned_root_id, orphaned_gen
    FROM audio;
DROP TABLE audio;
ALTER TABLE audio_v4 RENAME TO audio;
CREATE INDEX audio_orphaned ON audio (orphaned_root_id) WHERE orphaned_root_id IS NOT NULL;

CREATE TABLE groups_v4 (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    type             TEXT NOT NULL CHECK (type IN ('song', 'takes', 'single')),
    pack             TEXT NOT NULL,
    name             TEXT NOT NULL,
    kind             TEXT NOT NULL CHECK (kind IN ('music', 'sfx')),
    main_audio_id    INTEGER REFERENCES audio(id) ON DELETE SET NULL,
    name_location_id INTEGER REFERENCES locations(id) ON DELETE SET NULL
);
INSERT INTO groups_v4 (id, type, pack, name, kind, main_audio_id, name_location_id)
    SELECT id, type, pack, name, kind, main_audio_id, name_location_id FROM groups;
DROP TABLE groups;
ALTER TABLE groups_v4 RENAME TO groups;
CREATE UNIQUE INDEX groups_main ON groups (main_audio_id) WHERE main_audio_id IS NOT NULL;
CREATE INDEX groups_name_location ON groups (name_location_id) WHERE name_location_id IS NOT NULL;

ALTER TABLE scan_errors ADD COLUMN container_id INTEGER REFERENCES containers(id) ON DELETE CASCADE;
CREATE INDEX scan_errors_container ON scan_errors (container_id) WHERE container_id IS NOT NULL;
