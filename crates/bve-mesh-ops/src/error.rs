//! Error types for mesh editing and track-spline lofting operations.

use bve_formats::FormatError;
use thiserror::Error;

/// Errors returned by `bve-mesh-ops`.
#[derive(Debug, Error)]
pub enum MeshOpError {
    /// A texture/mesh format operation invoked by lofting or export failed.
    #[error(transparent)]
    Format(#[from] FormatError),

    /// An operation was given invalid geometry, indices, or numeric inputs.
    #[error("invalid mesh operation: {message}")]
    InvalidData {
        /// Human-readable explanation.
        message: String,
    },
}

impl MeshOpError {
    /// Builds an invalid-data diagnostic.
    #[must_use]
    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::InvalidData {
            message: message.into(),
        }
    }
}

/// Convenience result alias for `bve-mesh-ops`.
pub type Result<T> = std::result::Result<T, MeshOpError>;
