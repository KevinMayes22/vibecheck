-- Schema v3 (VC-07).
-- * Deterministic group pack/name: the location the stored pack/name were derived from. While that
--   location exists and still holds a member of the group, a spec derived from another location
--   (identical audio in a second pack) does not overwrite pack/name/kind. NULL = no live source.
-- * Headless songs (main audio garbage-collected, main_audio_id set NULL) are demoted to takes
--   groups whose members are all embedded; garbage collection keeps doing this from now on. A
--   headless song with no members left is not touched here (it would become an empty takes group);
--   empty groups are deleted by garbage collection.
ALTER TABLE groups ADD COLUMN name_location_id INTEGER REFERENCES locations(id) ON DELETE SET NULL;
CREATE INDEX groups_name_location ON groups (name_location_id) WHERE name_location_id IS NOT NULL;

UPDATE group_members SET embedded = 1
WHERE group_id IN (SELECT id FROM groups WHERE type = 'song' AND main_audio_id IS NULL);
UPDATE groups SET type = CASE
        WHEN (SELECT COUNT(*) FROM group_members m WHERE m.group_id = groups.id) = 1 THEN 'single'
        ELSE 'takes'
    END
WHERE type = 'song' AND main_audio_id IS NULL
  AND EXISTS (SELECT 1 FROM group_members m WHERE m.group_id = groups.id);
