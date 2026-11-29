//! Background writer for the settings and session files. The UI thread only serializes;
//! the write (and its fsync, which can stall for seconds on a busy disk) happens here, in
//! submission order. Results come back as `Msg`s, so `run_until_idle` still waits for them.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use crossbeam_channel::Sender;

use crate::worker::{Channel, Msg};
use crate::RuntimeError;

struct WriteJob {
    path: PathBuf,
    bytes: Vec<u8>,
    durable: bool,
}

/// One writer thread. Dropping it finishes the queued writes, then joins the thread.
pub(crate) struct Writer {
    tx: Option<Sender<WriteJob>>,
    handle: Option<JoinHandle<()>>,
}

impl Writer {
    pub(crate) fn spawn(channel: Channel) -> Result<Self, RuntimeError> {
        let (tx, rx) = crossbeam_channel::unbounded::<WriteJob>();
        let handle = thread::Builder::new()
            .name("metanoia-writer".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if let Err(e) = write_atomic(&job.path, &job.bytes, job.durable) {
                        channel.send(Msg::Failure(e.to_string()));
                    }
                    channel.send(Msg::Done);
                }
            })
            .map_err(RuntimeError::Spawn)?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    /// Queues a write. False when the writer is gone.
    pub(crate) fn submit(&self, path: PathBuf, bytes: Vec<u8>, durable: bool) -> bool {
        self.tx.as_ref().is_some_and(|tx| {
            tx.send(WriteJob {
                path,
                bytes,
                durable,
            })
            .is_ok()
        })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            // A panicked writer has nothing left to flush.
            handle.join().ok();
        }
    }
}

/// Writes `<path>.json.tmp`, fsyncs when `durable`, then renames over `path`. The session
/// skips the fsync: it is rewritten on every chapter change and is only a convenience.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8], durable: bool) -> Result<(), RuntimeError> {
    let io_err = |source: io::Error| RuntimeError::Io {
        path: path.to_path_buf(),
        source,
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp).map_err(io_err)?;
    file.write_all(bytes).map_err(io_err)?;
    if durable {
        file.sync_all().map_err(io_err)?;
    }
    drop(file);
    fs::rename(&tmp, path).map_err(io_err)
}
