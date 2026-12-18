use crate::CoreError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectSlug(String);

impl ProjectSlug {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 64 {
            return Err(CoreError::InvalidSlug(raw.to_owned()));
        }
        let mut chars = s.chars();
        let Some(first) = chars.next() else {
            return Err(CoreError::InvalidSlug(raw.to_owned()));
        };
        if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
            return Err(CoreError::InvalidSlug(raw.to_owned()));
        }
        if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(CoreError::InvalidSlug(raw.to_owned()));
        }
        Ok(Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProjectSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for ProjectSlug {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ProjectSlug {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArtifactHash([u8; 32]);

impl ArtifactHash {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn of_slice(data: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(data);
        let out = hasher.finalize();
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&out);
        Self(arr)
    }

    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }

    pub fn short_hex(self) -> String {
        self.to_hex()[..12].to_owned()
    }
}

impl FromStr for ArtifactHash {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        let bytes = hex::decode(trimmed).map_err(|_| CoreError::InvalidHash(s.to_owned()))?;
        if bytes.len() != 32 {
            return Err(CoreError::InvalidHash(s.to_owned()));
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(&bytes);
        Ok(Self(arr))
    }
}

impl fmt::Display for ArtifactHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for ArtifactHash {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for ArtifactHash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_str(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HerdrPaneId(String);

impl HerdrPaneId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 64 {
            return Err(CoreError::InvalidPaneId(raw.to_owned()));
        }
        let mut chars = s.chars();
        let Some(first) = chars.next() else {
            return Err(CoreError::InvalidPaneId(raw.to_owned()));
        };
        if !first.is_ascii_alphanumeric() {
            return Err(CoreError::InvalidPaneId(raw.to_owned()));
        }
        let valid = chars.all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '%' | '-')
        });
        if !valid {
            return Err(CoreError::InvalidPaneId(raw.to_owned()));
        }
        Ok(Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HerdrPaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for HerdrPaneId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for HerdrPaneId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClientRequestId(String);

impl ClientRequestId {
    pub fn parse(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if s.is_empty() || s.len() > 128 {
            return Err(CoreError::InvalidRequestId);
        }
        Ok(Self(s.to_owned()))
    }

    pub fn generate() -> Self {
        Self(format!("req-{}", ulid::Ulid::new()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A path guaranteed to reside inside a canonicalized allowed root with no symlink escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfinedPath {
    root: PathBuf,
    path: PathBuf,
}

impl ConfinedPath {
    /// Validates `candidate` (which may not exist yet, though its parent must exist)
    /// lies strictly inside `allowed_root`, refusing symlinks and `..` traversal.
    pub fn new(allowed_root: &Path, candidate: &Path) -> Result<Self, CoreError> {
        let canonical_root = std::fs::canonicalize(allowed_root)?;
        for comp in candidate.components() {
            if matches!(comp, Component::ParentDir) {
                return Err(CoreError::PathConfined(candidate.to_path_buf()));
            }
        }
        let joined = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            canonical_root.join(candidate)
        };

        // Refuse symlink at target if it already exists.
        if let Ok(meta) = std::fs::symlink_metadata(&joined)
            && meta.file_type().is_symlink()
        {
            return Err(CoreError::PathConfined(joined));
        }

        let parent = joined
            .parent()
            .ok_or_else(|| CoreError::PathConfined(joined.clone()))?;
        let canonical_parent = std::fs::canonicalize(parent)?;
        if !canonical_parent.starts_with(&canonical_root) {
            return Err(CoreError::PathConfined(joined));
        }
        let file_name = joined
            .file_name()
            .ok_or_else(|| CoreError::PathConfined(joined.clone()))?;
        let resolved = canonical_parent.join(file_name);
        if let Ok(meta) = std::fs::symlink_metadata(&resolved)
            && meta.file_type().is_symlink()
        {
            return Err(CoreError::PathConfined(resolved));
        }
        Ok(Self {
            root: canonical_root,
            path: resolved,
        })
    }

    pub fn as_path(&self) -> &Path {
        &self.path
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn relative_to_root(&self) -> PathBuf {
        self.path
            .strip_prefix(&self.root)
            .unwrap_or(&self.path)
            .to_path_buf()
    }
}
