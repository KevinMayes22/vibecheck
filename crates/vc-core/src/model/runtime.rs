//! ONNX Runtime sessions: one process-wide environment, execution provider **DirectML then CPU** (PLAN section 2;
//! no CUDA), fp32 graphs.
//!
//! # How onnxruntime gets into the app
//!
//! `ort` 2.0.0-rc.15 (ONNX Runtime **1.31**) links pyke's prebuilt **static** onnxruntime for
//! `x86_64-pc-windows-msvc`, downloaded once at build time (`download-binaries`, SHA-256 checked, cached under
//! `%LOCALAPPDATA%\ort.pyke.io\dfbin`). There is no `onnxruntime.dll`. Those binaries always include the DirectML EP,
//! which loads **`DirectML.dll` 1.15.4** (redistributable, 18.5 MB) at run time; `copy-dylibs` places it next to the
//! build output (`target\<profile>\`). The installer must ship that `DirectML.dll` beside `vibecheck.exe`: Windows'
//! own `System32\DirectML.dll` is an OS component of varying version, not something to rely on. Without any
//! `DirectML.dll` the DirectML EP fails to initialise and [`DevicePreference::Auto`] falls back to the CPU.
//!
//! Telemetry: the environment is created with ONNX Runtime telemetry **disabled** (`DisableTelemetryEvents`).

use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::ep;
use ort::session::Session;

use super::error::ModelError;

/// Which execution provider to use (the settings override; PLAN section 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DevicePreference {
    /// DirectML on the high-performance GPU; CPU if DirectML cannot start (or fails during a run).
    #[default]
    Auto,
    /// DirectML only: an error instead of a silent CPU fallback (used by GPU tests and benchmarks).
    DirectMl,
    /// CPU only.
    Cpu,
}

/// The execution provider a session actually runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// DirectML (DirectX 12 GPU), high-performance adapter.
    DirectMl,
    /// ONNX Runtime's CPU provider.
    Cpu,
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DirectMl => "DirectML (GPU)",
            Self::Cpu => "CPU",
        })
    }
}

/// The active device of a session and, if it is not the preferred one, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveDevice {
    /// Where inference runs.
    pub device: Device,
    /// Set when [`DevicePreference::Auto`] fell back to the CPU: the DirectML error.
    pub fallback_reason: Option<String>,
}

impl fmt::Display for ActiveDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.fallback_reason {
            None => write!(f, "{}", self.device),
            Some(why) => write!(f, "{} (DirectML unavailable: {why})", self.device),
        }
    }
}

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

/// The process-wide ONNX Runtime environment (`ort` allows only one), telemetry off.
fn environment() -> Result<&'static Environment, ModelError> {
    ENVIRONMENT
        .get_or_init(|| {
            ort::init()
                .with_name("vibecheck")
                .with_telemetry(false)
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| ModelError::Runtime(e.clone()))
}

/// The ONNX Runtime version linked into this build (e.g. `1.31.0`).
pub fn onnxruntime_version() -> String {
    ort::info().to_string()
}

fn cpu_session(path: &Path) -> Result<Session, ModelError> {
    Session::builder(environment()?)
        .map_err(ModelError::runtime)?
        .commit_from_file(path)
        .map_err(ModelError::runtime)
}

/// Whether the `DirectML.dll` the installer ships (1.15.4) sits next to the executable. Only that copy is accepted:
/// the OS's own `System32\DirectML.dll` is of varying version and not what the EP was built against, so without the
/// bundled DLL the app runs on the CPU. The app is linked with `/DELAYLOAD:DirectML.dll`, so a missing DLL would
/// otherwise raise a loader exception instead of an error that falls back to the CPU.
fn directml_dll_present() -> bool {
    if !cfg!(windows) {
        return true;
    }
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| directml_dll_beside(&exe))
}

/// Whether `DirectML.dll` is a file in the folder of `exe`.
fn directml_dll_beside(exe: &Path) -> bool {
    exe.parent()
        .is_some_and(|dir| dir.join("DirectML.dll").is_file())
}

fn directml_session(path: &Path) -> Result<Session, ModelError> {
    if !directml_dll_present() {
        return Err(ModelError::Runtime(
            "DirectML.dll was not found next to the app".into(),
        ));
    }
    let dml = ep::DirectML::default()
        .with_device_filter(ep::directml::DeviceFilter::Gpu)
        .with_performance_preference(ep::directml::PerformancePreference::HighPerformance)
        .build()
        .error_on_failure();
    // The DirectML EP requires sequential execution and no memory-pattern optimisation (onnxruntime docs).
    Session::builder(environment()?)
        .map_err(ModelError::runtime)?
        .with_memory_pattern(false)
        .map_err(ModelError::runtime)?
        .with_parallel_execution(false)
        .map_err(ModelError::runtime)?
        .with_execution_providers([dml])
        .map_err(ModelError::runtime)?
        .commit_from_file(path)
        .map_err(ModelError::runtime)
}

/// Opens `path` on the preferred device.
pub(crate) fn open_session(
    path: &Path,
    pref: DevicePreference,
) -> Result<(Session, ActiveDevice), ModelError> {
    if !path.is_file() {
        return Err(ModelError::Missing(path.to_path_buf()));
    }
    let cpu = |fallback_reason| {
        cpu_session(path).map(|s| {
            (
                s,
                ActiveDevice {
                    device: Device::Cpu,
                    fallback_reason,
                },
            )
        })
    };
    match pref {
        DevicePreference::Cpu => cpu(None),
        DevicePreference::DirectMl => directml_session(path).map(|s| {
            (
                s,
                ActiveDevice {
                    device: Device::DirectMl,
                    fallback_reason: None,
                },
            )
        }),
        DevicePreference::Auto => match directml_session(path) {
            Ok(s) => Ok((
                s,
                ActiveDevice {
                    device: Device::DirectMl,
                    fallback_reason: None,
                },
            )),
            Err(e) => cpu(Some(e.to_string())),
        },
    }
}

/// Hardware devices ONNX Runtime sees, as `"<ep>: <vendor> <type>"` lines (diagnostics for the Models panel).
pub fn list_devices() -> Result<Vec<String>, ModelError> {
    let env = environment()?;
    Ok(env
        .devices()
        .map(|d| {
            let hw = d.hardware_device();
            format!(
                "{}: {} {:?} (id {})",
                d.ep().unwrap_or("?"),
                hw.vendor().unwrap_or("?"),
                hw.ty(),
                hw.id()
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::directml_dll_beside;

    #[test]
    fn only_a_directml_dll_next_to_the_exe_counts() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        std::fs::create_dir_all(&app).unwrap();
        let exe = app.join("vibecheck.exe");
        assert!(!directml_dll_beside(&exe));
        // A copy elsewhere (the parent folder), or a folder of that name, is not it.
        std::fs::write(dir.path().join("DirectML.dll"), b"x").unwrap();
        assert!(!directml_dll_beside(&exe));
        std::fs::create_dir(app.join("DirectML.dll")).unwrap();
        assert!(!directml_dll_beside(&exe));
        std::fs::remove_dir(app.join("DirectML.dll")).unwrap();
        std::fs::write(app.join("DirectML.dll"), b"x").unwrap();
        assert!(directml_dll_beside(&exe));
    }
}
