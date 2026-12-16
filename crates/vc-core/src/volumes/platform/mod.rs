//! OS volume providers. The only place in `vc-core` where `unsafe` is allowed (Win32 FFI).

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::{SystemVolumes, suppress_error_dialogs};

#[cfg(not(windows))]
mod other {
    use std::path::Path;

    use crate::volumes::{
        DirState, LocatedPath, Result, VolumeError, VolumeInfo, VolumeProvider, dir_state_of,
    };

    /// No error dialogs to suppress on this platform.
    pub fn suppress_error_dialogs() {}

    /// Volume provider for platforms without one yet (Windows only in v1): identifies nothing.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct SystemVolumes;

    impl VolumeProvider for SystemVolumes {
        fn locate(&self, _path: &Path) -> Result<LocatedPath> {
            Err(VolumeError::Unsupported)
        }

        fn mounted(&self) -> Result<Vec<VolumeInfo>> {
            Err(VolumeError::Unsupported)
        }

        fn share(&self, _key: &str) -> Option<VolumeInfo> {
            None
        }

        fn dir_state(&self, path: &Path) -> DirState {
            dir_state_of(path)
        }
    }
}
#[cfg(not(windows))]
pub use other::{SystemVolumes, suppress_error_dialogs};
