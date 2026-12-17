use serde::Serialize;
use std::path::PathBuf;

/// Errors produced by Knife. Every variant carries a stable machine-readable
/// code (used by the UI to pick the right recovery action) and a message
/// written for end users.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("Network request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Could not read data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Server not found")]
    ServerNotFound,
    #[error("The server is already running")]
    AlreadyRunning,
    #[error("The server is not running")]
    NotRunning,
    #[error("The Minecraft EULA has not been accepted")]
    EulaNotAccepted,
    #[error("Download verification failed for {file}: expected {expected}, got {actual}")]
    ChecksumMismatch { file: String, expected: String, actual: String },
    #[error("The operation was cancelled")]
    Cancelled,
    #[error("No compatible Java runtime was found (Java {required} is required)")]
    JavaNotFound { required: u32 },
    #[error("Path is outside of the server directory")]
    PathOutsideRoot,
    #[error("{path} already exists")]
    AlreadyExists { path: PathBuf },
    #[error("Invalid value for {field}: {message}")]
    Validation { field: String, message: String },
    #[error("{0}")]
    Incompatible(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Install(String),
    #[error("The file was changed by another program since you opened it")]
    Conflict,
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io(_) => "io",
            Error::Http(_) => "network",
            Error::Json(_) => "parse",
            Error::ServerNotFound => "server_not_found",
            Error::AlreadyRunning => "already_running",
            Error::NotRunning => "not_running",
            Error::EulaNotAccepted => "eula_not_accepted",
            Error::ChecksumMismatch { .. } => "checksum_mismatch",
            Error::Cancelled => "cancelled",
            Error::JavaNotFound { .. } => "java_not_found",
            Error::PathOutsideRoot => "path_outside_root",
            Error::AlreadyExists { .. } => "already_exists",
            Error::Validation { .. } => "validation",
            Error::Incompatible(_) => "incompatible",
            Error::Unsupported(_) => "unsupported",
            Error::Install(_) => "install",
            Error::Conflict => "conflict",
            Error::Other(_) => "other",
        }
    }

    /// A short suggestion on how to resolve the error, when one exists.
    pub fn hint(&self) -> Option<String> {
        match self {
            Error::Http(e) if e.is_connect() || e.is_timeout() => {
                Some("Check your internet connection and try again.".into())
            }
            Error::Http(e) if e.status().map(|s| s.as_u16() == 429).unwrap_or(false) => {
                Some("The download service is rate limiting requests. Wait a minute and retry.".into())
            }
            Error::ChecksumMismatch { .. } => {
                Some("The file may have been corrupted in transit. Retry the download.".into())
            }
            Error::JavaNotFound { required } => Some(format!(
                "Enable automatic Java downloads in Settings or install Java {required} and select it in the server's Java settings."
            )),
            Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Some("Knife does not have permission to access this location. Check folder permissions or that no other program has the file open.".into())
            }
            _ => None,
        }
    }

    pub fn other(msg: impl Into<String>) -> Self {
        Error::Other(msg.into())
    }

    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Error::Validation { field: field.into(), message: message.into() }
    }
}

/// Owned, cloneable form of an error as presented to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
}

impl From<&Error> for ErrorInfo {
    fn from(e: &Error) -> Self {
        ErrorInfo { code: e.code().to_string(), message: e.to_string(), hint: e.hint() }
    }
}

impl Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        ErrorInfo::from(self).serialize(serializer)
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
