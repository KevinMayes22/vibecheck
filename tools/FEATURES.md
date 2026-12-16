# CLAP input features: the spec VC-04 implements

This is the exact behaviour of the reference pipeline used to build `fixtures/golden/` (`tools/golden.py`).
It was **verified, not just described**: `golden.py` contains an independent numpy implementation of steps 3–4 below
(`mel_reference`) and asserts it equals the HF `ClapFeatureExtractor` output for every golden window. The max abs
difference is **0.0 dB** on all 22 windows. The resampler in step 1 is asserted equal to `scipy.signal.resample_poly`
(max abs diff ≤ 6e-8).

Reference versions: transformers 5.20.2, torch 2.14.1+cpu, onnxruntime 1.23.2, numpy 2.2.6, tokenizers 0.23.3,
ffmpeg 9.1 (gyan.dev full build). Both candidate models (PLAN section 3: `clap-htsat-unfused` and
`laion/larger_clap_general`) ship a byte-identical `preprocessor_config.json` (sha256 `9739f582…`, also identical for
Xenova and the dropped `larger_clap_music`), so one mel implementation and one set of golden mels serve both.

Config used by both models (from `preprocessor_config.json`):
`sampling_rate 48000, feature_size 64, fft_window_size 1024, hop_length 480, max_length_s 10 (nb_max_samples 480000),
frequency_min 50, frequency_max 14000, top_db null, truncation "rand_trunc", padding "repeatpad", padding_value 0.0`.
The class defaults (`truncation="fusion"`, `frequency_min=0`) are overridden by this file, so do not copy class defaults.

## 1. Decode, mono, resample to 48 kHz

| Step | Reference behaviour |
|---|---|
| Decode | `ffmpeg -i f -map 0:a:0 -f f32le -c:a pcm_f32le -` at the **native rate and channel count**. Float output, **no clamping**: `orchestra_75s_mono_44k1.mp3` peaks at 1.365 after resampling. Integer PCM maps to float as `x / 2^(bits-1)` (16-bit: /32768; 24-bit: /8388608). ffmpeg applies **gapless trimming**: MP3 encoder delay/padding (LAME/Xing tag), the AAC priming from the M4A edit list, and the Vorbis granule positions. Decoded frame counts are exact: 20 s → 882000 @ 44.1 kHz, 960000 @ 48 kHz, 75 s → 3307500. |
| Mono | `mean` over channels computed in float64: `(L + R) / 2`. |
| Resample | Only if rate ≠ 48000. A polyphase Kaiser-windowed sinc, identical to `scipy.signal.resample_poly(x, up, down, window=('kaiser', 5.0), padtype='constant')`, computed in float64 (spec below). |
| Output | Cast **once** to float32. This float32 array is what the extractor sees. |

### Resampler spec (float64)
```
g = gcd(48000, rate); up = 48000 / g; down = rate / g          # 44100 -> up 160, down 147
max_rate = max(up, down); f_c = 1 / max_rate; half_len = 10 * max_rate; N = 2*half_len + 1   # 44.1k: 3201 taps
m[k] = k - half_len,  k = 0..N-1
h[k] = f_c * sinc(f_c * m[k]) * kaiser(N, beta=5.0)[k]          # sinc(x) = sin(pi x)/(pi x), sinc(0) = 1
h /= sum(h)                                                    # unit DC gain
h *= up
kaiser(N, b)[k] = I0(b * sqrt(1 - (2k/(N-1) - 1)^2)) / I0(b)   # symmetric (numpy.kaiser); I0 = modified Bessel, order 0
n_out = ceil(n_in * up / down)
y[j] = sum over i with |j*down - i*up| <= half_len, 0 <= i < n_in  of  x[i] * h[j*down - i*up + half_len]
```
Samples outside `x` count as zero (no edge padding or reflection). The output is aligned: `y[j]` is at time `j/48000` s
(zero group delay). The golden fixtures are only 44.1 kHz and 48 kHz, but the formula covers any rate.

**Caveats for VC-04 (the formula is not safe as is for arbitrary input):**
- **Filter size explodes on odd rates.** `N = 20 * max(up, down) + 1` taps. 44.1 kHz gives 3201 taps, but a rate that
  shares few factors with 48000 gives a huge filter: 47999 Hz → `up = 48000, down = 47999` → **960 001 taps** (plus a
  phase table of the same size), and a prime rate such as 44101 Hz is just as bad. Guard it: cap `max(up, down)` (for
  example ≤ 1000, which covers 8k/11.025k/16k/22.05k/32k/44.1k/88.2k/96k/176.4k/192k) and, above the cap, approximate
  the ratio by a nearby rational `up/down` with a small denominator (the pitch/time error of the approximation is tiny,
  for example 47999 → 48000 is 21 ppm), or fall back to a fixed-size resampler. Record which path was used.
- **Zero-length input.** A file that decodes to 0 samples gives `n_out = 0`; repeatpad would then compute
  `480000 // 0` (division by zero). The decode step must turn an empty or all-dropped signal into a **decode error**
  (the file is skipped and reported), so no zero-length window ever reaches the extractor.

## 2. Windows (PLAN section 4, settled) and how each one is fed

The rule is **settled** in PLAN section 4 (coordinator ruling from the VC-06 review, 2026-12-16). It has two parts with
different owners:
- **VC-06 (`vc-core` audio windowing) produces the windows**: start and length in 48 kHz samples. A window is either
  a full 10 s window or a whole clip up to 15 s long (so it can be shorter *or longer* than 10 s).
- **VC-04 (model layer) fits each window to the 10 s model input** (`nb_max_samples = 480000` from
  `preprocessor_config.json`): exact, repeatpad or head crop (table below). VC-06 never pads or crops.

`golden.py` implements the two parts as `plan_windows` and `extractor_input`. `WINDOW_RULE` in `golden.py` states the
rule in words and `index.json` → `window_rule` records it, with `status: "settled"` and `cases`: hand-computed
`{n, windows: [[start, length], ...]}` edge cases that `golden.py` checks `plan_windows` against (useful as VC-06 and
VC-04 unit-test vectors).

### Window starts and lengths (VC-06)
Let `n` be the 48 kHz mono length (`n > 0`; section 1) and `W = 480000` (10 s).
1. `n <= 720000` (≤ 15 s): **one window = the whole clip**, `start = 0`, `length = n`.
2. `n > 720000`: full windows (`length = W`) on the 10 s grid while they fit: `start = k * 480000` for
   `k = 0 .. (n - W) / 480000` (integer division). Let `r = n - (last_start + W)` be the uncovered remainder.
   If `r >= 240000` (≥ 5 s), add **one more full window aligned to the track end**, `start = n - W` (it overlaps the
   previous window). Otherwise the remainder is **dropped**.
3. If step 2 gives **more than 24** windows (the end-aligned one counts), use instead exactly 24 full windows at
   `start_i = floor((n - W) * i / 23)`, `i = 0..23` (integer arithmetic; the first starts at 0, the last ends at `n`).

Every window of a clip longer than 15 s is exactly `W` samples. Examples (also in `cases`): 15 s → `[0, 720000)`;
15 s + 1 sample → `0` and `240001`; 20 s → `0, 480000`; 24.99998 s (remainder 239999) → `0, 480000`; 25 s → `0, 480000,
720000`; 75 s → `0, 10, …, 60 s` + `65 s`; 240 s → 24 grid windows (no cap); 245 s → 25 → capped.

On the golden fixtures: the 6 s and 8 s files are whole clips (repeatpad); the four 20 s files get two exact windows
each (remainder 0); `orchestra_75s_mono_44k1` gets 7 grid windows + the end-aligned window `#7` at 65 s
(`start 3120000`). No real fixture reaches the cap or a dropped remainder; `cases` cover them. The three synthetic
windows are cut-outs used as whole clips: `synthetic:orchestra_75s_tail_5s` (the last 5 s of the over-range MP3 as a
5 s clip → repeatpad), `synthetic:ambient_pad_20s_head_12s` (12 s clip → head crop) and
`synthetic:ambient_pad_20s_head_0.7s` (0.7 s clip → repeatpad, many repeats).

### Fitting a window to the model input (VC-04)
Each window's samples `w` (float32) go to the extractor as follows (`extractor_path`, `fed_offset`, `fed_length` in
`index.json`; `fed_offset` is always 0 under this rule):

| Window length | Path | What happens |
|---|---|---|
| `len(w) == 480000` | `exact` | Used as is. Every window of a > 15 s clip takes this path, so **no randomness, padding or cropping**. |
| `len(w) < 480000` | `repeatpad` | `w = tile(w, 480000 // len(w))`, then right-pad with **zeros** to 480000. Examples: 6 s (288000) → `480000 // 288000 = 1` copy + 192000 zeros (no partial repeat); 0.7 s (33600) → 14 copies + 9600 zeros. `len(w) == 0` must never get here (section 1, decode error). |
| `480000 < len(w) <= 720000` (10–15 s whole clip) | `head_crop` | **Head crop** `w[0 : 480000]`, done before calling the extractor. HF's `rand_trunc` would crop at `np.random.randint(0, len-480000+1)`, which is **random**; the extractor never sees more than 480000 samples here, so it never reaches that code. Rust does the same head crop. Golden case `synthetic:ambient_pad_20s_head_12s` (the first 12 s of the 20 s FLAC) encodes it: `golden.py` checks that its mel equals the mel of `ambient_pad_20s_mono_48k_16bit#0` (the 10 s window at the same start), and its `mel_file` points at that window's mel. |

`is_longer` (the extractor's second output) is ignored by both models (`enable_fusion = false`) and is **not** an input
of the ONNX graphs. The `fusion` truncation (random crops plus `is_longer` randomisation) is never used.

## 3. STFT → power → mel

For the 480000-sample float32 signal `x` (after step 2):
1. **Centre pad**: reflect-pad 512 samples on each side (`numpy.pad(mode="reflect")`, so the edge sample is not
   repeated: `[x3 x2 x1 | x0 x1 x2 ...]`) → 481024 samples, then convert to float64.
2. **Frames**: `1001 = 1 + (481024 - 1024) / 480`. Frame `t` = `padded[t*480 : t*480 + 1024]`, so it is centred on
   original sample `t*480`.
3. **Window**: periodic Hann, length 1024, float64: `win[n] = 0.5 - 0.5*cos(2*pi*n/1024)`, `n = 0..1023`
   (= `numpy.hanning(1025)[:-1]`). No dither, no pre-emphasis, no DC removal.
4. **FFT**: real FFT of length 1024 (no zero-padding) → 513 bins in float64, then **cast to complex64** (HF stores
   the STFT as complex64; this rounding is part of the reference).
5. **Power**: `|X|^2` computed in float64 from the complex64 values (`power = 2.0`).
6. **Mel**: `mel[t, m] = max(1e-10, sum_k power[t, k] * fb[k, m])`, in float64, with the slaney filterbank below.
7. **Log**: `db = 10 * log10(max(mel, 1e-10))`. Reference 1.0, `top_db = None` (no dynamic-range clipping), so the floor
   is exactly **-100 dB**. All-zero frames, for example the zero tail of `repeatpad`, give exactly -100.0.
8. Cast to **float32**. Layout `[time=1001, mel=64]`, row-major. Model input `input_features` is `[B, 1, 1001, 64]`.

No other normalisation happens in the extractor. Mean/variance normalisation is the model's own `BatchNorm2d(64)`,
which is inside the ONNX graph. Unlike LAION's original training code, HF does **not** quantise audio through int16.

### Mel filterbank: slaney scale, slaney (area) norm, 64 filters, 50–14000 Hz, `fb` shape `[513, 64]`
```
hz_to_mel(f) = 3f/200                                  if f < 1000
             = 15 + ln(f/1000) * 27/ln(6.4)            otherwise
mel_to_hz(m) = 200m/3                                  if m < 15
             = 1000 * exp(ln(6.4)/27 * (m - 15))       otherwise
fft_freqs[k]  = k * 24000/512,  k = 0..512             # linspace(0, sr//2, 513)
pts = linspace(hz_to_mel(50), hz_to_mel(14000), 66);  ff = mel_to_hz(pts)   # 66 edge frequencies, in Hz
fb[k, m] = max(0, min((fft_freqs[k] - ff[m]) / (ff[m+1] - ff[m]),
                      (ff[m+2] - fft_freqs[k]) / (ff[m+2] - ff[m+1])))  *  2 / (ff[m+2] - ff[m])
```
The triangles are linear in **Hz** (not in mel), and all values are float64. This is the librosa-compatible bank
(`mel_filters_slaney`). The HTK bank in the HF class is only used by `fusion`, so ignore it.

## 4. Text

- Tokenizer: the model's `tokenizer.json` (byte-level BPE, RoBERTa, `add_prefix_space = false`, case-sensitive). Use
  `tokenizers` `encode(text, add_special_tokens = true)`, which gives `<s>`=0 … `</s>`=2 through the RoBERTa
  post-processor. The ids are identical for every file (laion unfused, Xenova, larger_clap_general: Xenova's and
  larger_clap_general's are byte-identical, sha256 `dc239041…`; laion unfused differs only in formatting). `golden.py`
  checks that the `tokenizers` library gives the same ids as the HF tokenizer for all 20 golden texts, including
  accents, curly quotes, an em dash and an emoji.
- **Padding trap.** Both `tokenizer.json` files enable padding:
  `"padding": {"strategy": "BatchLongest", "pad_id": 1, "pad_token": "<pad>", ...}`. The ONNX text graph has **only
  `input_ids`** (no `attention_mask`), so the model always sees an all-ones mask and pad tokens **silently corrupt**
  the embedding of every shorter query in a batch (no error, just wrong vectors). In Rust, `Tokenizer::encode_batch`
  applies that padding. **VC-04: call `tokenizer.with_padding(None)` after loading, or only use single `encode`**
  (batch of 1, or batch only equal-length sequences). The reference applies no padding.
- **Truncation is `null`** in both files, so nothing limits the length. Position ids are derived inside the graph
  from `input_ids != 1` (RoBERTa padding idx 1), starting at 2, and `max_position_embeddings = 514` limits input to
  **512 tokens including specials**. **VC-04 must enforce the 512-token limit itself** (truncate, or reject with a
  clear error). Measured on both text graphs: 512 ids run; 513 fail in onnxruntime with `INVALID_ARGUMENT ... Gather
  node '/text_model/embeddings/position_embeddings/Gather' ... idx=514 must be within [-514,513]`. No golden case
  covers this.
- Template (PLAN section 4, tuned later in VC-11): `This is a piece of music that sounds like: {query}`. Golden texts
  include each query raw and templated.

## 5. Encoders and outputs

`onnx/audio_model.onnx`: `input_features` f32 `[audio_batch_size, num_channels, height, width]` (feed `[B,1,1001,64]`)
→ `audio_embeds` f32 `[batch_size, 512]`. `onnx/text_model.onnx`: `input_ids` i64 `[batch_size, sequence_length]` →
`text_embeds` f32 `[batch_size, 512]`. Outputs are **projection outputs, not L2-normalised** (raw norms: unfused
≈ 3.8–5.5, larger_clap_general ≈ 6.5–10.1). **L2-normalise** before cosine or storage. The golden embeddings are
normalised. Inside the audio graph, the 1001×64 mel is bicubically resized (align_corners) to 1024×64; that is
graph-internal (ONNX `Resize`, cubic coefficient -0.75), so the input is always exactly 1001×64.

| Model | ONNX source | Opset | Notes |
|---|---|---|---|
| clap-htsat-unfused | `Xenova/clap-htsat-unfused` @ `c28f2883…`, published (`fetch_xenova.py`); PyTorch reference `laion/clap-htsat-unfused` @ `8fa0f1c6…` | audio 11, text 14 | 117.5 MB + 501.5 MB |
| larger_clap_general | `laion/larger_clap_general` @ `ada0c23a…` (latest; weights uploaded in `bd550275…`), exported by `export_onnx.py` | 17 | TorchScript exporter, constant folding. audio 279 977 921 B (sha256 `0f376daf…`), text 501 431 430 B (`4044d0cc…`). Two exports gave identical SHA-256s. |

`larger_clap_general` facts (model card + `config.json` at the pinned revision): licence **Apache-2.0** (model card
front matter `license: apache-2.0` and Hub tag; `export_onnx.py` records it in `MANIFEST.json`). Unfused: `config.json`
has no `enable_fusion`, so the `ClapAudioConfig` default **False** applies (`golden.py` asserts it on the loaded model).
`projection_dim` **512** (asserted). Audio HTSAT `hidden_size 1024`, `depths [2,2,12,2]`, `patch_embeds_hidden_size 128`
(unfused: 768, `[2,2,6,2]`, 96); text RoBERTa as unfused. `preprocessor_config.json` and `tokenizer.json` are
byte-identical to Xenova's (top of this file, section 4), so `mel/` stays shared.

## 6. Things that are hard to reproduce bit-exactly in Rust

1. **Lossy decoders** (MP3/AAC/Vorbis): symphonia and ffmpeg are different float decoders and will not be
   bit-identical. More important is **sample alignment**. ffmpeg trims the MP3 encoder delay/padding and the AAC priming
   (1024 samples, M4A edit list). Symphonia only does MP3 gapless trimming when `FormatOptions { enable_gapless: true }`
   is set (it is off by default). Its handling of the M4A edit list must be verified. Compare decoded lengths with
   `fixtures[].native_frames` in `index.json` (exact). A 1105-sample shift moves every window by 23 ms. Test decoding
   with `samples/*.npy` and `fixtures[].sha256_48k_f32le`. Test the mel from `samples/*.npy`, so it is independent of
   decoding.
2. **Resampler**: the spec is exact, but Rust's float64 summation order differs → ±1 ulp after the float32 cast. Any
   other resampler (rubato, soxr) differs by much more in the time domain. Above 14 kHz that difference is invisible to
   the mel, but passband ripple and phase still show up as small mel differences. Measure the embedding cosine if you
   deviate.
3. **FFT**: pocketfft (numpy) and rustfft differ in rounding at about 1e-16 relative. The complex64 cast in step 4
   absorbs most of it. Expect ≤ 1 ulp-level mel differences, plus `log10` rounding. A mel tolerance of ~1e-3 dB max abs
   is generous. Keep the complex64 rounding, or document its (tiny) removal.
4. **Float64 internals**: padding, framing, windowing, FFT, power, the mel matmul and the log all run in float64. Only
   the input (float32), the STFT storage (complex64) and the output (float32) are single precision. Doing everything in
   f32 adds about 1e-4–1e-3 dB error. That is probably fine for embeddings, but it breaks a tight mel test.
5. **Head crop** replaces HF's random crop for 10–15 s clips (see section 2). A test against an
   *unpatched* HF call on a 12 s clip would be random.
6. **DirectML**: `Resize` (bicubic) and the attention kernels may differ from CPU at about 1e-5 in the embedding. Use
   cosine, not max-abs.
7. **Over-range input** (> 1.0) must pass through unclamped. Clamping changes the mel of `orchestra_75s_*`.

## 7. Golden files (`fixtures/golden/`, 19.66 MB, regenerated byte-identically by `golden.py`)

| Path | Content |
|---|---|
| `index.json` | Generator versions, model repos/revisions + ONNX manifests (SHA-256, size), parity results, `fixtures[]` (native rate/channels/frames, 48 kHz length, peak, RMS, SHA-256 of the full 48 kHz float32 LE mono signal), `window_rule` (section 2, with `cases`), `windows[]` (`index`, `id`, `source`, `start`, `length`, `start_s`, `extractor_path`, `fed_offset`, `fed_length`, optional `samples_file`, `mel_file`, `samples_pieces`), `texts[]` (`index`, `kind` raw/templated, `query`, `text`, `input_ids`). |
| `samples/<win>.npy` | float32 `[length]`: the 48 kHz mono samples of that window **before** repeatpad/head crop. 11 windows (9 real + 2 synthetic) cover: 24-bit PCM, 16-bit FLAC, AIFF (big-endian 16-bit) + resample, MP3 at 48 kHz (no resample), Vorbis, AAC/M4A, over-range MP3 (window 0 and the 5 s whole-clip repeatpad case), resampled repeatpad, many-repeat repeatpad. |
| `mel/<win>.npy` | float32 `[1001, 64]`: the extractor output for that window (shared by both models). A window whose mel is byte-identical to one already stored points at that file (`synthetic:ambient_pad_20s_head_12s` → `ambient_pad_20s_mono_48k_16bit_w0.npy`). |
| `<model>/audio_embeds.npy` | float32 `[22, 512]`, L2-normalised, PyTorch `ClapModel.get_audio_features`, row = `windows[].index`. |
| `<model>/audio_embeds_onnx.npy` | Same from onnxruntime CPU, batch 22, normalised (Rust `ort` CPU should match this almost exactly). |
| `<model>/text_embeds.npy`, `text_embeds_onnx.npy` | float32 `[20, 512]`, row = `texts[].index`. |

Deviations from "save everything": mels and samples are stored for an 11-window subset to stay under 20 MB
(`golden.py` fails if the directory reaches 20 000 000 bytes). The full decoded audio of all 8 fixtures would be
33.6 MB. Every window still has embeddings, and every fixture has exact length and checksum metadata. Windows
without stored samples/mel are the redundant extra exact windows of the same files: the second window of
`dark_alley_20s`, `orchestra_20s` and `synth_hiphop_20s_stereo_48k`, and windows `#1`–`#7` of `orchestra_75s` (including
the end-aligned `#7`; recompute its input from the decoded file, `start 3120000`). `index.json` → `windows[]`
records what is stored per window (`samples_file`, `mel_file`, `samples_pieces`).
`synthetic:ambient_pad_20s_head_12s` has no own sample file: `samples_pieces` lists them
(`ambient_pad_20s_mono_48k_16bit_w0.npy` followed by the first 96000 samples of `..._w1.npy`).

Measured on these files (`index.json` → `parity`):

| Model | ONNX vs PyTorch audio cos (min / mean) | text cos (min / mean) | batch 1 vs batch 22 |
|---|---|---|---|
| clap-htsat-unfused (Xenova ONNX vs laion PyTorch) | 0.99999999984 / 0.99999999997 | 0.99999999999 / 0.999999999998 | 1.0 |
| larger_clap_general (our ONNX vs laion PyTorch) | 0.99999999988 / 0.99999999998 | 0.999999999998 / 0.999999999999 | 1.0 |
| our re-export of clap-htsat-unfused vs Xenova (audio) | 0.9999999999999999 / 1.0 | — | — |

Suggested VC-04 tolerances: token ids exact; mel from `samples/*.npy` max abs ≤ 1e-3 dB; embedding cosine vs
`audio_embeds.npy` ≥ 0.99999 from golden mels and ≥ 0.9999 from golden samples; end to end (Rust decode + resample)
≥ 0.999 (the ticket target).

## 8. Model health: `laion/larger_clap_music` is broken as published (replaced by `larger_clap_general`)

The HF conversion of `laion/larger_clap_music` (revision `a0b4534a…`, the only one) produces **collapsed embeddings**.
Weights load with 0 missing/unexpected keys and equal the checkpoint tensor-for-tensor, its ONNX export matched
PyTorch (round 1 of this ticket), and transformers 4.46.3 gives the same numbers as 5.20.2. So the problem is the
checkpoint, not the export. It is known publicly: mteb issue #5069 ("laion/larger_clap_music returns near-constant text
embeddings") and the model's HF discussion #2 (equal zero-shot scores). On the round-1 goldens every templated query
ranked the same window first. **The owner replaced it with `laion/larger_clap_general` (PLAN section 3), so it is no
longer exported or in the goldens.** `probe_models.py` keeps it (pinned revision) as evidence.

`probe_models.py` (synthetic 440 Hz sine / white noise / 2 Hz clicks / 55 Hz bass vs matching captions; every revision
pinned in `vc_common.py`; run 2026-12-16):

| Checkpoint @ revision | correct matches | text-audio cos | audio-audio off-diag mean | text-text off-diag mean |
|---|---|---|---|---|
| laion/clap-htsat-unfused @ `8fa0f1c6` | 4/4 | 0.005–0.666 | 0.430 | 0.637 |
| laion/larger_clap_general @ `ada0c23a` | 4/4 | -0.024–0.430 | 0.464 | 0.168 |
| **laion/larger_clap_music @ `a0b4534a`** | **1/4** | **0.003–0.015** | **0.962** | **0.999** |
| laion/larger_clap_music_and_speech @ `195c3a3e` | 4/4 | 0.002–0.601 | 0.523 | 0.226 |

On the golden fixtures, `larger_clap_general`'s 10 templated queries pick 6 different top windows (unfused: 6 too;
`index.json` → `parity.<model>.templated_query_top_window`). Retrieval quality itself is VC-11's job.
