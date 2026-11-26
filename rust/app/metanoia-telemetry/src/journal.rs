use crate::event::Event;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Append-only NDJSON journal. When a write would pass `max_bytes`, the current
/// file moves to `journal.ndjson.1` (replacing any older rotation) and a new file starts.
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    max_bytes: u64,
    file: File,
    size: u64,
}

impl Journal {
    pub const FILE_NAME: &'static str = "journal.ndjson";

    pub fn open(dir: &Path, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(Self::FILE_NAME);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            max_bytes,
            file,
            size,
        })
    }

    pub fn append(&mut self, event: &Event) -> io::Result<()> {
        let mut line = serde_json::to_vec(event).map_err(io::Error::other)?;
        line.push(b'\n');
        let len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        if self.size > 0 && self.size.saturating_add(len) > self.max_bytes {
            self.rotate()?;
        }
        self.file.write_all(&line)?;
        self.size = self.size.saturating_add(len);
        Ok(())
    }

    /// Every readable event with `ts_ms >= since_ms`, oldest first, across the rotated and current files.
    /// Malformed lines are skipped.
    pub fn read_since(&self, since_ms: u64) -> io::Result<Vec<Event>> {
        let mut out = Vec::new();
        for path in [self.rotated_path(), self.path.clone()] {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let text = String::from_utf8_lossy(&bytes);
            out.extend(
                text.lines()
                    .filter_map(|line| serde_json::from_str::<Event>(line).ok())
                    .filter(|e| e.ts_ms >= since_ms),
            );
        }
        Ok(out)
    }

    fn rotated_path(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".1");
        PathBuf::from(name)
    }

    fn rotate(&mut self) -> io::Result<()> {
        fs::rename(&self.path, self.rotated_path())?;
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = 0;
        Ok(())
    }
}
