# Test vectors for `vc-core::audio`

Tiny synthetic clips created for VC-06 (no third-party audio, nothing to license): 1.0 s, a 440 Hz sine on the left
channel and a 660 Hz sine on the right, tagged `title=TestTitle`, `artist=TestArtist`, `album=TestAlbum`, `BPM=120`.

| File | Encoder / settings |
|---|---|
| `tone.wav` | ffmpeg `pcm_s16le`, 44.1 kHz stereo |
| `tone.flac` | ffmpeg `flac`, 44.1 kHz stereo |
| `tone.mp3` | ffmpeg `libmp3lame` 64 kbit/s, 44.1 kHz stereo |
| `tone.ogg` | ffmpeg `libvorbis` `-q:a 1`, 44.1 kHz stereo |
| `tone_aac.m4a` | ffmpeg `aac` 64 kbit/s, 44.1 kHz stereo |
| `tone_alac.m4a` | ffmpeg `alac`, 44.1 kHz stereo |
| `tone.aiff` | ffmpeg `pcm_s16be`, 22.05 kHz stereo (exercises 22.05 -> 48 kHz resampling) |

Regenerate (ffmpeg 9.1):

```sh
SRC="-f lavfi -i sine=frequency=440:duration=1:sample_rate=44100 -f lavfi -i sine=frequency=660:duration=1:sample_rate=44100 -filter_complex [0:a][1:a]amerge=inputs=2 -ac 2"
M="-metadata title=TestTitle -metadata artist=TestArtist -metadata album=TestAlbum -metadata TBPM=120 -metadata BPM=120"
ffmpeg -y $SRC -c:a flac $M tone.flac   # likewise for the other codecs above
```
