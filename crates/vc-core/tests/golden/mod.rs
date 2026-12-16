//! Shared helpers for the golden parity tests: `fixtures/golden/index.json`, `.npy` files and the models directory.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;
use vc_core::audio::{AudioOptions, Resampler, TARGET_SAMPLE_RATE, analyze_file, decode_bytes};
use vc_core::model::{AudioEncoder, cosine};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

pub fn golden_dir() -> PathBuf {
    repo_root().join("fixtures").join("golden")
}

pub fn audio_fixtures_dir() -> PathBuf {
    repo_root().join("fixtures").join("audio")
}

/// `VC_MODELS_DIR`, else `<main checkout>/models` (a worktree's `.git` file points into the main `.git`), else
/// `<repo>/models`. Same rule as `tools/vc_common.py`.
pub fn models_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("VC_MODELS_DIR") {
        return PathBuf::from(dir);
    }
    let root = repo_root();
    let dot_git = root.join(".git");
    if dot_git.is_file()
        && let Ok(text) = std::fs::read_to_string(&dot_git)
        && let Some(gitdir) = text.trim().strip_prefix("gitdir:")
    {
        // <main>/.git/worktrees/<name>
        let gitdir = PathBuf::from(gitdir.trim());
        if let Some(main) = gitdir
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
        {
            return main.join("models");
        }
    }
    root.join("models")
}

/// Serialises the heavy model tests (each loads two ONNX graphs and spins up its own thread pool).
pub fn heavy_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Golden {
    pub index: Value,
}

impl Golden {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(golden_dir().join("index.json")).unwrap();
        Self {
            index: serde_json::from_str(&text).unwrap(),
        }
    }

    pub fn windows(&self) -> &Vec<Value> {
        self.index["windows"].as_array().unwrap()
    }

    pub fn texts(&self) -> &Vec<Value> {
        self.index["texts"].as_array().unwrap()
    }

    pub fn fixtures(&self) -> &Vec<Value> {
        self.index["fixtures"].as_array().unwrap()
    }

    pub fn model_names(&self) -> Vec<String> {
        self.index["models"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    /// Directory of the ONNX files of golden model `name`, if they are present locally.
    pub fn model_dir(&self, name: &str) -> Option<PathBuf> {
        let dir = models_dir().join(self.index["models"][name]["onnx_dir"].as_str().unwrap());
        let files = vc_core::model::ModelFiles::in_dir(&dir);
        if files.missing().is_empty() {
            Some(dir)
        } else {
            eprintln!(
                "SKIP: model {name} not present at {} (set VC_MODELS_DIR; see tools/README.md)",
                dir.display()
            );
            None
        }
    }

    /// `[n, 512]` golden embeddings of `model` (`kind`: audio_embeds, audio_embeds_onnx, text_embeds, ...).
    pub fn embeds(&self, model: &str, kind: &str) -> Npy {
        Npy::load(&golden_dir().join(model).join(format!("{kind}.npy")))
    }

    /// The stored 48 kHz samples of window `w` (`samples_file` or concatenated `samples_pieces`), if any.
    pub fn window_samples(&self, w: &Value) -> Option<Vec<f32>> {
        if let Some(f) = w.get("samples_file").and_then(Value::as_str) {
            return Some(Npy::load(&golden_dir().join(f)).data);
        }
        let pieces = w.get("samples_pieces")?.as_array()?;
        let mut out = Vec::new();
        for p in pieces {
            let data = Npy::load(&golden_dir().join(p["file"].as_str()?)).data;
            let off = p["offset"].as_u64()? as usize;
            let len = p["length"].as_u64()? as usize;
            out.extend_from_slice(&data[off..off + len]);
        }
        Some(out)
    }

    pub fn window_mel(&self, w: &Value) -> Option<Npy> {
        let f = w.get("mel_file")?.as_str()?;
        Some(Npy::load(&golden_dir().join(f)))
    }
}

/// A float32 little-endian C-order `.npy` array.
pub struct Npy {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

impl Npy {
    pub fn load(path: &Path) -> Self {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(&bytes[..6], b"\x93NUMPY", "{}", path.display());
        let major = bytes[6];
        let (hlen, start) = if major == 1 {
            (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10)
        } else {
            (
                u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize,
                12,
            )
        };
        let header = std::str::from_utf8(&bytes[start..start + hlen]).unwrap();
        assert!(header.contains("'descr': '<f4'"), "{header}");
        assert!(header.contains("'fortran_order': False"), "{header}");
        let shape_txt = header
            .split("'shape': (")
            .nth(1)
            .and_then(|s| s.split(')').next())
            .unwrap();
        let shape: Vec<usize> = shape_txt
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap())
            .collect();
        let body = &bytes[start + hlen..];
        let n: usize = shape.iter().product();
        assert_eq!(body.len(), n * 4, "{}", path.display());
        let data = body
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        Self { shape, data }
    }

    pub fn row(&self, i: usize) -> &[f32] {
        let w = self.shape[1];
        &self.data[i * w..(i + 1) * w]
    }
}

/// Distance in units in the last place between two finite floats of the same sign region.
pub fn ulp_distance(a: f32, b: f32) -> u32 {
    fn key(x: f32) -> i64 {
        let i = i64::from(x.to_bits() as i32);
        if i < 0 { i64::from(i32::MIN) - i } else { i }
    }
    (key(a) - key(b)).unsigned_abs().min(u64::from(u32::MAX)) as u32
}

pub fn max_abs_diff(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).abs())
        .fold(0.0, f64::max)
}

/// Signal-to-error ratio in dB of `test` against `reference`.
pub fn snr_db(reference: &[f32], test: &[f32]) -> f64 {
    let (mut s, mut e) = (0.0f64, 0.0f64);
    for (r, t) in reference.iter().zip(test) {
        s += f64::from(*r).powi(2);
        e += (f64::from(*r) - f64::from(*t)).powi(2);
    }
    10.0 * (s / e.max(1e-300)).log10()
}

/// Minimum of a cosine list with its window/text label.
pub fn min_with_label(v: &[(String, f64)]) -> (String, f64) {
    v.iter()
        .cloned()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or_default()
}

pub fn fixture_path(fx: &Value) -> PathBuf {
    audio_fixtures_dir().join(fx["fixture"].as_str().unwrap())
}

pub fn ext_of(p: &Path) -> Option<&str> {
    p.extension().and_then(|e| e.to_str())
}

/// Every golden window's samples rebuilt end to end from the fixture files, in `windows[].index` order:
/// `analyze_file` (the scanner's own decode + resample + windowing) for the real windows, whose starts and lengths
/// must equal the golden ones, and the resampler's range renderer for the synthetic cut-outs.
pub fn end_to_end_windows(g: &Golden) -> Vec<Vec<f32>> {
    let mut by_index: Vec<Option<Vec<f32>>> = vec![None; g.windows().len()];
    for fx in g.fixtures() {
        let path = fixture_path(fx);
        let analyzed = analyze_file(&path, &AudioOptions::default()).unwrap();
        let golden_real: Vec<&Value> = g
            .windows()
            .iter()
            .filter(|w| w["source"] == fx["id"] && w["synthetic"] == false)
            .collect();
        assert_eq!(analyzed.windows.len(), golden_real.len(), "{}", fx["id"]);
        for (aw, gw) in analyzed.windows.into_iter().zip(golden_real) {
            let start = gw["start"].as_u64().unwrap() as f64 / 48_000.0;
            assert!((aw.start_sec - start).abs() < 1e-9, "{}", gw["id"]);
            assert_eq!(aw.samples.len() as u64, gw["length"].as_u64().unwrap());
            by_index[gw["index"].as_u64().unwrap() as usize] = Some(aw.samples);
        }
        let bytes = std::fs::read(&path).unwrap();
        let d = decode_bytes(&bytes, ext_of(&path), 3600.0).unwrap();
        let r = Resampler::new(d.sample_rate, TARGET_SAMPLE_RATE).unwrap();
        for gw in g
            .windows()
            .iter()
            .filter(|w| w["source"] == fx["id"] && w["synthetic"] == true)
        {
            let mut s = Vec::new();
            r.process_range(
                &d.mono,
                gw["start"].as_u64().unwrap() as usize,
                gw["length"].as_u64().unwrap() as usize,
                &mut s,
            );
            assert_eq!(s.len() as u64, gw["length"].as_u64().unwrap());
            by_index[gw["index"].as_u64().unwrap() as usize] = Some(s);
        }
    }
    by_index.into_iter().map(Option::unwrap).collect()
}

/// Embeds `windows` in batches of `batch`, one row per window.
pub fn embed_windows(enc: &mut AudioEncoder, windows: &[Vec<f32>], batch: usize) -> Vec<Vec<f32>> {
    let mut out = Vec::new();
    for chunk in windows.chunks(batch) {
        let refs: Vec<&[f32]> = chunk.iter().map(Vec::as_slice).collect();
        let e = enc.embed_windows(&refs).unwrap();
        out.extend(e.rows().map(<[f32]>::to_vec));
    }
    out
}

/// `(window id, cosine)` of each `(golden window index, embedding)` against golden `<model>/<kind>.npy`.
pub fn audio_cosines(
    g: &Golden,
    model: &str,
    kind: &str,
    rows: &[(usize, Vec<f32>)],
) -> Vec<(String, f64)> {
    let want = g.embeds(model, kind);
    rows.iter()
        .map(|(i, r)| {
            (
                g.windows()[*i]["id"].as_str().unwrap().to_string(),
                cosine(r, want.row(*i)),
            )
        })
        .collect()
}

/// Embeddings of every golden window that has a stored mel, as `(window index, row)`.
pub fn embed_golden_mels(g: &Golden, enc: &mut AudioEncoder) -> Vec<(usize, Vec<f32>)> {
    g.windows()
        .iter()
        .filter_map(|w| {
            let m = g.window_mel(w)?;
            let e = enc.embed_features(&m.data).unwrap();
            Some((w["index"].as_u64().unwrap() as usize, e.row(0).to_vec()))
        })
        .collect()
}
