use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, Clone, Serialize, Deserialize, thiserror::Error, TS)]
#[error("{message}")]
pub struct AppError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl AppError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retryable: false,
        }
    }
    pub fn retryable(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retryable: true,
        }
    }
}
impl From<fjall::Error> for AppError {
    fn from(e: fjall::Error) -> Self {
        Self::new("database", e.to_string())
    }
}
impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::new("filesystem", e.to_string())
    }
}
impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::new("invalid_data", e.to_string())
    }
}
impl From<reqwest::Error> for AppError {
    fn from(e: reqwest::Error) -> Self {
        // reqwest errors can contain credential-bearing query strings.
        if e.is_timeout() {
            Self::retryable(
                "timeout",
                "The service timed out. Check its address and connectivity.",
            )
        } else if e.is_connect() {
            Self::retryable(
                "connection",
                "Cannot connect to the service. Check its address and connectivity.",
            )
        } else {
            Self::new("network", "The service returned an invalid response.")
        }
    }
}
