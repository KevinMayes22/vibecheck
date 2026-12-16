# CLAP input features: the spec VC-04 implements

This is the exact behaviour of the reference pipeline used to build `fixtures/golden/` (`tools/golden.py`).
It was **verified, not just described**: `golden.py` contains an independent numpy implementation of steps 3–4 below
(`mel_reference`) and asserts it equals the HF `ClapFeatureExtractor` output for every golden window. The max abs
difference is **0.0 dB** on all 21 windows. The resampler in step 1 is asserted equal to `scipy.signal.resample_poly`
(max abs diff ≤ 6e-8).

Reference versions: transformers 5.20.2, torch 2.14.1+cpu, onnxruntime 1.23.2, numpy 2.2.6, tokenizers 0.23.3,
ffmpeg 9.1 (gyan.dev full build). Both candidate models ship the **same** `preprocessor_config.json` (sha256
`9739f582…`), so one mel implementation and one set of golden mels serve both.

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

## 2. Windows (PLAN section 4) and how each one is fed

Let `n` be the 48 kHz mono length.
- `n <= 720000` (≤ 15 s): one window, the whole clip, `start = 0`.
- Otherwise: full 10 s windows at `start = k * 480000` for `k = 0 .. (n - 480000) / 480000` (integer division). A
  trailing remainder shorter than 10 s is **dropped**. Cap 24: `golden.py` keeps `round(linspace(0, count-1, 24))`
  of the stride positions. No fixture reaches the cap, so the golden files do not pin the cap rule. **VC-06 owns the
  tail and cap rules.** If it chooses differently (for example, a final window aligned to the track end), the golden
  files do not need to change: every window records its own `start`/`length`, and the `synthetic:*_tail_5s` case
  already covers a short tail fed through repeatpad.

Each window's samples `w` (float32) go to the extractor as follows (`extractor_path` in `index.json`):

| Window length | Path | What happens |
|---|---|---|
| `len(w) == 480000` | `exact` | Used as is. Every > 15 s window takes this path, so **no randomness, padding or cropping**. |
| `len(w) < 480000` | `repeatpad` | `w = tile(w, 480000 // len(w))`, then right-pad with **zeros** to 480000. Examples: 6 s (288000) → `480000 // 288000 = 1` copy + 192000 zeros (no partial repeat); 0.7 s (33600) → 14 copies + 9600 zeros. |
| `480000 < len(w) <= 720000` (10–15 s clip) | `head_crop` | HF `rand_trunc` would crop at `np.random.randint(0, len-480000+1)`: **random**. To be deterministic we take `w[0:480000]` (the head) before calling the extractor. Rust must do the same. Golden case `synthetic:ambient_pad_20s_head_12s` checks this: its mel equals the mel of `ambient_pad_20s_mono_48k_16bit#0`. |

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
  post-processor. The ids are identical for all three files (laion unfused, Xenova, larger_clap_music: same JSON
  content, only formatting differs). `golden.py` checks that the `tokenizers` library gives the same ids as the HF
  tokenizer for all 20 golden texts, including accents, curly quotes, an em dash and an emoji.
- The reference applies **no padding and no truncation**. The ONNX text graph has **only `input_ids`** (no
  `attention_mask`), so the model always sees an all-ones mask. Pad tokens would therefore change the result, so run
  each query unpadded: batch of 1, or batch only equal-length sequences. Position ids are derived inside the graph
  from `input_ids != 1` (RoBERTa padding idx 1), starting at 2. `max_position_embeddings = 514` limits input to
  **512 tokens including specials**. Truncate longer queries yourself; no golden case covers this.
- Template (PLAN section 4, tuned later in VC-11): `This is a piece of music that sounds like: {query}`. Golden texts
  include each query raw and templated.

## 5. Encoders and outputs

`onnx/audio_model.onnx`: `input_features` f32 `[audio_batch_size, num_channels, height, width]` (feed `[B,1,1001,64]`)
→ `audio_embeds` f32 `[batch_size, 512]`. `onnx/text_model.onnx`: `input_ids` i64 `[batch_size, sequence_length]` →
`text_embeds` f32 `[batch_size, 512]`. Outputs are **projection outputs, not L2-normalised** (raw norms: unfused
≈ 3.8–5.5, larger_clap_music ≈ 0.39–0.47). **L2-normalise** before cosine or storage. The golden embeddings are
normalised. Inside the audio graph, the 1001×64 mel is bicubically resized (align_corners) to 1024×64; that is
graph-internal (ONNX `Resize`, cubic coefficient -0.75), so the input is always exactly 1001×64.

| Model | ONNX source | Opset | Notes |
|---|---|---|---|
| clap-htsat-unfused | `Xenova/clap-htsat-unfused` @ `c28f2883…`, published (`fetch_xenova.py`) | audio 11, text 14 | 117.5 MB + 501.5 MB |
| larger_clap_music | `laion/larger_clap_music` @ `a0b4534a…`, exported by `export_onnx.py` | 17 | TorchScript exporter, constant folding, 275.9 MB + 501.0 MB |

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
5. **Head crop** replaces HF's random crop for 10–15 s clips (see section 2). A test against an *unpatched* HF call on
   a 12 s clip would be random.
6. **DirectML**: `Resize` (bicubic) and the attention kernels may differ from CPU at about 1e-5 in the embedding. Use
   cosine, not max-abs.
7. **Over-range input** (> 1.0) must pass through unclamped. Clamping changes the mel of `orchestra_75s_*`.

## 7. Golden files (`fixtures/golden/`, 18.2 MB, regenerated byte-identically by `golden.py`)

| Path | Content |
|---|---|
| `index.json` | Generator versions, model repos/revisions + ONNX manifests (SHA-256, size), parity results, `fixtures[]` (native rate/channels/frames, 48 kHz length, peak, RMS, SHA-256 of the full 48 kHz float32 LE mono signal), `windows[]` (`index`, `id`, `source`, `start`, `length`, `start_s`, `extractor_path`, `fed_length`, optional `samples_file`/`mel_file`), `texts[]` (`index`, `kind` raw/templated, `query`, `text`, `input_ids`). |
| `samples/<win>.npy` | float32 `[length]`: the 48 kHz mono samples of that window **before** repeatpad/head crop. 10 windows (8 real + 2 synthetic) cover: 24-bit PCM, 16-bit FLAC, MP3 at 48 kHz (no resample), Vorbis, AAC/M4A, over-range MP3, resampled repeatpad, many-repeat repeatpad. |
| `mel/<win>.npy` | float32 `[1001, 64]`: the extractor output for that window (shared by both models). |
| `<model>/audio_embeds.npy` | float32 `[21, 512]`, L2-normalised, PyTorch `ClapModel.get_audio_features`, row = `windows[].index`. |
| `<model>/audio_embeds_onnx.npy` | Same from onnxruntime CPU, batch 21, normalised (Rust `ort` CPU should match this almost exactly). |
| `<model>/text_embeds.npy`, `text_embeds_onnx.npy` | float32 `[20, 512]`, row = `texts[].index`. |

Deviations from "save everything": mels and samples are stored for a 10-window subset to stay under 20 MB. The full
decoded audio of all 8 fixtures would be 33.6 MB. Every window still has embeddings, and every fixture has exact length
and checksum metadata. `synthetic:ambient_pad_20s_head_12s` has no own sample file: its samples are
`ambient_pad_20s_mono_48k_16bit_w0.npy` followed by the first 96000 samples of `..._w1.npy`, and its mel equals `..._w0`.

Measured on these files (`index.json` → `parity`):

| Model | ONNX vs PyTorch audio cos (min / mean) | text cos (min / mean) | batch 1 vs batch 21 |
|---|---|---|---|
| clap-htsat-unfused (Xenova ONNX vs laion PyTorch) | 0.99999999984 / 0.99999999997 | 0.99999999999 / 0.999999999998 | 1.0 |
| larger_clap_music (our ONNX vs laion PyTorch) | 0.9999999999987 / 0.9999999999993 | 0.9999999999998 / 0.9999999999998 | 1.0 |
| our re-export of clap-htsat-unfused vs Xenova (audio) | 0.9999999999999999 / 1.0 | — | — |

Suggested VC-04 tolerances: token ids exact; mel from `samples/*.npy` max abs ≤ 1e-3 dB; embedding cosine vs
`audio_embeds.npy` ≥ 0.99999 from golden mels and ≥ 0.9999 from golden samples; end to end (Rust decode + resample)
≥ 0.999 (the ticket target).

## 8. Model health: `laion/larger_clap_music` is broken as published

The HF conversion of `laion/larger_clap_music` (revision `a0b4534a…`, the only one) produces **collapsed embeddings**.
Every check above passes: weights load with 0 missing/unexpected keys and equal the checkpoint tensor-for-tensor, the
ONNX matches PyTorch, and transformers 4.46.3 gives the same numbers as 5.20.2. So the problem is the checkpoint, not
the export. `probe_models.py` (synthetic sine/noise/clicks/bass vs matching captions):

| Checkpoint | correct matches | text-audio cos | audio-audio off-diag mean | text-text off-diag mean |
|---|---|---|---|---|
| laion/clap-htsat-unfused | 4/4 | 0.005–0.666 | 0.43 | 0.64 |
| **laion/larger_clap_music** | **1/4** | **0.003–0.015** | **0.96** | **0.999** |
| laion/larger_clap_music_and_speech | 4/4 | 0.002–0.601 | 0.52 | 0.23 |
| laion/larger_clap_general | 4/4 | -0.024–0.430 | 0.46 | 0.17 |

On the golden fixtures, every templated query ranks the same window first. This is known publicly: mteb issue #5069
("laion/larger_clap_music returns near-constant text embeddings") and the model's HF discussion #2 (equal zero-shot
scores). The golden files for this model are still a valid **parity** reference: they faithfully reproduce the
published model. Whether to replace this PLAN section 3 candidate is a coordinator/owner decision. The two siblings
above are healthy. Converting the original LAION checkpoint is another option.
