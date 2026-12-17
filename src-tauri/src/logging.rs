//! `tracing` to a size-rotated log file: `vibecheck.log` plus `vibecheck.log.1` .. `.4`, 10 MB each (5 files in all).
//!
//! Secrets: nothing here logs the Hugging Face token or a download URL. vc-core's model errors already carry URLs
//! without a query string, and the default filter keeps third-party crates (`reqwest`, `hyper`, ... which log full
//! URLs at debug level) at `warn`. Do not raise them to `debug` for a build you share.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, fmt};

/// Name of the current log file.
pub const LOG_FILE: &str = "vibecheck.log";
/// Size at which the current file is rotated.
pub const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;
/// Number of log files kept, the current one included.
pub const LOG_FILES: usize = 5;

/// Filter used when `VIBECHECK_LOG` is not set.
const DEFAULT_FILTER: &str = "warn,vibecheck_lib=info,vc_core=info";

/// A writer that starts a new file once the current one would pass `max_bytes`, keeping `files` in total.
#[derive(Debug)]
pub struct RotatingFile {
    dir: PathBuf,
    name: String,
    max_bytes: u64,
    files: usize,
    file: Option<File>,
    size: u64,
}

impl RotatingFile {
    /// Opens (appending to) `dir/name`, creating `dir` if needed.
    pub fn open(dir: &Path, name: &str, max_bytes: u64, files: usize) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut this = Self {
            dir: dir.to_path_buf(),
            name: name.to_owned(),
            max_bytes,
            files: files.max(1),
            file: None,
            size: 0,
        };
        this.open_current()?;
        Ok(this)
    }

    fn path(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.dir.join(&self.name)
        } else {
            self.dir.join(format!("{}.{index}", self.name))
        }
    }

    fn open_current(&mut self) -> io::Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(0))?;
        self.size = file.metadata()?.len();
        self.file = Some(file);
        Ok(())
    }

    /// `name.3` -> `name.4`, ..., `name` -> `name.1`; the oldest falls off the end.
    fn rotate(&mut self) -> io::Result<()> {
        self.file = None;
        let _ = fs::remove_file(self.path(self.files - 1));
        for index in (0..self.files - 1).rev() {
            let from = self.path(index);
            if from.exists() {
                fs::rename(&from, self.path(index + 1))?;
            }
        }
        self.open_current()
    }
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.file.is_none() {
            self.open_current()?;
        }
        if self.size > 0 && self.size + buf.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("log file is not open"))?;
        let written = file.write(buf)?;
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

/// Starts logging into `dir`. Keep the returned guard alive for the life of the process: dropping it stops the
/// background writer (and flushes). Returns `None` when a subscriber is already installed or the file cannot be opened.
pub fn init(dir: &Path) -> Option<WorkerGuard> {
    let writer = match RotatingFile::open(dir, LOG_FILE, MAX_LOG_BYTES, LOG_FILES) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("cannot open the log file in {}: {e}", dir.display());
            return None;
        }
    };
    let (writer, guard) = tracing_appender::non_blocking(writer);
    let filter =
        EnvFilter::try_from_env("VIBECHECK_LOG").unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let file_layer = fmt::layer().with_writer(writer).with_ansi(false);
    let console = cfg!(debug_assertions).then(|| fmt::layer().with_writer(io::stderr));
    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console)
        .try_init()
        .ok()?;
    std::panic::set_hook(Box::new(|info| {
        tracing::error!(panic = %info, "panic");
    }));
    Some(guard)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap_or_default()
    }

    #[test]
    fn rotates_by_size_and_keeps_five_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut w = RotatingFile::open(tmp.path(), "t.log", 10, 5).unwrap();
        for i in 0..8 {
            // 8 bytes per line: a second line does not fit into 10 bytes.
            w.write_all(format!("line-{i:02}\n").as_bytes()).unwrap();
        }
        w.flush().unwrap();
        assert_eq!(read(tmp.path(), "t.log"), "line-07\n");
        assert_eq!(read(tmp.path(), "t.log.1"), "line-06\n");
        assert_eq!(read(tmp.path(), "t.log.4"), "line-03\n");
        assert!(!tmp.path().join("t.log.5").exists());
        let count = fs::read_dir(tmp.path()).unwrap().count();
        assert_eq!(count, 5);
    }

    #[test]
    fn appends_to_an_existing_file_and_rotates_when_it_is_already_full() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("t.log"), "0123456789").unwrap();
        let mut w = RotatingFile::open(tmp.path(), "t.log", 10, 2).unwrap();
        w.write_all(b"x").unwrap();
        w.flush().unwrap();
        assert_eq!(read(tmp.path(), "t.log"), "x");
        assert_eq!(read(tmp.path(), "t.log.1"), "0123456789");
    }

    #[test]
    fn a_single_oversized_write_goes_into_one_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut w = RotatingFile::open(tmp.path(), "t.log", 4, 3).unwrap();
        w.write_all(b"much longer than four bytes").unwrap();
        w.flush().unwrap();
        assert_eq!(read(tmp.path(), "t.log"), "much longer than four bytes");
    }
}
