---
id: VC-12
title: Model manifest + resumable verified downloader, import, HF token
status: done
milestone: M2
model: claude-sonnet-5-5
effort: high
depends-on: [VC-04]
branch: agent/vc-12-model-downloader
---

## Goal
Get the model onto a friend's machine only with their consent, reliably.

## Scope
- `vc-core::models`: pinned manifest (compiled-in JSON: model id, revision, files with URL, SHA-256, size, role).
  Start with Xenova unfused; must accept a GitHub Releases URL equally.
- Status per file: Missing / Downloading / Verifying / Ready / Corrupt. Nothing downloads without an explicit call.
- Resumable downloads with HTTP Range into `.part` files, cancellable, progress callbacks, SHA-256 verify, atomic rename.
- Import from file/folder: verify hashes, copy into the models dir.
- Optional HF token in Windows Credential Manager (`keyring`); sent as `Bearer` only to `huggingface.co` hosts; on 401/403
  return a typed `NeedsTermsOrToken { model_page_url }` error.
- `reqwest` only in this module (rustls).

## Acceptance
- Tests with a local test HTTP server: full download, resume after interruption, corrupt hash, 401/403 path, cancel,
  token never sent to non-HF hosts, import.

## Log
- 2026-12-16 created.
- 2026-12-16 coordinator (VC-04): model dir layout = vc_core::model::ModelFiles::in_dir; ClapModel::load verifies every file and refuses any preprocessor_config.json other than the implemented one.
- 2026-12-17 builder (Sonnet 5.5): implemented `vc-core::models` (manifest.json compiled in, `ModelManager`: status/verify/download_missing/import, `HttpConfig`, `Secret`/`TokenStore`/Credential Manager store). Manual redirect following so the HF token only goes to https huggingface.co (+subdomains); `Range` kept on every hop; `.part` resume; SHA-256 before atomic rename; `.verified.json` records (size+mtime) so status never re-hashes. 34 unit tests in `models/` (33 run + 1 `--ignored` real Credential Manager round trip, run once and passed). No real HF traffic in any test.
- 2026-12-17 builder: deviation: uses `keyring-core` + `windows-native-keyring-store` instead of the `keyring` facade crate (v4 `keyring` only builds with its v1/cli modes, which pull in macOS/Linux stores and set a global default store). Entry is created in an explicit store, no global state.
- 2026-12-17 builder: larger_clap_general is not in the manifest (no public URL yet); adding it later = one more object in `models/manifest.json` with its GitHub Releases URLs and a new `dir`/`id`.
- 2026-12-17 builder (Sonnet 5.5), fix round 1 after Opus review (live HF download had passed): signed URLs scrubbed from every error (`without_url()` + URL replace; terms-page fallback redacted); retry budget resets whenever the `.part` grew; new non-retryable `ModelsError::Refused` for non-https/redirect-policy failures; a resumed `.part` that fails its hash is deleted and re-fetched once (fresh failure still `HashMismatch`); `.part` opened and `File::try_lock`ed for the whole attempt (hash read through the same handle), held lock = `Busy`; import copies to `<name>.import` and never touches `.part`; 401/403 → `NeedsTermsOrToken` on any token-host hop; Credential Manager entry created with persistence `Local`; token hosts documented as port-agnostic; single-file import falls back to size→hash match; Windows reserved names rejected in manifest ids/dirs. 8 new tests + 2 extended (vc-core 205 passed, 2 ignored; ignored Credential Manager round trip re-run and passed incl. persistence == Local). No real network.
- 2026-12-17 coordinator: Opus review MERGE WITH FOLLOW-UPS incl. a live huggingface.co download (302→us.aws.cdn.hf.co, no token to CDN, Range resume 206, SHA OK, ClapModel::load OK); all 9 follow-ups fixed in d8071eb. Gates re-run on merged main (205 + 19 + 14). Merged.
