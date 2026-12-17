# VibeCheck

Local AI-powered mood search for giant folders of mystery audio files.

## The Problem

If you've ever bought a bundle of royalty-free music (or hoarded audio assets for games, videos, or side projects), you probably know the pain: hundreds or thousands of `.wav` and `.mp3` files sitting on an external hard drive with completely unhelpful names like `Track_04.wav`, `Final_Mix_v2.mp3`, or `Atmosphere_019.ogg`.

Finding something that fits a specific mood usually means manually clicking through tracks one by one until your ears glaze over.

## The Solution

**VibeCheck** lets a local AI model actually *listen* to your audio library so you can search it with plain English instead of guessing from filenames.

Point it at a folder on your drive, let it index the tracks locally, and then search with prompts like:

- *"summery upbeat acoustic tune"*
- *"rainy day in a graveyard"*
- *"tense cinematic synth build-up"*
- *"cheesy 80s arcade vibe"*

Everything runs on your own machine—nothing gets uploaded to the cloud, and you don't need any API keys or subscriptions.

## How It Works

1. **First-run setup:** VibeCheck asks before downloading anything. It fetches the CLAP audio-text model (`Xenova/clap-htsat-unfused`, about 620 MB) from Hugging Face, checks each file's SHA-256, and is then ready. No account or token is needed.
2. **Local indexing:** VibeCheck walks your selected folders and reads the audio, including audio inside `.zip` packs (and one level of zip inside a zip). Each track is cut into 10-second windows (up to 24, spread across longer tracks; clips up to 15 seconds are used whole), and the model turns each window into a vector.
3. **Fast searching:** Vectors and file locations are stored in a local SQLite database in `%LOCALAPPDATA%\VibeCheck`, not on your drive. Search runs against an index held in memory, so it never opens your audio files.
4. **Built-in playback:** Click any result to audition it straight from the app's bottom player bar. The player jumps to the window that matched best.

Re-scans skip what hasn't changed: loose files by size and modification time, and zips are not even opened when their size and modification time are unchanged. Identical audio is embedded once, however many folders it sits in.

## Features

- Natural-language search, with preset chips (*Summery upbeat acoustic*, *Rainy day in a graveyard*, …).
- **Music / SFX** kinds, detected from folder and pack names and duration, with a per-pack override. Takes such as `Sword Combo A`–`E` are grouped into one row.
- Intensity and cut variants of a song are attached to it as playable "versions".
- Vendor packs (`.zip` or `… Pack` folders) are shown as **Pack › Song** and can be filtered.
- Filters for duration, folder, pack, kind and tags (artist, title, album); "More like this" from any result.
- **Shortlist:** star anything to keep it in one persisted list.
- **Drag-out:** drag a result from the app straight into your DAW or video editor.
- External drives: tracks on a disconnected drive stay in the library, greyed out, play again when the drive is back, and rescan automatically when it reconnects. See the [user guide](docs/USER-GUIDE.md#external-drives).
- Windows 11 only (64-bit) for v1.

## Tech Stack

- **App shell:** Tauri v2
- **Engine:** Rust (`crates/vc-core`), no Python and no local server at runtime
- **Frontend:** React 19, TypeScript, Tailwind CSS, Zustand
- **Model:** `Xenova/clap-htsat-unfused` (CLAP) as ONNX, run with ONNX Runtime (`ort`) on **DirectML** (any DirectX 12 GPU), with CPU fallback
- **Audio decoding:** symphonia (WAV, MP3, FLAC, OGG, AIFF, M4A)
- **Index:** SQLite in WAL mode, in `%LOCALAPPDATA%\VibeCheck`

## Performance Notes

Measured on the owner's machine (RTX 5070 Laptop, 8 GB) against a 4 TB USB hard drive:

- **First scan** of 20,356 audio locations (about 10,000 unique files, 8,594 embedded): **about 20 minutes**. Nothing failed.
- **Re-scan with nothing changed:** about 3 seconds.
- **Search** over the loaded index: 4–6 ms per query.
- **Query wording:** on a 20-query check, typing the query as-is found the expected track in the top 10 for 9 of 20 queries. Wrapping it in a template found 3 of 20, so VibeCheck embeds your query as typed. The details are in [`docs/EVAL.md`](docs/EVAL.md).

Plain, specific wording works best: *"lion roaring"*, *"slow melancholic piano and strings"*, or a scene like *"rainy graveyard"*.

## Getting Started

### Use it

1. Download the installer from [Releases](https://github.com/KevinMayes22/vibecheck/releases) and run it. It is unsigned, so Windows SmartScreen shows a warning. Choose **More info → Run anyway**.
2. The app installs per user, with no admin rights, to `%LOCALAPPDATA%\Programs\VibeCheck`.
3. On first launch, approve the model download (about 620 MB). Or use **Import from file…** if you already have the files.
4. Add a folder, let the scan finish, and search.

The [user guide](docs/USER-GUIDE.md) covers each step in detail, plus troubleshooting, where your data lives, and how to uninstall.

### Develop it

**Prerequisites** (Windows 11, x64):

- Rust 1.97.1. `rust-toolchain.toml` pins it, so `rustup` installs it on first build.
- Visual Studio 2022 Build Tools with the **Desktop development with C++** workload (the MSVC linker, and the VC++ runtime files the release script copies).
- Node.js 24 and pnpm 11 (`packageManager` in `package.json`).
- WebView2 runtime (already part of Windows 11).
- Python 3.10–3.12 with `uv`, only for `tools/` (offline model export and parity fixtures). It is never shipped.

**Commands:**

```
pnpm install
pnpm tauri dev                         # run the app
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm build
pnpm test
scripts\release.ps1                    # gates, release build, bundled DLLs, NSIS installer
```

Model-dependent tests skip when no model is present. Put the model files in `<checkout>\models` or point `VC_MODELS_DIR` at them. `VC_REQUIRE_MODELS=1` makes a missing model a failure.

Dev builds use the same data folder as the installed app. To test with a clean profile, set `LOCALAPPDATA` and `APPDATA` to temporary folders before launching.

The app ignores the CLI's `windowing` meta key, so don't point `vc-cli scan` without `--db` at the app's database: it stamps that database with its own windowing. Pass `--db` to use a separate file.

**Layout:**

- `crates/vc-core`: engine library (no Tauri dependency), shared by the app and the CLI
- `crates/vc-cli`: developer harness (`scan`, `search`, `eval`). Not shipped.
- `src-tauri`: Tauri app shell (commands, events, settings, logs)
- `src`: React and TypeScript UI. It renders state and sends intents; all logic lives in Rust.
- `docs/PLAN.md`: settled design decisions. `docs/EVAL.md`: the model and query-template evaluation.
- `backlog/`: one Markdown file per ticket, and the builder workflow in `backlog/AGENT-BRIEF.md`.

## Licence

VibeCheck is MIT licensed. See [LICENSE](LICENSE). Third-party notices are installed beside the app as `THIRD-PARTY-NOTICES.txt` (also under Settings → About).

## Disclaimer / Use at Your Own Risk

VibeCheck is provided **"as is"**, with no warranties or guarantees of any kind. It is designed to only *read* your audio files and store its index separately in your OS app-data directory, so it shouldn't modify, rename, move, or delete anything in your music library.

That said, I take no responsibility for what this software does to your files, your drives, your GPU, or your sanity. Back up anything you care about before pointing new software at it.
