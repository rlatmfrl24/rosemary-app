use crate::{database::Database, transfer};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::PathBuf,
};

const DIRECTORY: &str = "thumbnail-cache-v1";
const PNG_PREFIX: &[u8] = b"\x89PNG\r\n\x1a\n";
// A 352×480 thumbnail fits within this limit even with 16-bit RGBA pixels.
const MAX_RECORD_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) struct CacheFile {
    path: PathBuf,
    _directories: transfer::Directories,
}

impl CacheFile {
    pub(crate) fn open(database: &Database, file_id: &str, create: bool) -> Option<Self> {
        let directory = database.path.parent()?.join(DIRECTORY);
        if !create && !directory.exists() {
            return None;
        }
        let directories = transfer::directories(&directory, create).ok()?;
        let key = Sha256::digest(file_id.as_bytes());
        Some(Self {
            path: directory.join(format!("{key:x}.preview")),
            _directories: directories,
        })
    }

    pub(crate) fn read(&self, stamp: &str) -> Option<Vec<u8>> {
        let file = transfer::locked_file(&self.path, false).ok()?;
        let mut entry = Vec::new();
        file.take(MAX_RECORD_BYTES + 1)
            .read_to_end(&mut entry)
            .ok()?;
        if entry.len() as u64 > MAX_RECORD_BYTES {
            return None;
        }
        let mut parts = entry.splitn(3, |byte| *byte == b'\n');
        let recorded_stamp = parts.next()?;
        let digest = parts.next()?;
        let png = parts.next()?;
        if recorded_stamp != stamp.as_bytes() || !png.starts_with(PNG_PREFIX) {
            return None;
        }
        let expected = format!("{:x}", Sha256::digest(png));
        (digest == expected.as_bytes()).then(|| png.to_vec())
    }

    pub(crate) fn write(&self, stamp: &str, png: &[u8]) -> io::Result<()> {
        let header = format!("{stamp}\n{:x}\n", Sha256::digest(png));
        if (header.len() + png.len()) as u64 > MAX_RECORD_BYTES {
            return Ok(());
        }
        let mut output = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        output.write_all(header.as_bytes())?;
        output.write_all(png)?;
        output.as_file().sync_all()?;
        output.persist(&self.path).map(|_| ()).map_err(|e| e.error)
    }
}

#[cfg(windows)]
pub(crate) fn remove(database: &Database, file_id: &str) {
    if let Some(entry) = CacheFile::open(database, file_id, false) {
        let _ = std::fs::remove_file(&entry.path);
    }
}
