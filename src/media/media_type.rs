use std::fs::{self, File};
use std::io;
use std::io::Read;
use std::path::Path;

use crate::path::AbsolutePath;

use super::raw;

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub enum MediaKind {
    Raw { camera: String },
    Compressed(String),
}

impl MediaKind {
    pub fn name(&self) -> String {
        match self {
            Self::Compressed(fmt) => fmt.clone(),
            Self::Raw { camera } => format!("{camera} Raw"),
        }
    }

    fn detect(path: &Path) -> Option<(Self, Option<(u32, u32)>)> {
        if let Some((camera, size)) = raw::probe(path) {
            return Some((Self::Raw { camera }, Some(size)));
        }

        let reader = image::ImageReader::new(io::BufReader::new(File::open(path).ok()?))
            .with_guessed_format()
            .ok()?;
        let format = reader.format()?;
        if !format.reading_enabled() {
            return None;
        }
        let size = reader.into_dimensions().ok();
        Some((Self::Compressed(format!("{format:?}").to_uppercase()), size))
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Media {
    pub path: AbsolutePath,
    pub kind: MediaKind,
    pub hash: MediaHash,
    /// (width, height) in pixels.
    pub size: Option<(u32, u32)>,
    /// File size in bytes
    pub file_size: Option<u64>,
}

impl Media {
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        let path = path.as_ref();
        let Some((kind, size)) = MediaKind::detect(path) else {
            return None;
        };
        let Ok(hash) = MediaHash::from_file(path) else {
            return None;
        };
        let path = AbsolutePath::canonicalize(path).ok()?;
        let file_size = fs::metadata(&path).map(|m| m.len()).ok();
        Some(Media {
            path,
            kind,
            hash,
            size,
            file_size,
        })
    }

    pub fn is_raw(&self) -> bool {
        matches!(self.kind, MediaKind::Raw { .. })
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    pub fn format(&self) -> String {
        self.kind.name()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaHash(u128);

impl MediaHash {
    pub fn from_file(path: &Path) -> io::Result<Self> {
        Ok(MediaHash(hash_file(path)?))
    }
}

fn hash_file(path: &Path) -> io::Result<u128> {
    let mut file = File::open(path)?;
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.digest128())
}
