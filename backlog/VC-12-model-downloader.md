---
id: VC-12
title: Model manifest + resumable verified downloader, import, HF token
status: todo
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
