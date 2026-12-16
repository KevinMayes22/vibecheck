"""Shared constants and helpers for the VibeCheck offline tools (fetch_xenova, export_onnx, golden)."""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parent
REPO_DIR = TOOLS_DIR.parent
FIXTURES_AUDIO = REPO_DIR / "fixtures" / "audio"
GOLDEN_DIR = REPO_DIR / "fixtures" / "golden"

# Pinned Hugging Face revisions (commit SHAs). Read-only downloads; nothing is ever uploaded.
XENOVA_REPO = "Xenova/clap-htsat-unfused"
XENOVA_REVISION = "c28f2883575e590e04d3146ff0713c2448d691ba"
LAION_UNFUSED_REPO = "laion/clap-htsat-unfused"
LAION_UNFUSED_REVISION = "8fa0f1c6d0433df6e97c127f64b2a1d6c0dcda8a"
LARGER_GENERAL_REPO = "laion/larger_clap_general"
LARGER_GENERAL_REVISION = "ada0c23a36c4e8582805bb38fec3905903f18b41"
# Not a candidate any more (collapsed embeddings, FEATURES.md section 8); only probe_models.py uses it, as evidence.
LARGER_MUSIC_REPO = "laion/larger_clap_music"
LARGER_MUSIC_REVISION = "a0b4534a14f58e20944452dff00a22a06ce629d1"
LARGER_MUSIC_SPEECH_REPO = "laion/larger_clap_music_and_speech"
LARGER_MUSIC_SPEECH_REVISION = "195c3a3e68faebb3e2088b9a79e79b43ddbda76b"

# The PLAN section 3 candidates. Model ids are used for fixtures/golden/<model>/ and models/<model>/.
MODELS = {
    "clap-htsat-unfused": (LAION_UNFUSED_REPO, LAION_UNFUSED_REVISION),
    "larger_clap_general": (LARGER_GENERAL_REPO, LARGER_GENERAL_REVISION),
}

SAMPLE_RATE = 48_000
WINDOW_SAMPLES = 10 * SAMPLE_RATE  # 480000, the extractor's max_length
SHORT_CLIP_MAX_SAMPLES = 15 * SAMPLE_RATE  # PLAN section 4: <= 15 s is one whole-clip window
STRIDE_SAMPLES = 10 * SAMPLE_RATE
MIN_TAIL_SAMPLES = 5 * SAMPLE_RATE  # PLAN section 4: a remainder >= 5 s gets one end-aligned full window
MAX_WINDOWS = 24

# Fixtures that are deliberately undecodable (see fixtures/audio/SOURCES.md).
UNDECODABLE = {"corrupt_garbage.mp3", "empty_zero_length.wav"}


def models_dir() -> Path:
    """Where downloaded/exported model files live (outside git).

    `VC_MODELS_DIR` wins; otherwise `<main checkout>/models/` (gitignored), resolved through the git common dir so every
    worktree shares one copy instead of downloading ~1.5 GB per worktree.
    """
    env = os.environ.get("VC_MODELS_DIR")
    if env:
        return Path(env).resolve()
    try:
        common = subprocess.run(
            ["git", "-C", str(REPO_DIR), "rev-parse", "--path-format=absolute", "--git-common-dir"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
        return Path(common).parent / "models"
    except (OSError, subprocess.CalledProcessError):
        return REPO_DIR / "models"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def write_json(path: Path, obj) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(obj, f, indent=2, ensure_ascii=False)
        f.write("\n")
