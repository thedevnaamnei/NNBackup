use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MANIFEST: &str = "integrity.json";
pub type Checksum = [u8; 32];

#[derive(Deserialize, Serialize)]
pub struct Manifest {
    version: u32,
    platform: String,
    pub roots: Vec<NativePath>,
    pub files: Vec<TrackedEntry>,
}

impl Manifest {
    pub fn new(sources: &[PathBuf]) -> Self {
        Self {
            version: 1,
            platform: std::env::consts::OS.into(),
            roots: sources
                .iter()
                .map(|path| NativePath::from_path(path))
                .collect(),
            files: Vec::new(),
        }
    }

    pub fn push(&mut self, source: usize, path: &Path, checksum: Option<Checksum>) {
        self.files.push(TrackedEntry {
            source,
            path: NativePath::from_path(path),
            checksum,
        });
    }

    pub fn validate(&self, source_count: usize) -> Result<()> {
        ensure!(
            self.version == 1 && self.platform == std::env::consts::OS,
            "the snapshot uses a different integrity format or OS"
        );
        ensure!(
            self.roots.len() == source_count,
            "the snapshot source list does not match the job"
        );
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
pub struct TrackedEntry {
    pub source: usize,
    pub path: NativePath,
    pub checksum: Option<Checksum>,
}

// Preserve valid native file names, including non-UTF-8 names on Linux.
#[derive(Deserialize, Serialize)]
pub struct NativePath(Vec<u8>);

impl NativePath {
    pub fn from_path(path: &Path) -> Self {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self(
                path.as_os_str()
                    .encode_wide()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            )
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self(path.as_os_str().as_bytes().to_vec())
        }
    }

    pub fn to_path(&self) -> Result<PathBuf> {
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt;
            ensure!(
                self.0.len().is_multiple_of(2),
                "an encoded file name is invalid"
            );
            let wide = self
                .0
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>();
            OsString::from_wide(&wide)
        };
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(self.0.clone())
        };
        Ok(PathBuf::from(name))
    }
}

pub fn digest(bytes: &[u8]) -> Checksum {
    Sha256::digest(bytes).into()
}

pub fn copy(mut reader: impl Read, mut writer: impl Write) -> std::io::Result<Checksum> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            return Ok(hasher.finalize().into());
        }
        writer.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
    }
}

pub async fn copy_async(
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
) -> std::io::Result<Checksum> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            return Ok(hasher.finalize().into());
        }
        writer.write_all(&buffer[..count]).await?;
        hasher.update(&buffer[..count]);
    }
}
