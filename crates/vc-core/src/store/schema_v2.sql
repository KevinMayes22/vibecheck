-- Schema v2. Scoped garbage collection: when a scan re-points a location away from an audio and
-- that audio is left without any location, the audio is marked with the root and generation that
-- orphaned it. Only a completed prune of that root (generation >= orphaned_gen) collects it.
ALTER TABLE audio ADD COLUMN orphaned_root_id INTEGER;
ALTER TABLE audio ADD COLUMN orphaned_gen INTEGER;
