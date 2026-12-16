"""Download the published Xenova/clap-htsat-unfused ONNX files (read-only) and record revision, SHA-256 and size.

Usage:  python -m uv run python fetch_xenova.py [--out DIR]

Default output dir: <models_dir>/xenova-clap-htsat-unfused/ (see vc_common.models_dir; outside git).
Writes MANIFEST.json next to the files. The SHA-256 of every LFS file is checked against the Hub's LFS pointer.
"""

from __future__ import annotations

import argparse
import shutil
from pathlib import Path

from huggingface_hub import HfApi, hf_hub_download

from vc_common import XENOVA_REPO, XENOVA_REVISION, models_dir, sha256_file, write_json

FILES = [
    "onnx/audio_model.onnx",
    "onnx/text_model.onnx",
    "tokenizer.json",
    "preprocessor_config.json",
]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=models_dir() / "xenova-clap-htsat-unfused")
    args = ap.parse_args()
    out: Path = args.out
    out.mkdir(parents=True, exist_ok=True)

    info = HfApi().model_info(XENOVA_REPO, revision=XENOVA_REVISION, files_metadata=True)
    lfs = {s.rfilename: s.lfs.sha256 for s in info.siblings if s.lfs}

    entries = []
    for name in FILES:
        cached = Path(hf_hub_download(XENOVA_REPO, name, revision=XENOVA_REVISION))
        dest = out / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        if not dest.exists() or dest.stat().st_size != cached.stat().st_size:
            shutil.copyfile(cached, dest)
        digest = sha256_file(dest)
        if name in lfs and lfs[name] != digest:
            raise SystemExit(f"SHA-256 mismatch for {name}: hub {lfs[name]} vs local {digest}")
        entries.append(
            {
                "file": name,
                "url": f"https://huggingface.co/{XENOVA_REPO}/resolve/{XENOVA_REVISION}/{name}",
                "sha256": digest,
                "size": dest.stat().st_size,
            }
        )
        print(f"{name}: {dest.stat().st_size} bytes, sha256 {digest}")

    write_json(
        out / "MANIFEST.json",
        {"repo": XENOVA_REPO, "revision": XENOVA_REVISION, "files": entries},
    )
    print(f"wrote {out / 'MANIFEST.json'}")


if __name__ == "__main__":
    main()
