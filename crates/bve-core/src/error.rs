//! Error types with file-and-line diagnostics for route parsing and patching.

use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::cst::{CstNodeId, FileId};

/// Errors returned by `bve-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    /// A filesystem operation failed.
    #[error("I/O error for `{path}`: {source}")]
    Io {
        /// The affected path.
        path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// Text could not be decoded from, or losslessly encoded to, its source
    /// encoding.
    #[error("text encoding error for `{path}`: {message}")]
    Encoding {
        /// The affected source or destination path.
        path: PathBuf,
        /// Human-readable explanation.
        message: String,
    },

    /// A route expression or argument was malformed.
    #[error("{path}:{line}: {message}")]
    Syntax {
        /// Source file path.
        path: PathBuf,
        /// One-based source line number.
        line: usize,
        /// Human-readable explanation.
        message: String,
    },

    /// An `$Include` could not be parsed or resolved.
    #[error("{path}:{line}: invalid $Include directive: {message}")]
    InvalidInclude {
        /// The including source file.
        path: PathBuf,
        /// One-based source line number.
        line: usize,
        /// Human-readable explanation.
        message: String,
    },

    /// An `$Include` target could not be read.
    #[error("{path}:{line}: cannot read included file `{include_path}`: {source}")]
    IncludeIo {
        /// The including source file.
        path: PathBuf,
        /// One-based line number of the include.
        line: usize,
        /// The resolved include path.
        include_path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// Includes form a cycle.
    #[error("{path}:{line}: include cycle detected: {chain}")]
    IncludeCycle {
        /// The including source file.
        path: PathBuf,
        /// One-based line number of the cyclic include.
        line: usize,
        /// Human-readable chain of included files/IDs.
        chain: String,
    },

    /// A CST node was not found in any loaded file.
    #[error("CST node {0:?} was not found")]
    UnknownNode(CstNodeId),

    /// A CST file was not found.
    #[error("CST file {0:?} was not found")]
    UnknownFile(FileId),

    /// A command that was expected to exist in the semantic index was absent.
    #[error("{path}:{line}: command at {node:?} is not a {expected} command")]
    WrongCommandKind {
        /// Source path.
        path: PathBuf,
        /// One-based line number.
        line: usize,
        /// Node being edited.
        node: CstNodeId,
        /// Expected command description.
        expected: &'static str,
    },

    /// A spline interval or input profile was invalid.
    #[error("invalid spline: {message}")]
    InvalidSpline {
        /// Explanation of the invalid input.
        message: String,
    },
}

impl CoreError {
    /// Builds a syntax error at a one-based source line.
    #[must_use]
    pub fn syntax(path: &Path, line: usize, message: impl Into<String>) -> Self {
        Self::Syntax {
            path: path.to_path_buf(),
            line,
            message: message.into(),
        }
    }

    /// Builds an include-I/O diagnostic at a one-based source line.
    #[must_use]
    pub fn include_io(path: &Path, line: usize, include_path: &Path, source: io::Error) -> Self {
        Self::IncludeIo {
            path: path.to_path_buf(),
            line,
            include_path: include_path.to_path_buf(),
            source,
        }
    }

    /// Builds an encoding diagnostic for a source or destination path.
    #[must_use]
    pub fn encoding(path: &Path, message: impl Into<String>) -> Self {
        Self::Encoding {
            path: path.to_path_buf(),
            message: message.into(),
        }
    }

    /// Returns the source path associated with this error, when available.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Io { path, .. }
            | Self::Encoding { path, .. }
            | Self::Syntax { path, .. }
            | Self::InvalidInclude { path, .. }
            | Self::IncludeIo { path, .. }
            | Self::IncludeCycle { path, .. }
            | Self::WrongCommandKind { path, .. } => Some(path),
            Self::UnknownNode(_) | Self::UnknownFile(_) | Self::InvalidSpline { .. } => None,
        }
    }

    /// Returns the one-based source line associated with this error, when
    /// available.
    #[must_use]
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Io { .. }
            | Self::Encoding { .. }
            | Self::UnknownNode(_)
            | Self::UnknownFile(_)
            | Self::InvalidSpline { .. } => None,
            Self::Syntax { line, .. }
            | Self::InvalidInclude { line, .. }
            | Self::IncludeIo { line, .. }
            | Self::IncludeCycle { line, .. }
            | Self::WrongCommandKind { line, .. } => Some(*line),
        }
    }
}

/// Convenience result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, CoreError>;
