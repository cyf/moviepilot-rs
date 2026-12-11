//! JSON document codec and Fjall error mapping.
use crate::{AppError, Result};
use serde::{de::DeserializeOwned, Serialize};

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(value)?)
}

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    Ok(serde_json::from_slice(bytes)?)
}

pub fn map_err(error: fjall::Error) -> AppError {
    match error {
        fjall::Error::Io(io) => AppError::new("database", io.to_string()),
        other => AppError::new("database", other.to_string()),
    }
}

pub fn conflict() -> AppError {
    AppError::retryable(
        "database_conflict",
        "The database changed concurrently. Retry the operation.",
    )
}
