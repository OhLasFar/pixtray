//! Storage error type.

/// Failures from the local store: filesystem, `SQLite`, or data issues.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Filesystem failure (create dirs, read/write files, unlink).
    #[error("store io error: {0}")]
    Io(#[from] std::io::Error),

    /// `SQLite` failure.
    #[error("store db error: {0}")]
    Db(#[from] rusqlite::Error),

    /// The disk is full (`SQLITE_FULL`).
    #[error("disk full while writing to the store")]
    DiskFull,

    /// A required environment path (e.g. `%LOCALAPPDATA%`) is missing.
    #[error("cannot resolve the PixTray data directory: {0}")]
    NoDataDir(String),

    /// Stored data could not be decoded (bad enum value, corrupt row).
    #[error("store decode error: {0}")]
    Decode(String),
}

impl From<Error> for pixtray_core::Error {
    fn from(e: Error) -> Self {
        pixtray_core::Error::Store(e.to_string())
    }
}

/// Map `SQLITE_FULL` to [`Error::DiskFull`], pass everything else through.
pub(crate) fn map_db_err(e: rusqlite::Error) -> Error {
    match &e {
        rusqlite::Error::SqliteFailure(err, _) if err.code == rusqlite::ErrorCode::DiskFull => {
            Error::DiskFull
        }
        _ => Error::Db(e),
    }
}
