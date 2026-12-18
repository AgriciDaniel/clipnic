use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid project slug '{0}': must match [a-z0-9][a-z0-9-]{{0,63}}")]
    InvalidSlug(String),

    #[error("invalid sha256 hex digest '{0}'")]
    InvalidHash(String),

    #[error("invalid herdr pane id '{0}'")]
    InvalidPaneId(String),

    #[error("invalid client request id: cannot be empty or exceed 128 chars")]
    InvalidRequestId,

    #[error("path escape or symlink refused: {0}")]
    PathConfined(PathBuf),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}
