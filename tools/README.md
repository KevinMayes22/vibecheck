# tools/ — offline Python tooling

Used only by developers (ONNX export, golden parity fixtures). Never shipped with the app. Dependencies are pinned in
`pyproject.toml` and fully locked in `uv.lock` (torch is the CPU wheel from the PyTorch index).

## Setup (Windows)
```
python -m pip install --user uv      # or: winget install astral-sh.uv   (then use plain `uv`)
cd tools
uv sync                              # creates tools/.venv (git-ignored) from uv.lock
uv run python -c "import transformers, onnxruntime; print('ok')"
```
Python 3.10–3.12 is required. If `uv` is not on PATH after `pip install --user`, use `python -m uv ...`.

## Updating dependencies
Edit `pyproject.toml`, run `uv lock`, commit `uv.lock`. Do not use `uv pip install` ad hoc.

## Fixtures
Audio fixtures live in `../fixtures/audio` (CC0, see `SOURCES.md` there). Scripts that read them should skip
`corrupt_garbage.mp3` and `empty_zero_length.wav` (deliberately undecodable).

Note: `soundfile` (libsndfile) cannot read `.m4a`; use ffmpeg to convert it (or the Rust decoder) when a script needs the M4A fixture.

## Models, ONNX export and golden parity fixtures (VC-03)
Model files are **never committed**. They go to `VC_MODELS_DIR` if set, otherwise to `<main checkout>/models/`
(gitignored; every worktree shares it). Downloads are read-only from Hugging Face at pinned revisions (`vc_common.py`).
Nothing is ever uploaded.
```
uv run python fetch_xenova.py        # Xenova/clap-htsat-unfused ONNX + tokenizer + preprocessor -> MANIFEST.json (sha256, size)
uv run python export_onnx.py         # laion/larger_clap_general -> ONNX (opset 17), same signatures as Xenova
uv run python export_onnx.py --model clap-htsat-unfused   # optional: exporter cross-check against Xenova
uv run python golden.py              # all parity checks, then rewrites ../fixtures/golden/ (needs ffmpeg on PATH)
uv run python golden.py --check-only # checks only
uv run python probe_models.py        # embedding-collapse probe, pinned revisions (FEATURES.md section 8)
```
`FEATURES.md` is the exact feature-extraction spec that the Rust side (VC-04) implements, plus the golden file layout.
`golden.py` exits non-zero if any check fails, and its output is byte-identical across runs. The windowing rule is
the settled PLAN section 4 rule (`WINDOW_RULE` in `golden.py`, FEATURES.md section 2); if PLAN changes it, change it
there and regenerate.
Set `HF_HUB_OFFLINE=1` once the checkpoints are cached.
