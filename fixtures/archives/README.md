# Archive fixtures

The archive fixtures are **built at test time** into temp dirs by the fixture builder in
`crates/vc-core/src/archive/tests.rs` (module `fixture`), from the CC0 clips in `fixtures/audio/` (see `SOURCES.md`)
plus small generated sine WAVs. No zip binaries are committed: the zips would duplicate the clips several times over, and
building them in code keeps every byte (entry names, compression methods, corruption offsets) visible in the test.

| Builder | Contents |
|---|---|
| `fixture::flat` | `Flat Pack.zip`: one entry per writable method: Deflated, Stored, Bzip2, Zstd, Xz (WAV, FLAC, OGG, MP3, AIFF) |
| `fixture::nested` | `Ambient Music Pack Vol. 4-1705714678028.zip` > licence PDF + `Ambient Vol 4 Music Pack.zip` (zip in zip) |
| `fixture::junk` | `__MACOSX/`, `._a.wav`, `.DS_Store`, PDF, PNG, `__MACOSX/x.zip`, `._x.zip` and one real WAV |
| `fixture::encrypted` | ZipCrypto-encrypted WAV and inner zip next to a plain WAV |
| `fixture::three_levels` | `Three Levels.zip` > `mid.zip` > `deep.zip` > `a.wav` (third level is skipped as too deep) |
| `fixture::ovani` / `ovani_items` | Ovani-style song folder `80s Music Pack Vol. 2/Neon Mall (RT 4.142)/80s Vol2 Neon Mall {Main, Intensity 1, Intensity 2, Cut 30, Cut 60}.wav`, SFX takes `Sword Combo A/B/C.wav` and `Hooves Grass Loop.wav` (no Main) |
| inline in tests | Zip64 (`large_file`), a stored entry with a flipped byte (CRC mismatch), a corrupt inner zip |

Deflate64 and LZMA are decoded (the `zip` crate features are enabled) but the crate cannot write them, so they have no
fixture.

The read-only smoke test against the owner's library lives in `crates/vc-core/src/archive/smoke.rs`
(`VC_SMOKE_LIBRARY=... cargo test -p vc-core --release --lib archive::smoke -- --ignored --nocapture`).
