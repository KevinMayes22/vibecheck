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
