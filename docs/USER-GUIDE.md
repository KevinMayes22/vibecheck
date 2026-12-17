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

1. Download the installer from [Releases](../../releases).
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
| Preprocessor config | Settings for the audio front end |

Click **Download missing models (≈620 MB)**. Nothing is downloaded before you click.

- Files come directly from Hugging Face (`Xenova/clap-htsat-unfused`), and each one is checked against its SHA-256 before it is used.
- Downloads resume if interrupted and can be cancelled.
- No account or token is needed. An optional Hugging Face token can be set in Settings; it is stored in Windows Credential Manager and sent only to huggingface.co.
- Already have the files (for example on a second PC, or offline)? Use **Import from file…**.
- A file that fails its check shows **Corrupt**. Click it to download again.

Settings → Models shows the same panel, plus the device and the storage folder.

## Adding folders

1. In the sidebar, choose **Add folder** and pick a folder with the native dialog.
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

**Reconnecting a drive does not rescan it yet.** Use **Re-scan** on the folder. Automatic rescans on start and on reconnect are planned (see [Not in this build yet](#not-in-this-build-yet)).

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
- **Kind:** a file is SFX if a folder or zip above it is named `SFX`, `Sound FX` or `VO`. Otherwise it is Music if one is named `Music`, or if it is 30 seconds or longer. Name rules win over length. A short stinger in a music pack can be marked SFX, so use the pack's kind override to correct a whole pack.

## Playing, dragging and keeping tracks

The bottom player has play and pause, previous and next through the results, seek, time, volume, and a star.

- **Seek to best window** jumps to the part of the track that matched your search.
- **Drag into your DAW or video editor:** grab the dashed handle on a row or in the player and drop it into the other app. Tracks inside zips are first copied to `%LOCALAPPDATA%\VibeCheck\dragout`.
- **Reveal in Explorer** opens the file's folder.
- **Extract to…** saves a permanent copy to a folder you choose.

Tracks inside a zip are extracted to a cache when you play, drag or reveal them. The cache keeps about 10 GB by default and removes the oldest files first. The limit is `extract_cache_limit_mb` in `settings.json`; there is no control for it in the app yet.

The first play from a nested zip prepares the inner zip. It shows "Preparing pack…" and can take about 10 seconds from a USB drive. Later plays from that pack are instant.

## Shortlist

Click the star on a result or in the player to add a track to your **Shortlist**. The sidebar shows the count. The shortlist is one flat list and is saved between sessions.

## Settings

- **Device:** *Auto* (DirectML, falling back to CPU), *DirectML only*, or *CPU only*. The active device is shown in the app.
- **Models:** download, verify, import and update the model. See [First run: the model](#first-run-the-model).
- **Hugging Face token:** optional. Not needed for the current model.
- **Caption template:** off by default. See [Searching](#searching).
- **Open logs folder**, **Open models folder**.
- **About:** version and third-party notices.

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

Settings → **Open logs folder** opens `%LOCALAPPDATA%\VibeCheck\logs\`. The current log is `vibecheck.log`. When it reaches 10 MB it rolls over to `vibecheck.log.1` and so on, keeping five files.

For a bug report, attach the newest `vibecheck.log` and note what you were doing. Logs never contain your Hugging Face token or the full contents of audio files. They **do** contain file paths and file names, so check them before you share them.

## Upgrades

- **Model updates:** when a new version uses a newer model, VibeCheck offers **Update** or **Later**. The old model keeps serving searches until the re-index finishes. Then VibeCheck switches over and deletes the old model's files. For a moment during the switch, a search can say the engine is still loading. Search again in a few seconds.
- **Grouping rules:** when an upgrade changes how files are grouped into songs, takes or packs, the first scan of each folder afterwards reads the folder again and opens its zips. Nothing is re-embedded, so it is quicker than a first scan.

## Uninstall

1. Windows Settings → **Apps → Installed apps → VibeCheck → Uninstall**, or run `%LOCALAPPDATA%\Programs\VibeCheck\uninstall.exe`.
2. The uninstaller removes the program, shortcuts and its registry entries.

**Your data is kept** unless you remove it yourself. To remove everything, delete these folders and the credential:

- `%LOCALAPPDATA%\VibeCheck`
- `%APPDATA%\VibeCheck`
- `%LOCALAPPDATA%\uk.co.kmayes.vibecheck` (the WebView2 browser profile)
- The `VibeCheck` entry in Windows Credential Manager, if you saved a token

**Known issue:** the uninstaller's **Delete app data** checkbox currently removes only the two `uk.co.kmayes.vibecheck` folders. It does not remove `%LOCALAPPDATA%\VibeCheck` or `%APPDATA%\VibeCheck`, so delete those by hand as above.

## Troubleshooting

| Symptom | What to do |
|---|---|
| SmartScreen says "Windows protected your PC" | **More info → Run anyway**. The installer is unsigned. |
| Search says the engine is loading | Wait a few seconds. If it persists, check Settings → Models and the logs. |
| Model download stopped or a file says **Corrupt** | Click the file to download it again. Downloads resume. Or use **Import from file…**. |
| Results are slow and the device says CPU | Settings → Device shows the active device. *Auto* falls back to CPU when DirectML cannot start. The log records the device the encoder loaded on. |
| A file is missing from results | Check **Scan errors** in the sidebar. Corrupt files, encrypted zip entries and zips nested more than one level are listed there. |
| Tracks are greyed out | Their drive is disconnected. Connect it. |
| A track inside a pack takes a while to play | The first play from a nested zip prepares the pack. This is expected. |
| Drag-out does not work | Check the log and report it. Drag-out was not covered by the installer smoke test. |

## Not in this build yet

- **Automatic rescan** on app start and when a drive reconnects. Planned. Until then, use **Re-scan**.
- Opt-in extraction of zips next to their originals, and `.7z` support. Later.
