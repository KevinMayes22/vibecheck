# VibeCheck user guide

The practical side of VibeCheck. The overview and the reason it exists are in the [README](../README.md).

- [Install](#install)
- [First run: the model](#first-run-the-model)
- [Adding folders](#adding-folders)
- [External drives](#external-drives)
- [Searching](#searching)
- [Results, versions, takes and packs](#results-versions-takes-and-packs)
- [Playing, dragging and keeping tracks](#playing-dragging-and-keeping-tracks)
- [Shortlist](#shortlist)
- [Settings](#settings)
- [Data, privacy and where things live](#data-privacy-and-where-things-live)
- [Logs for bug reports](#logs-for-bug-reports)
- [Upgrades](#upgrades)
- [Uninstall](#uninstall)
- [Troubleshooting](#troubleshooting)
- [Not in this build yet](#not-in-this-build-yet)

## Install

VibeCheck needs Windows 11 (64-bit).

1. Download the installer from [Releases](https://github.com/KevinMayes22/vibecheck/releases).
2. Run it. The installer is **not code-signed**, so Windows SmartScreen shows "Windows protected your PC". Click **More info**, then **Run anyway**.
3. The installer does not ask for admin rights. It installs per user to `%LOCALAPPDATA%\Programs\VibeCheck`, adds Start menu shortcuts, and installs the Microsoft WebView2 runtime if it is missing.
4. The third-party licence notices install as `THIRD-PARTY-NOTICES.txt` beside `VibeCheck.exe`. Settings → About opens them.

## First run: the model

On first launch the Setup screen lists the four files the search model needs, with their size and status:

| Part | What it is |
|---|---|
| Audio encoder | ONNX model that turns audio windows into vectors |
| Text encoder | ONNX model that turns your query into a vector |
| Tokenizer | Text tokenizer files |
| Audio preprocessor settings | Settings for the audio front end |

Click **Download missing models (≈ 621 MB)**. Nothing is downloaded before you click.

- Files come directly from Hugging Face (`Xenova/clap-htsat-unfused`), and each one is checked against its SHA-256 before it is used.
- Downloads resume if interrupted and can be cancelled.
- No account or token is needed. An optional Hugging Face token can be set in Settings; it is stored in Windows Credential Manager and sent only to huggingface.co.
- Already have the files (for example on a second PC, or offline)? Use **Import from file…**.
- A file that fails its check shows **Corrupt**. Click it to download again.

Settings → Models shows the same parts, the storage folder, and **Open folder**, **Download missing** and **Import from file…** buttons.

## Adding folders

1. In the sidebar, click the folder-plus icon button (tooltip **Add Music Folder**), or use **Add music folder…** on the first-run screen, and pick a folder with the native dialog.
2. VibeCheck scans it. Progress shows in the sidebar, and you can keep using search while it runs.

Rules for overlapping folders:

- Adding a folder **inside** a folder you already added is refused ("already covered by …").
- Adding a folder that **contains** existing folders absorbs them. Their existing index is kept, so nothing is re-embedded.

Scans run one at a time. Others queue. Cancel stops after the file in progress. Closing VibeCheck mid-scan is safe: each track is saved as soon as it finishes, so the next scan resumes cheaply.

**Scan errors** (sidebar → Scan errors) lists files that could not be used: corrupt or empty audio, encrypted zip entries, and zips nested more than one level deep. Junk files such as `__MACOSX\`, `._*` and `.DS_Store`, and any non-audio file, are ignored silently.

Supported audio: WAV, MP3, FLAC, OGG, AIFF and M4A (AAC/ALAC). Archives: `.zip` only, including one level of zip inside a zip. `.7z` and `.rar` are not supported.

## External drives

- A folder on an external drive is recognised by the drive's own ID, not its letter. If the drive comes back as `F:` instead of `E:`, VibeCheck finds it.
- When a drive is disconnected, its tracks stay in the library, greyed out with a drive-offline icon. Searching still works. Playing one shows "Connect *{drive name}* to play".
- **Online only** in the search filters hides those tracks. It is off by default.
- VibeCheck never removes tracks from a drive that is offline.
- If a folder disappears from a drive that is connected, VibeCheck asks what to do before removing anything.
- The sidebar shows each drive's online or offline state.

**Reconnected drives rescan automatically.** When a drive comes back, its folders rescan about 5 seconds later, at most once every 2 minutes per folder. VibeCheck also rescans your folders when it starts. Both happen only while **Auto-rescan on start and drive connect** is on in Settings → Library (it is on by default); the same goes for catching up after a rules or model update. The one exception is a model update you accepted: its re-index goes on in the background either way. **Re-scan** on a folder still works at any time.

While a scan runs, the search page says how far it has got ("Indexing … checked N of about M tracks"). Search works meanwhile, and the results refresh every few seconds as tracks are added.

## Searching

1. Type a description of the sound, scene, instrument or mood. Press Enter.
2. Or click a preset chip: *Summery upbeat acoustic*, *Rainy day in a graveyard*, *Tense sci-fi synth pulse*, *Cozy lo-fi coffee shop*, *Epic orchestral boss battle*.

Each result row shows its rank, a play button, the name, a **Pack › Song** badge, its kind (Music or SFX), its duration and a **match pill**.

**Vibe Match %** is relative to the current list: the best result in the list is 100 %, the weakest is 0 %. Hover for the raw score. Compare results within one search, not across searches.

**Tips**

- Describe what you hear in plain words: *"lion roaring"*, *"cat purring up close"*, *"slow melancholic piano and strings"*. Your words are sent to the model as typed. Plain wording gave the best results in the [evaluation](EVAL.md).
- Use the **All / Music / SFX** toggle when you want only one kind.
- Use the filters for duration, folder, pack and tags. Tag text (artist, title, album) must match, not just rank higher.
- If the first list is not right, try a different wording. In the 20-query check, 9 of the 20 expected tracks appeared in the top 10, so more than one try is normal.
- **More like this** on a result finds tracks that sound like it.
- The **Caption template** setting wraps every query in a fixed sentence. It is off by default, and the evaluation found it worse, so leave it off.

## Results, versions, takes and packs

- **Songs:** a song's main mix is the only version that is searched. Its intensity and cut variants appear under **+N versions**. Each one plays and drags on its own.
- **Takes:** SFX files that differ only by a trailing letter or number (`Sword Combo A`–`E`, `Whoosh 01`–`08`) form one row, "Sword Combo (5 takes)". Every take is searched. The row ranks by its best take and plays that take first.
- **Packs:** a pack is the `.zip` a file came from, or the nearest folder named like `… Pack`. Filter by pack in the search filters.
- **Kind:** a file is SFX if a folder or zip above it is named `SFX`, `Sound FX` or `VO`. Otherwise it is Music if one is named `Music`, or if it is 30 seconds or longer. Name rules win over length. If a pack's name says neither, short tracks in it become SFX; click the pack half of the **Pack › Song** badge to set the whole pack to Music or SFX.

## Playing, dragging and keeping tracks

The bottom player has play and pause, previous and next through the results, seek, time, volume, and a star.

- **Best** (Jump to best window): playing a search result starts at the part that matched best; **Best** jumps back there.
- **Drag into your DAW or video editor:** grab the dashed handle on a row or in the player and drop it into the other app. Tracks inside zips are first copied to `%LOCALAPPDATA%\VibeCheck\dragout`.
- **Reveal in Explorer** opens the file's folder.
- **Extract to…** saves a permanent copy to a folder you choose.

Tracks inside a zip are extracted to a cache when you play, drag or reveal them. The cache keeps about 10 GB by default and removes the oldest files first. The limit is `extract_cache_limit_mb` in `settings.json`; there is no control for it in the app yet.

The first play from a nested zip prepares the inner zip. It shows "Preparing pack…" and can take about 10 seconds from a USB drive. Later plays from that pack are instant.

## Shortlist

Click the star on a result or in the player to add a track to your **Shortlist**. The sidebar shows the count. The shortlist is one flat list and is saved between sessions. Its rows work like search results: **+N versions** opens a song's versions, the arrow keys move through the list, Enter plays, and **Previous** and **Next** in the player walk the shortlist when you started playing from it. A shortlisted track starts at the best-matching part of your latest search, if there is one, otherwise at the start.

## Settings

- **Inference → Device:** *Automatic* (DirectML, falling back to CPU), *DirectML (GPU)*, or *CPU*. The active device shows under it ("Active: …"), with the reason if it fell back to CPU.
- **Caption template:** off by default. See [Searching](#searching).
- **Library → Auto-rescan on start and drive connect:** on by default. Turn it off to rescan only when you press **Re-scan**. See [External drives](#external-drives).
- **Models:** download, verify, import and update the model. See [First run: the model](#first-run-the-model).
- **Models → Open folder** opens the models folder.
- **Hugging Face token:** optional. Not needed for the current model.
- **About:** version, **Third-party notices** and **Open logs folder** (see [Logs for bug reports](#logs-for-bug-reports)).

## Data, privacy and where things live

VibeCheck has **no telemetry** and no accounts. Your audio, the vectors and your queries never leave your machine. The only network use is the model download you approve, plus any optional token traffic to huggingface.co.

VibeCheck **does not write to your music library.** It only reads your audio. It writes to these places:

| Location | Contents |
|---|---|
| `%LOCALAPPDATA%\VibeCheck\library.db` | Library index: file locations, pack and kind information, vectors, shortlist |
| `%LOCALAPPDATA%\VibeCheck\models\` | Model files |
| `%LOCALAPPDATA%\VibeCheck\logs\` | Log files |
| `%LOCALAPPDATA%\VibeCheck\extracted\` | Extract cache for tracks inside zips (capped) |
| `%LOCALAPPDATA%\VibeCheck\dragout\` | Copies made for drag-out |
| `%LOCALAPPDATA%\VibeCheck\spool\` | Temporary copies of nested zips during a scan, deleted afterwards |
| `%APPDATA%\VibeCheck\settings.json` | Settings only |
| Windows Credential Manager, entry `VibeCheck` | Optional Hugging Face token |

The only other place VibeCheck writes is the folder you pick in **Extract to…**.

To start over, quit VibeCheck and delete `%LOCALAPPDATA%\VibeCheck\library.db` (with its `-wal` and `-shm` files). Every folder then needs a full scan again.

## Logs for bug reports

Settings → About → **Open logs folder** opens `%LOCALAPPDATA%\VibeCheck\logs\` in Explorer (you can also paste that path into the Explorer address bar or Win+R). The current log is `vibecheck.log`. When it reaches 10 MB it rolls over to `vibecheck.log.1` and so on, keeping five files.

For a bug report, attach the newest `vibecheck.log` and note what you were doing. Logs never contain your Hugging Face token or the full contents of audio files. They **do** contain file paths and file names, so check them before you share them.

## Upgrades

- **Model updates:** when a new version uses a newer model, VibeCheck offers **Update** or **Later**. The old model keeps serving searches until the re-index finishes. Then VibeCheck switches over and deletes the old model's files. For a moment during the switch, a search can say the engine is still loading. Search again in a few seconds.
- **Re-check:** the first launch after an upgrade re-checks the whole library once: it reads each folder again and opens its zips, so any grouping changes apply. Nothing is re-embedded, so it is quicker than a first scan. With **Auto-rescan** turned off it waits until you press **Re-scan** on a folder.

## Uninstall

1. Windows Settings → **Apps → Installed apps → VibeCheck → Uninstall**, or run `%LOCALAPPDATA%\Programs\VibeCheck\uninstall.exe`.
2. The uninstaller removes the program, shortcuts and its registry entries.

**Your data is kept** unless you remove it. In the uninstaller, tick the **Delete app data** checkbox (or run the uninstaller with `/DELETEAPPDATA`) to remove the four folders below in one go. They are removed only on a real uninstall, never during an upgrade. The Credential Manager entry is not touched by the uninstaller. Otherwise delete the folders and the credential by hand:

- `%LOCALAPPDATA%\VibeCheck`
- `%APPDATA%\VibeCheck`
- `%LOCALAPPDATA%\uk.co.kmayes.vibecheck` (the WebView2 browser profile)
- `%APPDATA%\uk.co.kmayes.vibecheck`
- The `VibeCheck` entry in Windows Credential Manager, if you saved a token

The audio files in your music folders are never touched.

## Troubleshooting

| Symptom | What to do |
|---|---|
| SmartScreen says "Windows protected your PC" | **More info → Run anyway**. The installer is unsigned. |
| Search says the engine is loading | Wait a few seconds; the banner above the results says which step it is on. If it says the engine **could not start**, try **Try on the CPU** in the banner, or open the logs folder from it. |
| VibeCheck shows a box saying it could not open its library and closes | Another copy may be running, or the library file is locked or damaged. Close other copies and start again. The logs folder has the details. |
| Model download stopped or a file says **Corrupt** | Click the file to download it again. Downloads resume. Or use **Import from file…**. |
| A banner says it is running on the CPU | DirectML (the GPU path) could not start, so Automatic fell back. Searches and scans still work, only slower. Settings → Inference shows the reason. |
| Results are slow and the device says CPU | Settings → Inference shows the active device. *Automatic* falls back to CPU when DirectML cannot start. The log records the device the encoder loaded on. |
| A file is missing from results | Check **Scan errors** in the sidebar. Corrupt files, encrypted zip entries and zips nested more than one level are listed there. |
| Tracks are greyed out | Their drive is disconnected. Connect it. VibeCheck rescans it when it reconnects. |
| A track inside a pack takes a while to play | The first play from a nested zip prepares the pack. This is expected. |
| Drag-out does not work | Check the log and report it, saying which app you dropped into. |

## Not in this build yet

- Opt-in extraction of zips next to their originals, and `.7z` support. Later.
