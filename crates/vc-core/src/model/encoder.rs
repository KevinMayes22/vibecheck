//! The two ONNX encoders. Outputs are projection outputs (not normalised); every embedding returned here is
//! **L2-normalised** (`tools/FEATURES.md` section 5).

use std::path::{Path, PathBuf};

use ort::session::Session;
use ort::value::{PrimitiveTensorElementType, TensorRef};

use super::error::ModelError;
use super::fit::fit_window;
use super::mel::{FEATURE_LEN, MelExtractor, N_FRAMES, N_MELS};
use super::runtime::{ActiveDevice, Device, DevicePreference, open_session};
use super::text::{TextTokenizer, group_by_len};

/// Row-major `[len, dim]` matrix of L2-normalised embeddings.
#[derive(Debug, Clone, PartialEq)]
pub struct Embeddings {
    dim: usize,
    data: Vec<f32>,
}

impl Embeddings {
    fn new(dim: usize, data: Vec<f32>) -> Self {
        Self { dim, data }
    }

    /// Embedding width (512 for both candidate models).
    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Number of rows.
    pub fn len(&self) -> usize {
        self.data.len().checked_div(self.dim).unwrap_or(0)
    }

    /// True when there are no rows.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Row `i`.
    pub fn row(&self, i: usize) -> &[f32] {
        &self.data[i * self.dim..(i + 1) * self.dim]
    }

    /// All rows in order.
    pub fn rows(&self) -> impl Iterator<Item = &[f32]> {
        self.data.chunks_exact(self.dim.max(1))
    }

    /// The flat row-major data.
    pub fn as_slice(&self) -> &[f32] {
        &self.data
    }

    /// Consumes the matrix into its flat row-major data.
    pub fn into_vec(self) -> Vec<f32> {
        self.data
    }
}

/// Scales `v` to unit length in place (float64 accumulation). A zero vector stays zero.
pub fn l2_normalize(v: &mut [f32]) {
    let norm = v
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        .sqrt();
    if norm > 0.0 {
        for x in v {
            *x = (f64::from(*x) / norm) as f32;
        }
    }
}

/// Cosine similarity in float64.
pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let (mut ab, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (f64::from(x), f64::from(y));
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0.0 || bb == 0.0 {
        return 0.0;
    }
    ab / (aa.sqrt() * bb.sqrt())
}

/// One ONNX session with a single input and output, plus the DirectML -> CPU fallback.
struct Engine {
    session: Session,
    device: ActiveDevice,
    pref: DevicePreference,
    path: PathBuf,
    input: &'static str,
    output: &'static str,
}

impl Engine {
    fn load(
        path: &Path,
        pref: DevicePreference,
        input: &'static str,
        output: &'static str,
    ) -> Result<Self, ModelError> {
        let (session, device) = open_session(path, pref)?;
        check_graph(&session, path, input, output)?;
        Ok(Self {
            session,
            device,
            pref,
            path: path.to_path_buf(),
            input,
            output,
        })
    }

    /// Runs one batch, returning `(rows, dim, data)` of the raw (not normalised) output.
    fn run<T: PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static>(
        &mut self,
        shape: &[usize],
        data: &[T],
    ) -> Result<(usize, usize, Vec<f32>), ModelError> {
        match self.run_once(shape, data) {
            Ok(out) => Ok(out),
            // A DirectML failure inside `Session::run` (device removed, driver reset, out of GPU memory) moves this
            // session to the CPU for good and retries once, unless DirectML was explicitly required. Input and graph
            // errors are not device problems and are returned as they are.
            Err(e @ ModelError::Runtime(_))
                if self.device.device == Device::DirectMl
                    && self.pref == DevicePreference::Auto =>
            {
                let (session, _) = open_session(&self.path, DevicePreference::Cpu)?;
                self.session = session;
                self.device = ActiveDevice {
                    device: Device::Cpu,
                    fallback_reason: Some(format!("DirectML failed during inference: {e}")),
                };
                self.run_once(shape, data)
            }
            Err(e) => Err(e),
        }
    }

    fn run_once<T: PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static>(
        &mut self,
        shape: &[usize],
        data: &[T],
    ) -> Result<(usize, usize, Vec<f32>), ModelError> {
        let tensor = TensorRef::from_array_view((shape, data))
            .map_err(|e| ModelError::InvalidInput(e.to_string()))?;
        let outputs = self
            .session
            .run(ort::inputs![self.input => tensor])
            .map_err(ModelError::runtime)?;
        let value = outputs
            .get(self.output)
            .ok_or_else(|| ModelError::Graph(format!("no output named {}", self.output)))?;
        let (out_shape, out) = value
            .try_extract_tensor::<f32>()
            .map_err(|e| ModelError::Graph(e.to_string()))?;
        let dims: Vec<i64> = out_shape.iter().copied().collect();
        let rows = shape.first().copied().unwrap_or(0);
        match dims.as_slice() {
            [r, d] if *r as usize == rows && *d > 0 && out.len() == rows * *d as usize => {
                Ok((rows, *d as usize, out.to_vec()))
            }
            _ => Err(ModelError::Graph(format!(
                "{} has shape {dims:?}, expected [{rows}, dim]",
                self.output
            ))),
        }
    }
}

fn check_graph(
    session: &Session,
    path: &Path,
    input: &str,
    output: &str,
) -> Result<(), ModelError> {
    let inputs: Vec<&str> = session.inputs().iter().map(|o| o.name()).collect();
    let outputs: Vec<&str> = session.outputs().iter().map(|o| o.name()).collect();
    if inputs != [input] || !outputs.contains(&output) {
        return Err(ModelError::Graph(format!(
            "{} has inputs {inputs:?} and outputs {outputs:?}; expected [{input:?}] -> {output:?}",
            path.display()
        )));
    }
    Ok(())
}

fn normalized(rows: usize, dim: usize, mut data: Vec<f32>) -> Embeddings {
    for row in data.chunks_exact_mut(dim) {
        l2_normalize(row);
    }
    debug_assert_eq!(data.len(), rows * dim);
    Embeddings::new(dim, data)
}

/// The CLAP audio encoder (`onnx/audio_model.onnx`: `input_features [B, 1, 1001, 64]` -> `audio_embeds [B, 512]`).
pub struct AudioEncoder {
    engine: Engine,
    mel: MelExtractor,
}

impl std::fmt::Debug for AudioEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEncoder")
            .field("device", &self.engine.device)
            .finish_non_exhaustive()
    }
}

impl AudioEncoder {
    /// Opens the audio graph on the preferred device.
    pub fn load(path: &Path, pref: DevicePreference) -> Result<Self, ModelError> {
        Ok(Self {
            engine: Engine::load(path, pref, "input_features", "audio_embeds")?,
            mel: MelExtractor::new(),
        })
    }

    /// Where inference runs (it can change from DirectML to CPU after a failed run under
    /// [`DevicePreference::Auto`]).
    pub fn device(&self) -> &ActiveDevice {
        &self.engine.device
    }

    /// The feature extractor this encoder uses (shareable with decode threads to compute features in parallel).
    pub fn mel(&self) -> &MelExtractor {
        &self.mel
    }

    /// Embeds precomputed features: `features` holds `batch` matrices of `[1001, 64]` back to back. One run.
    pub fn embed_features(&mut self, features: &[f32]) -> Result<Embeddings, ModelError> {
        if features.is_empty() || !features.len().is_multiple_of(FEATURE_LEN) {
            return Err(ModelError::InvalidInput(format!(
                "features must be a non-empty multiple of {FEATURE_LEN} floats, got {}",
                features.len()
            )));
        }
        let batch = features.len() / FEATURE_LEN;
        let (rows, dim, data) = self.engine.run(&[batch, 1, N_FRAMES, N_MELS], features)?;
        Ok(normalized(rows, dim, data))
    }

    /// Fits, featurises and embeds windows (48 kHz mono, any accepted length) as one batch.
    pub fn embed_windows(&mut self, windows: &[&[f32]]) -> Result<Embeddings, ModelError> {
        if windows.is_empty() {
            return Ok(Embeddings::new(0, Vec::new()));
        }
        let mut features = vec![0.0f32; windows.len() * FEATURE_LEN];
        for (w, out) in windows.iter().zip(features.chunks_exact_mut(FEATURE_LEN)) {
            let (fitted, _) = fit_window(w)?;
            self.mel.extract_into(&fitted, out)?;
        }
        self.embed_features(&features)
    }
}

/// The CLAP text encoder (`onnx/text_model.onnx`: `input_ids [B, T]` -> `text_embeds [B, 512]`) with its tokenizer.
pub struct TextEncoder {
    engine: Engine,
    tokenizer: TextTokenizer,
}

impl std::fmt::Debug for TextEncoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextEncoder")
            .field("device", &self.engine.device)
            .finish_non_exhaustive()
    }
}

impl TextEncoder {
    /// Opens the text graph on the preferred device with the model's `tokenizer.json`.
    pub fn load(
        model: &Path,
        tokenizer: &Path,
        pref: DevicePreference,
    ) -> Result<Self, ModelError> {
        let tokenizer = TextTokenizer::from_file(tokenizer)?;
        Ok(Self {
            engine: Engine::load(model, pref, "input_ids", "text_embeds")?,
            tokenizer,
        })
    }

    /// Where inference runs.
    pub fn device(&self) -> &ActiveDevice {
        &self.engine.device
    }

    /// The tokenizer (padding and truncation off).
    pub fn tokenizer(&self) -> &TextTokenizer {
        &self.tokenizer
    }

    /// Embeds texts as given (apply the query template before calling). Texts of equal token length share a run;
    /// no padding is ever added. Rows follow `texts`.
    pub fn embed(&mut self, texts: &[&str]) -> Result<Embeddings, ModelError> {
        let ids = texts
            .iter()
            .map(|t| self.tokenizer.encode(t))
            .collect::<Result<Vec<_>, _>>()?;
        self.embed_ids(&ids)
    }

    /// Embeds already tokenised texts (each must be at most 512 ids, see [`super::MAX_TEXT_TOKENS`]).
    pub fn embed_ids(&mut self, ids: &[Vec<i64>]) -> Result<Embeddings, ModelError> {
        let mut out: Vec<Option<Vec<f32>>> = vec![None; ids.len()];
        let mut dim = 0;
        for (len, members) in group_by_len(ids) {
            if len == 0 || len > super::text::MAX_TEXT_TOKENS {
                return Err(ModelError::InvalidInput(format!(
                    "token sequence length {len} is outside 1..={}",
                    super::text::MAX_TEXT_TOKENS
                )));
            }
            let flat: Vec<i64> = members
                .iter()
                .flat_map(|&i| ids[i].iter().copied())
                .collect();
            let (rows, d, data) = self.engine.run(&[members.len(), len], &flat)?;
            let emb = normalized(rows, d, data);
            dim = d;
            for (slot, row) in members.iter().zip(emb.rows()) {
                out[*slot] = Some(row.to_vec());
            }
        }
        let data: Vec<f32> = out.into_iter().flatten().flatten().collect();
        Ok(Embeddings::new(dim, data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l2_and_cosine() {
        let mut v = vec![3.0f32, 4.0];
        l2_normalize(&mut v);
        assert!((v[0] - 0.6).abs() < 1e-7 && (v[1] - 0.8).abs() < 1e-7);
        let mut z = vec![0.0f32; 4];
        l2_normalize(&mut z);
        assert!(z.iter().all(|&x| x == 0.0));
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-15);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-15);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    }

    #[test]
    fn encoders_can_move_to_an_inference_thread() {
        fn check<T: Send>() {}
        check::<AudioEncoder>();
        check::<TextEncoder>();
        check::<Embeddings>();
    }

    #[test]
    fn embeddings_rows() {
        let e = normalized(2, 2, vec![3.0, 4.0, 0.0, 2.0]);
        assert_eq!(e.len(), 2);
        assert_eq!(e.dim(), 2);
        assert_eq!(e.row(1), &[0.0, 1.0]);
        assert_eq!(e.rows().count(), 2);
        assert!(Embeddings::new(0, Vec::new()).is_empty());
        assert_eq!(Embeddings::new(0, Vec::new()).len(), 0);
    }
}
