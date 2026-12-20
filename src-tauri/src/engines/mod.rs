pub mod font_manager;
pub mod ghostscript;
pub mod libreoffice;
pub mod office_rust;
pub mod pdf_editor;
pub mod pdf_image;
pub mod qpdf;

use serde::Serialize;
use std::path::PathBuf;
use thiserror::Error;
use tokio::sync::watch;

/// Minimum supported engine versions.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct VersionRequirement {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl VersionRequirement {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn is_satisfied_by(&self, version: (u32, u32, u32)) -> bool {
        version >= (self.major, self.minor, self.patch)
    }
}

/// Standardized error type for all PDF engine adapters.
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("Engine '{engine}' executable was not found")]
    NotFound { engine: String },

    #[error("Engine '{engine}' version '{found}' does not meet minimum requirement {required}")]
    UnsupportedVersion {
        engine: String,
        found: String,
        required: String,
    },

    #[error("Failed to launch engine '{engine}': {reason}")]
    SpawnFailed { engine: String, reason: String },

    #[error("Engine '{engine}' exited with code {code:?}: {stderr}")]
    ExecutionFailed {
        engine: String,
        code: Option<i32>,
        stderr: String,
    },

    #[error("Engine '{engine}' task was cancelled")]
    Cancelled { engine: String },

    #[error("Invalid input or path: {0}")]
    InvalidInput(String),
}

/// Cancellation token passed to engine operations.
#[derive(Debug, Clone)]
pub struct CancellationToken {
    rx: watch::Receiver<bool>,
}

impl CancellationToken {
    pub fn pair() -> (watch::Sender<bool>, Self) {
        let (tx, rx) = watch::channel(false);
        (tx, Self { rx })
    }

    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn cancelled(&mut self) {
        if *self.rx.borrow() {
            return;
        }
        while self.rx.changed().await.is_ok() {
            if *self.rx.borrow() {
                return;
            }
        }
        std::future::pending::<()>().await;
    }
}

/// Diagnostic status reported to the UI for each engine.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub version: Option<String>,
    pub executable_path: Option<String>,
    pub license: String,
    pub bundled: bool,
    pub note: Option<String>,
}

/// Common trait for external PDF engine adapters.
#[allow(async_fn_in_trait)]
pub trait PdfEngineAdapter {
    type Input;
    type Output;

    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn min_version(&self) -> VersionRequirement;
    fn locate_executable(&self) -> Option<PathBuf>;
    async fn inspect(&self) -> EngineStatus;
    async fn execute(
        &self,
        input: Self::Input,
        cancel: CancellationToken,
    ) -> Result<Self::Output, EngineError>;
}
