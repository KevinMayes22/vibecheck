---
id: VC-07
title: Volumes & roots: volume id, relative paths, nesting rules, offline/reconnect
status: todo
milestone: M1
model: claude-opus-5-5
effort: high
depends-on: [VC-05]
branch: agent/vc-07-volumes-roots
---

## Goal
Library roots survive drive-letter changes and unplugging; nesting rules prevent overlap.

## Scope
- `vc-core::volumes` (Windows via the `windows` crate) behind a trait with a fake for tests: resolve a path to volume GUID,
  serial, label, mount point; enumerate mounted volumes; resolve a stored root back to a current absolute path or offline.
- Add root: reject a child of an existing root ("already covered by ..."); absorb existing roots when adding a parent;
  same path re-added is a no-op.
- Online/offline status per root; change detection (polling every few seconds or `WM_DEVICECHANGE`) emitting
  `RootOnline` / `RootOffline` on a channel (consumed by VC-13 and VC-20).
- Edge cases: UNC/network paths (identified by UNC prefix), subst drives, long paths.

## Acceptance
- Unit tests with the fake provider: letter change, unplug/replug, nesting reject, absorb.
- Manual test note in the Log using a real USB drive (or state clearly that it was not done).

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator (VC-05 review F3/F4): (a) headless songs — groups.main_audio_id ON DELETE SET NULL can leave a song with no embedded Main; when regrouping, demote/re-embed or delete such groups keeping the star. (b) group pack/name is last-writer-wins when identical audio lives in two packs; make it deterministic (e.g. derive from preferred_location, or keep the existing value while its source remains). Coordinate with VC-09.
