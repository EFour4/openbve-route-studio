//! Error types with file and line diagnostics for openBVE asset formats.

use std::io;
use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by `bve-formats`.
#[derive(Debug, Error)]
pub enum FormatError {
    /// A filesystem operation failed.
    #[error("I/O error for `{path}`: {source}")]
    Io {
        /// Affected path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// A text asset could not be decoded or re-encoded.
    #[error("text encoding error for `{path}`: {message}")]
    Encoding {
        /// Affected source or destination path.
        path: PathBuf,
        /// Human-readable explanation.
        message: String,
    },

    /// A source line was malformed.
    #[error("{path}:{line}: {message}")]
    Parse {
        /// Source file path.
        path: PathBuf,
        /// One-based line number.
        line: usize,
        /// Explanation of the problem.
        message: String,
    },

    /// A file uses a feature this crate deliberately does not support.
    #[error("unsupported asset `{path}`: {message}")]
    Unsupported {
        /// Affected path.
        path: PathBuf,
        /// Explanation of the unsupported feature.
        message: String,
    },

    /// A texture file or colour-key operation failed.
    #[error("texture error for `{path}`: {message}")]
    Texture {
        /// Affected texture path.
        path: PathBuf,
        /// Explanation of the problem.
        message: String,
    },

    /// A write operation was given an invalid mesh or option value.
    #[error("invalid asset data: {message}")]
    InvalidData {
        /// Explanation of the invalid data.
        message: String,
    },
}

impl FormatError {
    /// Builds a one-based line diagnostic.
    #[must_use]
    pub fn parse(path: &std::path::Path, line: usize, message: impl Into<String>) -> Self {
        Self::Parse {
            path: path.to_path_buf(),
            line,
            message: message.into(),
        }
    }

    /// Builds an encoding diagnostic.
    #[must_use]
    pub fn encoding(path: &std::path::Path, message: impl Into<String>) -> Self {
        Self::Encoding {
            path: path.to_path_buf(),
            message: message.into(),
        }
    }

    /// Builds an invalid-data error.
    #[must_use]
    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::InvalidData {
            message: message.into(),
        }
    }
}

/// Convenience result alias used throughout `bve-formats`.
pub type Result<T> = std::result::Result<T, FormatError>;
