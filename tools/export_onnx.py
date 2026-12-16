"""Export a CLAP checkpoint's audio and text encoders (projected 512-dim outputs) to ONNX.

Usage:  python -m uv run python export_onnx.py [--model larger_clap_general|clap-htsat-unfused] [--out DIR] [--opset N]

Default: laion/larger_clap_general -> <models_dir>/larger_clap_general/ (outside git, see vc_common.models_dir).
`--model clap-htsat-unfused` re-exports laion/clap-htsat-unfused with the same code; it is only used to cross-check this
exporter against the published Xenova files (the app ships the Xenova export for that model).

Signatures are identical to Xenova/clap-htsat-unfused:
  onnx/audio_model.onnx   input_features float32 [audio_batch_size, num_channels, height, width]
                          (always fed [B, 1, 1001, 64])  ->  audio_embeds float32 [batch_size, 512]
  onnx/text_model.onnx    input_ids int64 [batch_size, sequence_length]  ->  text_embeds float32 [batch_size, 512]
Outputs are the projection-layer outputs, NOT L2-normalised (the caller normalises), exactly like Xenova.
The text graph has no attention_mask input: the model sees an all-ones mask, so feed unpadded sequences.

The tokenizer.json and preprocessor_config.json of the checkpoint are copied next to the ONNX files, and
MANIFEST.json records source repo + revision, the model card licence and SHA-256 + size of every file. After export,
the script runs both graphs with onnxruntime (CPU) on a dummy batch and checks cosine >= 0.9999 against PyTorch; the
real per-fixture check is in golden.py.
"""

from __future__ import annotations

import argparse
import shutil
import warnings
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort
import torch
from huggingface_hub import ModelCard, hf_hub_download
from transformers import ClapModel, ClapProcessor

from vc_common import MODELS, models_dir, sha256_file, write_json

DEFAULT_OPSET = 17
N_FRAMES = 1001  # 10 s at 48 kHz, hop 480, centred STFT -> 1 + 480000 / 480
N_MELS = 64


class AudioEncoder(torch.nn.Module):
    def __init__(self, model: ClapModel):
        super().__init__()
        self.audio_model = model.audio_model
        self.audio_projection = model.audio_projection

    def forward(self, input_features: torch.Tensor) -> torch.Tensor:
        # Unfused checkpoints ignore is_longer (enable_fusion=False).
        pooled = self.audio_model(input_features=input_features).pooler_output
        return self.audio_projection(pooled)


class TextEncoder(torch.nn.Module):
    def __init__(self, model: ClapModel):
        super().__init__()
        self.text_model = model.text_model
        self.text_projection = model.text_projection

    def forward(self, input_ids: torch.Tensor) -> torch.Tensor:
        pooled = self.text_model(input_ids=input_ids).pooler_output
        return self.text_projection(pooled)


def cosine_rows(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    a = a.astype(np.float64)
    b = b.astype(np.float64)
    return (a * b).sum(-1) / (np.linalg.norm(a, axis=-1) * np.linalg.norm(b, axis=-1))


def export(model_id: str, out: Path, opset: int) -> None:
    repo, revision = MODELS[model_id]
    model = ClapModel.from_pretrained(repo, revision=revision).eval()
    processor = ClapProcessor.from_pretrained(repo, revision=revision)
    onnx_dir = out / "onnx"
    onnx_dir.mkdir(parents=True, exist_ok=True)

    audio = AudioEncoder(model).eval()
    text = TextEncoder(model).eval()
    rng = np.random.default_rng(0)
    dummy_wave = [(rng.standard_normal(48_000 * s) * 0.1).astype(np.float32) for s in (4, 10)]
    feats = processor.feature_extractor(dummy_wave, sampling_rate=48_000, return_tensors="pt")["input_features"]
    assert tuple(feats.shape[1:]) == (1, N_FRAMES, N_MELS), feats.shape
    ids = processor.tokenizer(["calm piano at night"], return_tensors="pt")["input_ids"]

    audio_path = onnx_dir / "audio_model.onnx"
    text_path = onnx_dir / "text_model.onnx"
    with torch.no_grad(), warnings.catch_warnings():
        warnings.simplefilter("ignore")
        torch.onnx.export(
            audio,
            (feats,),
            str(audio_path),
            input_names=["input_features"],
            output_names=["audio_embeds"],
            dynamic_axes={
                "input_features": {0: "audio_batch_size", 1: "num_channels", 2: "height", 3: "width"},
                "audio_embeds": {0: "batch_size"},
            },
            opset_version=opset,
            do_constant_folding=True,
            dynamo=False,
        )
        torch.onnx.export(
            text,
            (ids,),
            str(text_path),
            input_names=["input_ids"],
            output_names=["text_embeds"],
            dynamic_axes={"input_ids": {0: "batch_size", 1: "sequence_length"}, "text_embeds": {0: "batch_size"}},
            opset_version=opset,
            do_constant_folding=True,
            dynamo=False,
        )
    for p in (audio_path, text_path):
        onnx.checker.check_model(str(p))

    # Quick self-check on inputs that differ from the trace inputs (batch 3, other sequence length).
    feats3 = processor.feature_extractor(
        [(rng.standard_normal(48_000 * s) * 0.1).astype(np.float32) for s in (1, 7, 10)],
        sampling_rate=48_000,
        return_tensors="pt",
    )["input_features"]
    ids2 = processor.tokenizer(["dark ambient drone with distant thunder and rain"], return_tensors="pt")["input_ids"]
    with torch.no_grad():
        ref_a = audio(feats3).numpy()
        ref_t = text(ids2).numpy()
    sa = ort.InferenceSession(str(audio_path), providers=["CPUExecutionProvider"])
    st = ort.InferenceSession(str(text_path), providers=["CPUExecutionProvider"])
    got_a = sa.run(None, {"input_features": feats3.numpy()})[0]
    got_t = st.run(None, {"input_ids": ids2.numpy()})[0]
    ca, ct = cosine_rows(ref_a, got_a), cosine_rows(ref_t, got_t)
    print(f"self-check audio cos {ca.min():.7f} (batch {len(ca)}), text cos {ct.min():.7f}")
    if ca.min() < 0.9999 or ct.min() < 0.9999:
        raise SystemExit("ONNX export does not match PyTorch")

    for name in ("tokenizer.json", "preprocessor_config.json"):
        shutil.copyfile(hf_hub_download(repo, name, revision=revision), out / name)

    # Licence from the model card front matter at the pinned revision (works offline from the HF cache).
    license_id = ModelCard.load(Path(hf_hub_download(repo, "README.md", revision=revision))).data.license
    if not license_id:
        raise SystemExit(f"{repo}@{revision}: no licence in the model card metadata")

    files = []
    for rel in ("onnx/audio_model.onnx", "onnx/text_model.onnx", "tokenizer.json", "preprocessor_config.json"):
        p = out / rel
        files.append({"file": rel, "sha256": sha256_file(p), "size": p.stat().st_size})
        print(f"{rel}: {p.stat().st_size} bytes, sha256 {files[-1]['sha256']}")
    write_json(
        out / "MANIFEST.json",
        {
            "repo": repo,
            "revision": revision,
            "license": license_id,
            "exporter": f"torch.onnx.export (TorchScript, dynamo=False), torch {torch.__version__}",
            "opset": opset,
            "outputs": "projection outputs, not L2-normalised",
            "files": files,
            "note": "Export is deterministic in content but not guaranteed byte-identical across torch/onnx versions.",
        },
    )


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--model", choices=sorted(MODELS), default="larger_clap_general")
    ap.add_argument("--out", type=Path, default=None)
    ap.add_argument("--opset", type=int, default=DEFAULT_OPSET)
    args = ap.parse_args()
    out = args.out or models_dir() / args.model
    export(args.model, out, args.opset)
    print(f"exported to {out}")


if __name__ == "__main__":
    main()
