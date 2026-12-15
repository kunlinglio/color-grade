use std::borrow::Borrow;
use std::fmt;
use std::ops::Deref;
use std::path::{Component, Path, PathBuf};

use anyhow::Context as _;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AbsolutePath(PathBuf);

impl AbsolutePath {
    pub fn canonicalize(path: impl AsRef<Path>) -> std::io::Result<Self> {
        Ok(Self(path.as_ref().canonicalize()?))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl Deref for AbsolutePath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for AbsolutePath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Borrow<Path> for AbsolutePath {
    fn borrow(&self) -> &Path {
        &self.0
    }
}

impl From<AbsolutePath> for PathBuf {
    fn from(path: AbsolutePath) -> Self {
        path.0
    }
}

impl fmt::Display for AbsolutePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}

/// A Path relative to the project root
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectRelPath(PathBuf);

impl ProjectRelPath {
    pub fn parse_str(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let mut components = path.components();

        anyhow::ensure!(
            matches!(components.next(), Some(Component::Normal(_)))
                && components.all(|component| matches!(component, Component::Normal(_))),
            "{} is not a normalized project-relative path",
            path.display(),
        );

        Ok(Self(path.to_path_buf()))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }

    pub fn to_str(&self) -> anyhow::Result<&str> {
        self.0
            .to_str()
            .with_context(|| format!("{} is not valid UTF-8", self.0.display()))
    }
}

impl Deref for ProjectRelPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ProjectRelPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl From<ProjectRelPath> for PathBuf {
    fn from(path: ProjectRelPath) -> Self {
        path.0
    }
}

impl fmt::Display for ProjectRelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectRoot(AbsolutePath);

impl ProjectRoot {
    pub fn new(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let root = AbsolutePath::canonicalize(path)
            .with_context(|| format!("Failed to canonicalize project path {}", path.display()))?;
        Ok(Self(root))
    }

    pub fn relativize(&self, path: &AbsolutePath) -> anyhow::Result<ProjectRelPath> {
        let rel = path
            .as_path()
            .strip_prefix(self.0.as_path())
            .with_context(|| {
                format!(
                    "Media {} is outside project {}",
                    path.display(),
                    self.0.display()
                )
            })?;
        ProjectRelPath::parse_str(rel)
    }

    pub fn resolve(&self, rel: &ProjectRelPath) -> PathBuf {
        self.0.join(rel.as_path())
    }
}

impl Deref for ProjectRoot {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ProjectRoot {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl fmt::Display for ProjectRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}
