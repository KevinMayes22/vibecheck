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

/// Raw graph output of one run: `(rows, dim, data)`, not normalised.
type RawOutput = (usize, usize, Vec<f32>);

/// Element types the encoders feed to a graph (`f32` features, `i64` token ids).
trait TensorElem: PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static {}
impl<T: PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static> TensorElem for T {}

/// A session that runs one batch on its current device. The seam between [`run_batched`]'s recovery logic and
/// onnxruntime, so that logic is unit-tested without a GPU.
trait Backend {
    /// Where the session runs now.
    fn device(&self) -> Device;
    /// What the caller asked for.
    fn preference(&self) -> DevicePreference;
    /// One run of the whole `shape[0]`-row batch.
    fn run_once<T: TensorElem>(
        &mut self,
        shape: &[usize],
        data: &[T],
    ) -> Result<RawOutput, ModelError>;
    /// Reopens the graph on the CPU for good, recording `cause` as the fallback reason.
    fn switch_to_cpu(&mut self, cause: &ModelError) -> Result<(), ModelError>;
}

/// What to do after a failed run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recovery {
    /// Return the error (input, graph and CPU errors, and anything not recognised as a DirectML failure).
    Fail,
    /// DirectML ran out of memory with more than one row: retry the rows in batches of half the size.
    HalveBatch,
    /// DirectML itself failed (or is still out of memory at batch 1) under [`DevicePreference::Auto`]: move the
    /// session to the CPU and retry.
    UseCpu,
}

/// The recovery for `err` from a run of `batch` rows on `device`. Only [`ModelError::Runtime`] errors on DirectML
/// are recoverable:
/// * out of memory ([`is_out_of_memory`]) with `batch > 1` -> [`Recovery::HalveBatch`] (also under
///   [`DevicePreference::DirectMl`]: the device stays the same);
/// * out of memory at batch 1, or a device failure ([`is_device_failure`]) -> [`Recovery::UseCpu`] under
///   [`DevicePreference::Auto`], else [`Recovery::Fail`];
/// * any other runtime error -> [`Recovery::Fail`]: it is not evidence that the GPU is unusable, and moving to the
///   CPU for good would make every later scan slower for one bad input.
fn recovery(err: &ModelError, device: Device, pref: DevicePreference, batch: usize) -> Recovery {
    let ModelError::Runtime(msg) = err else {
        return Recovery::Fail;
    };
    if device != Device::DirectMl {
        return Recovery::Fail;
    }
    let oom = is_out_of_memory(msg);
    if oom && batch > 1 {
        return Recovery::HalveBatch;
    }
    if (oom || is_device_failure(msg)) && pref == DevicePreference::Auto {
        Recovery::UseCpu
    } else {
        Recovery::Fail
    }
}

/// An allocation failure: `E_OUTOFMEMORY` (`0x8007000E`, what D3D12 returns when a GPU heap cannot be created) or
/// onnxruntime's own allocator messages.
fn is_out_of_memory(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    [
        "0x8007000e",
        "e_outofmemory",
        "out of memory",
        "not enough memory",
        "failed to allocate",
        "bad_alloc",
    ]
    .iter()
    .any(|p| m.contains(p))
}

/// The GPU or its driver failed: any DXGI error HRESULT (`0x887Axxxx`: device removed, hung or reset, driver
/// internal error), or an error raised inside the DirectML execution provider (its source path,
/// `...\providers\dml\DmlExecutionProvider\...`, is part of onnxruntime's message).
fn is_device_failure(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    [
        "0x887a",
        "device removed",
        "device_removed",
        "device hung",
        "device reset",
        "dmlexecutionprovider",
        "directml",
    ]
    .iter()
    .any(|p| m.contains(p))
}

/// Runs a `shape[0]`-row batch, in chunks of at most `max_batch` rows, applying [`recovery`] to failures:
/// halving the chunk size (remembered in `max_batch` for later calls) or moving to the CPU (which clears it).
/// Rows already embedded are kept; the result is identical to one run of the whole batch.
fn run_batched<B: Backend, T: TensorElem>(
    backend: &mut B,
    max_batch: &mut Option<usize>,
    shape: &[usize],
    data: &[T],
) -> Result<RawOutput, ModelError> {
    let rows = shape.first().copied().unwrap_or(0);
    if rows == 0 || !data.len().is_multiple_of(rows) {
        // Malformed input: let the graph produce its error.
        return backend.run_once(shape, data);
    }
    let row_len = data.len() / rows;
    let mut sub_shape = shape.to_vec();
    let (mut out, mut dim, mut start) = (Vec::new(), 0, 0);
    while start < rows {
        let n = max_batch.unwrap_or(rows).clamp(1, rows - start);
        sub_shape[0] = n;
        match backend.run_once(&sub_shape, &data[start * row_len..(start + n) * row_len]) {
            Ok((_, d, v)) => {
                if dim != 0 && d != dim {
                    return Err(ModelError::Graph(format!(
                        "output width changed between batches: {dim} then {d}"
                    )));
                }
                dim = d;
                out.extend(v);
                start += n;
            }
            Err(e) => match recovery(&e, backend.device(), backend.preference(), n) {
                Recovery::Fail => return Err(e),
                Recovery::HalveBatch => *max_batch = Some(n / 2),
                Recovery::UseCpu => {
                    backend.switch_to_cpu(&e)?;
                    *max_batch = None;
                }
            },
        }
    }
    Ok((rows, dim, out))
}

/// One ONNX session with a single input and output, plus the DirectML recovery of [`run_batched`].
struct Engine {
    session: OrtSession,
    /// Largest batch DirectML managed after an out-of-memory error; `None` = no limit.
    max_batch: Option<usize>,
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
            session: OrtSession {
                session,
                device,
                pref,
                path: path.to_path_buf(),
                input,
                output,
            },
            max_batch: None,
        })
    }

    fn device(&self) -> &ActiveDevice {
        &self.session.device
    }

    /// Runs one batch (see [`run_batched`] for the out-of-memory and device-failure handling).
    fn run<T: TensorElem>(&mut self, shape: &[usize], data: &[T]) -> Result<RawOutput, ModelError> {
        run_batched(&mut self.session, &mut self.max_batch, shape, data)
    }
}

/// The onnxruntime side of an [`Engine`].
struct OrtSession {
    session: Session,
    device: ActiveDevice,
    pref: DevicePreference,
    path: PathBuf,
    input: &'static str,
    output: &'static str,
}

impl Backend for OrtSession {
    fn device(&self) -> Device {
        self.device.device
    }

    fn preference(&self) -> DevicePreference {
        self.pref
    }

    fn switch_to_cpu(&mut self, cause: &ModelError) -> Result<(), ModelError> {
        let (session, _) = open_session(&self.path, DevicePreference::Cpu)?;
        self.session = session;
        self.device = ActiveDevice {
            device: Device::Cpu,
            fallback_reason: Some(format!("DirectML failed during inference: {cause}")),
        };
        Ok(())
    }

    fn run_once<T: TensorElem>(
        &mut self,
        shape: &[usize],
        data: &[T],
    ) -> Result<RawOutput, ModelError> {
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
            .field("device", self.engine.device())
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
        self.engine.device()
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
            .field("device", self.engine.device())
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
        self.engine.device()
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

    /// Embeds already tokenised texts (each must be 1 to 512 ids, see [`super::MAX_TEXT_TOKENS`], all within the
    /// tokenizer's vocabulary). Every sequence is validated before anything runs: a bad id is a
    /// [`ModelError::TokenOutOfRange`], never an onnxruntime failure that could move the session off DirectML.
    pub fn embed_ids(&mut self, ids: &[Vec<i64>]) -> Result<Embeddings, ModelError> {
        for seq in ids {
            if seq.is_empty() || seq.len() > super::text::MAX_TEXT_TOKENS {
                return Err(ModelError::InvalidInput(format!(
                    "token sequence length {} is outside 1..={}",
                    seq.len(),
                    super::text::MAX_TEXT_TOKENS
                )));
            }
            self.tokenizer.check_ids(seq)?;
        }
        let mut out: Vec<Option<Vec<f32>>> = vec![None; ids.len()];
        let mut dim = 0;
        for (len, members) in group_by_len(ids) {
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

    // Messages shaped like onnxruntime's (the DirectML EP prefixes its source path and the HRESULT).
    const OOM: &str = "Non-zero status code returned while running Conv node. Status Message: \
        C:\\a\\_work\\1\\s\\onnxruntime\\core\\providers\\dml\\DmlExecutionProvider\\src\\ExecutionProvider.cpp(921)\\\
        onnxruntime.dll!00007FF: (0x8007000E) Not enough memory resources are available to complete this operation.";
    const REMOVED: &str = "Non-zero status code returned while running MatMul node. Status Message: \
        C:\\a\\_work\\1\\s\\onnxruntime\\core\\providers\\dml\\DmlExecutionProvider\\src\\DmlCommandRecorder.cpp(371)\\\
        onnxruntime.dll!00007FF: (0x887A0005) The GPU device instance has been suspended.";
    const OTHER: &str = "Non-zero status code returned while running Reshape node. Status Message: \
        The input tensor cannot be reshaped to the requested shape.";

    fn rt(msg: &str) -> ModelError {
        ModelError::Runtime(msg.to_string())
    }

    #[test]
    fn recovery_decisions() {
        use DevicePreference::{Auto, Cpu, DirectMl};
        use Recovery::{Fail, HalveBatch, UseCpu};
        let dml = Device::DirectMl;
        // Out of memory: halve while there is more than one row, then (Auto only) the CPU.
        assert_eq!(recovery(&rt(OOM), dml, Auto, 32), HalveBatch);
        assert_eq!(recovery(&rt(OOM), dml, DirectMl, 2), HalveBatch);
        assert_eq!(recovery(&rt(OOM), dml, Auto, 1), UseCpu);
        assert_eq!(recovery(&rt(OOM), dml, DirectMl, 1), Fail);
        // Device failure: the CPU straight away under Auto, whatever the batch.
        assert_eq!(recovery(&rt(REMOVED), dml, Auto, 32), UseCpu);
        assert_eq!(recovery(&rt(REMOVED), dml, DirectMl, 32), Fail);
        // Anything else is not a device problem.
        assert_eq!(recovery(&rt(OTHER), dml, Auto, 32), Fail);
        assert_eq!(
            recovery(&ModelError::InvalidInput("x".into()), dml, Auto, 32),
            Fail
        );
        assert_eq!(
            recovery(&ModelError::Graph("directml".into()), dml, Auto, 32),
            Fail
        );
        // Nothing to recover on the CPU.
        assert_eq!(recovery(&rt(OOM), Device::Cpu, Auto, 32), Fail);
        assert_eq!(recovery(&rt(REMOVED), Device::Cpu, Cpu, 32), Fail);
        assert!(is_out_of_memory(
            "onnxruntime: Failed to allocate memory for requested buffer"
        ));
        assert!(!is_device_failure(OTHER) && !is_out_of_memory(OTHER));
    }

    /// Scripted backend: on DirectML, batches above `dml_limit` rows fail out of memory and `dml_error` (if set)
    /// fails every run; on the CPU everything succeeds. Successful rows are numbered in output order.
    struct Fake {
        device: Device,
        pref: DevicePreference,
        dml_limit: usize,
        dml_error: Option<&'static str>,
        row_len: usize,
        next_row: f32,
        runs: Vec<(Device, usize, bool)>,
    }

    impl Fake {
        fn new(pref: DevicePreference, dml_limit: usize, dml_error: Option<&'static str>) -> Self {
            Self {
                device: Device::DirectMl,
                pref,
                dml_limit,
                dml_error,
                row_len: 3,
                next_row: 0.0,
                runs: Vec::new(),
            }
        }
    }

    impl Backend for Fake {
        fn device(&self) -> Device {
            self.device
        }

        fn preference(&self) -> DevicePreference {
            self.pref
        }

        fn run_once<T: TensorElem>(
            &mut self,
            shape: &[usize],
            data: &[T],
        ) -> Result<RawOutput, ModelError> {
            let n = shape[0];
            assert_eq!(data.len(), n * self.row_len);
            let err = match self.device {
                Device::DirectMl => self.dml_error.or((n > self.dml_limit).then_some(OOM)),
                Device::Cpu => None,
            };
            self.runs.push((self.device, n, err.is_none()));
            if let Some(msg) = err {
                return Err(rt(msg));
            }
            let mut out = Vec::new();
            for _ in 0..n {
                out.extend([self.next_row, -self.next_row]);
                self.next_row += 1.0;
            }
            Ok((n, 2, out))
        }

        fn switch_to_cpu(&mut self, _cause: &ModelError) -> Result<(), ModelError> {
            self.device = Device::Cpu;
            Ok(())
        }
    }

    fn expected_rows(n: usize) -> Vec<f32> {
        (0..n).flat_map(|i| [i as f32, -(i as f32)]).collect()
    }

    #[test]
    fn out_of_memory_halves_the_batch_and_remembers_it() {
        let mut fake = Fake::new(DevicePreference::Auto, 5, None);
        let mut cap = None;
        let data = vec![0.0f32; 12 * 3];
        let (rows, dim, out) = run_batched(&mut fake, &mut cap, &[12, 3], &data).unwrap();
        assert_eq!((rows, dim), (12, 2));
        assert_eq!(out, expected_rows(12));
        assert_eq!(cap, Some(3)); // 12 -> 6 -> 3
        assert_eq!(
            fake.device,
            Device::DirectMl,
            "OOM above batch 1 keeps DirectML"
        );
        let sizes: Vec<(usize, bool)> = fake.runs.iter().map(|r| (r.1, r.2)).collect();
        assert_eq!(
            sizes,
            [
                (12, false),
                (6, false),
                (3, true),
                (3, true),
                (3, true),
                (3, true)
            ]
        );
        // The next call starts at the remembered size.
        fake.runs.clear();
        fake.next_row = 0.0;
        run_batched(&mut fake, &mut cap, &[4, 3], &data[..12]).unwrap();
        assert_eq!(
            fake.runs,
            [(Device::DirectMl, 3, true), (Device::DirectMl, 1, true)]
        );
    }

    #[test]
    fn out_of_memory_at_batch_one_moves_to_cpu_under_auto_only() {
        let data = vec![0.0f32; 4 * 3];
        let mut fake = Fake::new(DevicePreference::Auto, 0, None);
        let mut cap = None;
        let (_, _, out) = run_batched(&mut fake, &mut cap, &[4, 3], &data).unwrap();
        assert_eq!(out, expected_rows(4));
        assert_eq!(fake.device, Device::Cpu);
        assert_eq!(cap, None, "the CPU has no batch limit");
        assert_eq!(
            fake.runs.last(),
            Some(&(Device::Cpu, 4, true)),
            "{:?}",
            fake.runs
        );

        let mut fake = Fake::new(DevicePreference::DirectMl, 0, None);
        let mut cap = None;
        let err = run_batched(&mut fake, &mut cap, &[4, 3], &data).unwrap_err();
        assert!(matches!(err, ModelError::Runtime(m) if m.contains("0x8007000E")));
        assert_eq!(fake.device, Device::DirectMl);
    }

    #[test]
    fn device_failure_moves_to_cpu_and_other_errors_do_not() {
        let data = vec![0.0f32; 8 * 3];
        let mut fake = Fake::new(DevicePreference::Auto, 64, Some(REMOVED));
        let mut cap = None;
        let (_, _, out) = run_batched(&mut fake, &mut cap, &[8, 3], &data).unwrap();
        assert_eq!(out, expected_rows(8));
        assert_eq!(
            fake.runs,
            [(Device::DirectMl, 8, false), (Device::Cpu, 8, true)]
        );

        let mut fake = Fake::new(DevicePreference::Auto, 64, Some(OTHER));
        let err = run_batched(&mut fake, &mut cap, &[8, 3], &data).unwrap_err();
        assert!(matches!(err, ModelError::Runtime(m) if m == OTHER));
        assert_eq!(
            fake.device,
            Device::DirectMl,
            "a non-device error keeps DirectML"
        );
        assert_eq!(fake.runs.len(), 1);
    }
}
