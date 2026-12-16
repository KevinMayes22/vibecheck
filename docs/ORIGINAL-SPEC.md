# VibeCheck — Local AI Semantic Audio Search & Library Browser

## 1. Project Overview

**VibeCheck** is a cross-platform desktop application built with **Tauri v2 (React + TypeScript)** and a **Python FastAPI** local backend engine. It allows creators, video editors, and game developers to point to large folders of local, royalty-free music (including external hard drives), index the raw audio waveforms locally using an audio-text embedding model (**LAION CLAP**), and search their entire library using natural-language mood and scene prompts (e.g., *"summery upbeat acoustic"*, *"rainy day in a graveyard"*).

### Core Goals

1. **Zero Cloud / 100% Local:** Audio never leaves the machine. All embeddings, SQLite indexes, and model weights live locally.
2. **Self-Bootstrapping Model Setup:** On first launch, VibeCheck automatically detects if the CLAP model weights are cached locally; if not, it guides the user through a one-click download and initialization screen with progress feedback.
3. **External Drive Friendly:** The SQLite vector index is stored on the internal OS drive (`app_data_dir`), allowing near-instant semantic search across tens of thousands of tracks without spinning up an external HDD until the user clicks play.
4. **Instant Auditioning:** Built-in persistent audio player with HTTP Range streaming so WAV, FLAC, MP3, and OGG files play and scrub immediately.

---

## 2. Tech Stack & Architecture

### Frontend (Tauri v2 + React)

* **Framework:** React 18+, TypeScript, Vite
* **Styling:** Tailwind CSS (dark-mode studio aesthetic) + Lucide Icons
* **Tauri Plugins:**
  * `@tauri-apps/plugin-dialog` — Native OS folder picker for selecting external HDD music directories.
  * `@tauri-apps/plugin-shell` — Spawning and terminating the Python FastAPI backend process cleanly on app launch/exit.

### Backend (Python FastAPI Sidecar / Local Server)

* **Server:** FastAPI + Uvicorn (running on a dynamic free localhost port or fixed port `127.0.0.1:48921`)
* **Audio & AI Stack:**
  * `torch` + `torchaudio` (with automatic CUDA/MPS detection and CPU fallback)
  * `transformers` (`ClapModel` and `ClapProcessor` using `laion/clap-htsat-unfused`)
  * `librosa` + `soundfile` (for reliable decoding of WAV, MP3, FLAC, OGG, M4A)
  * `numpy` (for fast vectorized cosine similarity search in memory)
* **Database:** Built-in `sqlite3` stored in the OS AppData directory (`~/.local/share/vibecheck/library.db` or `%APPDATA%\VibeCheck\library.db`).

### System Architecture Diagram

```text
┌──────────────────────────────────────────────────────────┐
│                  Tauri v2 Desktop Window                 │
│  ┌────────────────────────────────────────────────────┐  │
│  │           React + TypeScript + Tailwind UI         │  │
│  │  • First-Run Model Downloader / Setup Screen       │  │
│  │  • Folder Picker & SSE Scan Progress Bar           │  │
│  │  • Natural-Language Vibe Search Bar & Preset Chips │  │
│  │  • Results List + Persistent Bottom Audio Player   │  │
│  └─────────────────────────┬──────────────────────────┘  │
└────────────────────────────┼─────────────────────────────┘
                             │ HTTP / SSE / Range Audio
                             ▼
┌──────────────────────────────────────────────────────────┐
│             Python FastAPI Backend (Localhost)           │
│  • /health & /model/status  ──► Checks HF cache & GPU    │
│  • /model/setup (SSE)       ──► Downloads CLAP weights   │
│  • /scan (SSE)              ──► Multi-window audio embed │
│  • /search                  ──► Cosine similarity rank   │
│  • /audio                   ──► FileResponse w/ Range    │
└──────────────┬─────────────────────────────┬─────────────┘
               │                             │
               ▼                             ▼
┌────────────────────────────┐ ┌───────────────────────────┐
│   Internal Drive (NVMe)    │ │   External HDD / SSD      │
│ • SQLite DB (embeddings,   │ │ • Raw Music Library       │
│   metadata, file hashes)   │ │   (WAV, MP3, FLAC, OGG)   │
│ • HuggingFace Model Cache  │ │   (Read-only during scan) │
└────────────────────────────┘ └───────────────────────────┘
```

---

## 3. Repository Structure

```text
vibecheck/
├── PLAN.md
├── package.json
├── vite.config.ts
├── tsconfig.json
├── tailwind.config.js
├── src/                        # React Frontend
│   ├── main.tsx
│   ├── App.tsx
│   ├── types.ts
│   ├── api/
│   │   └── client.ts           # Typed wrapper for FastAPI endpoints & SSE
│   └── components/
│       ├── SetupScreen.tsx     # First-run CLAP model download & device check
│       ├── Sidebar.tsx         # Watched folders, library stats, re-scan trigger
│       ├── SearchBar.tsx       # Prompt input + clickable mood/scene chips
│       ├── TrackList.tsx       # Ranked matches with similarity % & metadata
│       └── AudioPlayer.tsx     # Sticky bottom player with seek bar & volume
├── src-tauri/                  # Tauri v2 Rust Shell
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   ├── capabilities/
│   │   └── default.json        # Dialog & shell permissions
│   └── src/
│       └── main.rs             # Spawns Python backend & kills child on exit
└── backend/                    # Python AI & Indexing Engine
    ├── pyproject.toml          # Or requirements.txt
    ├── main.py                 # FastAPI app & lifecycle management
    ├── model_manager.py        # CLAP loading, HF cache check, GPU/CPU selection
    ├── scanner.py              # Recursive folder walk, 3-window audio slicing
    ├── database.py             # SQLite schema, CRUD, fast numpy vector matrix
    └── audio_utils.py          # Audio loading, resampling (48kHz), hashing
```

---

## 4. Detailed Technical Specifications

### 4.1 Database Schema (`backend/database.py`)

Store the SQLite database inside the user's local AppData folder so searches are instantaneous even if the external drive is disconnected or asleep.

```sql
CREATE TABLE IF NOT EXISTS folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT UNIQUE NOT NULL,
    last_scanned TIMESTAMP
);

CREATE TABLE IF NOT EXISTS tracks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id INTEGER NOT NULL,
    file_path TEXT UNIQUE NOT NULL,
    file_name TEXT NOT NULL,
    parent_folder TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    mtime REAL NOT NULL,
    duration_sec REAL NOT NULL,
    sample_rate INTEGER,
    embedding BLOB NOT NULL,      -- Serialized float32 numpy array (512 dims = 2048 bytes)
    created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (folder_id) REFERENCES folders(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_tracks_folder ON tracks(folder_id);
```

* **Fast Incremental Re-scans:** Before decoding an audio file, check `(file_size, mtime)` against the database. If unchanged, skip re-embedding. If a file no longer exists on disk during a folder scan, prune its row from `tracks`.
* **In-Memory Search Cache:** On startup (and after any scan), load all `id`s and normalized `embedding` rows into a contiguous `(N, 512)` `float32` NumPy matrix in RAM. Searching 20,000 tracks via `matrix @ query_vector` takes `< 5 ms`.

### 4.2 Audio Embedding Strategy (`backend/scanner.py` & `model_manager.py`)

* **Model:** `laion/clap-htsat-unfused` (requires `48000 Hz` mono audio).
* **Device Selection:** Automatically pick `cuda` if `torch.cuda.is_available()`, `mps` if `torch.backends.mps.is_available()`, else `cpu`.
* **Multi-Window Sampling (Crucial for Full-Length Music):**
  * Full tracks often have quiet intros or outros that do not represent the main body of the song.
  * Load audio at 48kHz mono.
  * If duration $\le 15\text{s}$: embed the whole clip.
  * If duration $> 15\text{s}$: extract up to three **10-second windows** centered at **20%**, **50%**, and **80%** of the track's total duration.
  * Run batch inference on those windows to get their 512-dim embeddings, compute the mean vector, and L2-normalize the result (`vec / np.linalg.norm(vec)`).
* **Supported Extensions:** `.wav`, `.mp3`, `.flac`, `.ogg`, `.m4a`, `.aiff`, `.aac`.

### 4.3 FastAPI Endpoints (`backend/main.py`)

1. `GET /health`
   * Returns `{"status": "ok", "device": "cuda" | "mps" | "cpu"}`.
2. `GET /model/status`
   * Checks if `laion/clap-htsat-unfused` exists in the local Hugging Face cache (`try_to_load_from_cache` or `local_files_only=True`) and whether it is currently loaded into memory.
   * Returns `{"cached": bool, "loaded": bool, "model_name": "laion/clap-htsat-unfused", "device": str}`.
3. `POST /model/setup` (Server-Sent Events)
   * Downloads and initializes `ClapProcessor` and `ClapModel`, streaming status events (`{"stage": "downloading" | "loading" | "ready" | "error", "message": str}`) to the frontend.
4. `GET /folders` & `DELETE /folders/{id}`
   * Lists indexed root folders with track counts and removes a folder + its embeddings from SQLite.
5. `GET /scan?folder_path=...` (Server-Sent Events)
   * Registers the folder in SQLite, walks all subdirectories for audio files, skips unchanged files, embeds new/modified tracks, and streams JSON progress events:

     ```json
     {
       "status": "scanning",
       "current_file": "Dark_Cello_Theme.wav",
       "processed": 142,
       "total": 850,
       "skipped": 90,
       "errors": 0
     }
     ```
   * Refreshes the in-memory NumPy search matrix upon completion.
6. `POST /search`
   * Request body: `{"query": "rainy day in a graveyard", "top_k": 30, "folder_id": null}`
   * Encodes `query` via `ClapModel.get_text_features()`, L2-normalizes the text vector, computes dot products against all stored track vectors, and returns ranked results with a calibrated `match_score` (percentage).
7. `GET /audio?track_id={id}`
   * Looks up `file_path` in SQLite, verifies the file exists (returning a clear `404` if the external drive is unplugged), and serves it via Starlette/FastAPI `FileResponse` (which natively supports HTTP `Range` headers for instant seeking in `<audio>` elements).

### 4.4 Tauri v2 Process Lifecycle (`src-tauri/src/main.rs`)

* On startup, Tauri launches the Python FastAPI backend (`uvicorn main:app --host 127.0.0.1 --port 48921`) using the project's virtual environment (in dev mode) or bundled Python environment (in production).
* Register a window close / `RunEvent::Exit` handler in Rust to gracefully terminate the child Python process so no orphaned server remains running in the background.

---

## 5. UI / UX Design (`src/`)

1. **First-Run Setup Screen (`SetupScreen.tsx`):**
   * Displayed automatically if `/model/status` returns `loaded: false`.
   * If `cached: true`, shows a brief *"Warming up VibeCheck audio engine..."* spinner while loading weights into RAM/VRAM.
   * If `cached: false`, explains that VibeCheck needs to download the \~600MB CLAP audio-understanding model once, displays detected hardware acceleration (CUDA / Apple Silicon / CPU), and provides a **"Download & Initialize AI Engine"** button.
2. **Main Workspace:**
   * **Left Sidebar (`Sidebar.tsx`):**
     * **"Add Music Folder"** button (opens native Tauri folder dialog).
     * List of added folders (with visual indicator if an external drive path is currently offline/unplugged), track counts, and individual **Re-scan** / **Remove** buttons.
     * Live progress bar + current filename readout during active scans.
   * **Top Search Header (`SearchBar.tsx`):**
     * Large prompt input: *"Describe a mood, scene, or instrument (e.g., 'rainy day in a graveyard')..."*
     * Quick-test preset chips:
       * `Summery upbeat acoustic`
       * `Rainy day in a graveyard`
       * `Tense sci-fi synth pulse`
       * `Cozy lo-fi coffee shop`
       * `Epic orchestral boss battle`
   * **Results Table (`TrackList.tsx`):**
     * Displays rank, Play/Pause button, Track Name, Subfolder badge, Duration (`mm:ss`), and a visual Vibe Match % pill.
     * Clicking a row immediately loads and plays the track in the bottom player.
   * **Persistent Bottom Player (`AudioPlayer.tsx`):**
     * Play/Pause, Previous/Next result navigation, interactive seek scrubber, current time / total duration, volume slider, and a **"Reveal in Explorer/Finder"** button (`@tauri-apps/plugin-opener` / shell) so the user can drag the winning track straight into their video editor or DAW.

---

## 6. Step-by-Step Build & Verification Plan for Claude Code

Execute the build in the following order, verifying each stage before moving to the next:

### Phase 1: Python Backend Setup & Verification

1. Initialize `backend/` with `uv` (or `python -m venv .venv`) and install dependencies: `fastapi uvicorn[standard] transformers torch torchaudio librosa soundfile numpy`
2. Implement `database.py`, `audio_utils.py`, `model_manager.py`, `scanner.py`, and `main.py`.
3. Start the FastAPI server standalone and test:
   * `GET /model/status` and `POST /model/setup` (confirming `laion/clap-htsat-unfused` downloads and loads cleanly).
   * `GET /scan` against a test folder of audio files.
   * `POST /search` with contrasting prompts (`"upbeat happy"` vs `"dark sad"`) to verify cosine similarity rankings make intuitive sense.

### Phase 2: Tauri v2 + React Frontend Scaffolding

1. Scaffold Tauri v2 with React + TypeScript + Tailwind CSS (`npm create tauri-app@latest`).
2. Install `@tauri-apps/plugin-dialog` and `@tauri-apps/plugin-shell` (and `@tauri-apps/plugin-opener` for revealing files in Explorer/Finder).
3. Configure `src-tauri/capabilities/default.json` to allow folder dialog selection and shell execution.
4. Update `src-tauri/src/main.rs` to automatically spawn the FastAPI backend on startup and kill it cleanly when the app closes.

### Phase 3: UI Implementation & End-to-End Polish

1. Build `api/client.ts` with SSE listeners for `/model/setup` and `/scan`.
2. Build `SetupScreen.tsx`, `Sidebar.tsx`, `SearchBar.tsx`, `TrackList.tsx`, and `AudioPlayer.tsx`.
3. Handle edge cases cleanly:
   * External HDD unplugged when clicking play (show friendly toast notification instead of crashing).
   * Corrupt or unreadable audio files during scan (log error count, skip file, continue scanning).
   * Cancellation support for long scans on massive libraries.