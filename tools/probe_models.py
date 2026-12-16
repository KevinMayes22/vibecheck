"""Sanity probe for CLAP checkpoints: do embeddings separate obviously different sounds and texts?

Usage:  python -m uv run python probe_models.py [repo ...]
Default repos: the two PLAN section 3 candidates plus laion/larger_clap_music (kept as evidence of the collapse that
removed it) and laion/larger_clap_music_and_speech. Uses PyTorch (HF ClapModel/ClapProcessor) at the revisions pinned
in vc_common; any other repo given on the command line uses its current Hub revision.

Four synthetic 10 s signals (440 Hz sine, white noise, 2 Hz clicks, 55 Hz bass) vs four matching captions.
A healthy model gets most of the 4 diagonal matches and has clearly distinct audio and text embeddings.
On 2026-12-16 laion/larger_clap_music failed (1/4, audio-audio off-diagonal cos 0.96, text-text 0.999), while
clap-htsat-unfused, larger_clap_music_and_speech and larger_clap_general passed 4/4. See FEATURES.md "Model health".
"""

from __future__ import annotations

import sys

import numpy as np
import torch
from huggingface_hub import HfApi
from transformers import ClapModel, ClapProcessor

from vc_common import (
    LARGER_GENERAL_REPO,
    LARGER_GENERAL_REVISION,
    LARGER_MUSIC_REPO,
    LARGER_MUSIC_REVISION,
    LARGER_MUSIC_SPEECH_REPO,
    LARGER_MUSIC_SPEECH_REVISION,
    LAION_UNFUSED_REPO,
    LAION_UNFUSED_REVISION,
)

PINNED = {
    LAION_UNFUSED_REPO: LAION_UNFUSED_REVISION,
    LARGER_GENERAL_REPO: LARGER_GENERAL_REVISION,
    LARGER_MUSIC_REPO: LARGER_MUSIC_REVISION,
    LARGER_MUSIC_SPEECH_REPO: LARGER_MUSIC_SPEECH_REVISION,
}
SR = 48_000


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")  # repo names/queries may be non-ASCII; cp1252 fails when redirected
    torch.set_grad_enabled(False)
    t = np.arange(SR * 10) / SR
    rng = np.random.default_rng(0)
    sounds = [
        0.3 * np.sin(2 * np.pi * 440 * t),
        0.3 * rng.standard_normal(len(t)),
        np.where((np.arange(len(t)) % 24_000) < 50, 0.8, 0.0),
        0.5 * np.sin(2 * np.pi * 55 * t),
    ]
    captions = ["a pure sine tone", "white noise", "a metronome clicking", "a deep bass hum"]
    queries = ["Summery upbeat acoustic", "Rainy day in a graveyard", "Tense sci-fi synth pulse",
               "Epic orchestral boss battle"]
    for repo in sys.argv[1:] or list(PINNED):
        rev = PINNED.get(repo) or HfApi().model_info(repo).sha
        proc = ClapProcessor.from_pretrained(repo, revision=rev)
        model = ClapModel.from_pretrained(repo, revision=rev).eval()
        feats = proc(audio=[s.astype(np.float32) for s in sounds], sampling_rate=SR, return_tensors="pt")
        a = model.get_audio_features(input_features=feats["input_features"]).pooler_output
        tc = model.get_text_features(**proc.tokenizer(captions, padding=True, return_tensors="pt")).pooler_output
        tq = model.get_text_features(**proc.tokenizer(queries, padding=True, return_tensors="pt")).pooler_output
        s = (tc @ a.T).numpy()
        off = ~np.eye(4, dtype=bool)
        print(
            f"{repo} @ {rev[:10]}: diagonal {int((s.argmax(1) == np.arange(4)).sum())}/4, "
            f"text-audio cos {s.min():.3f}..{s.max():.3f}, "
            f"audio-audio off-diag mean {(a @ a.T).numpy()[off].mean():.3f}, "
            f"text-text off-diag mean {(tq @ tq.T).numpy()[off].mean():.3f}"
        )


if __name__ == "__main__":
    main()
