pub mod anyc;
pub mod cli;
pub mod flow;
pub mod freeze;
pub mod mcp;
pub mod server;
pub mod shot;
pub mod store;

use std::fmt;

#[derive(Debug)]
pub enum Error {
    NotFound(String),
    Bad(String),
    Conflict(String),
    TooLarge,
    Internal(String),
}

impl fmt::Display for Error {
    /// Write the message of the error, prefixed with "not found: " for `NotFound`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(m) => write!(f, "not found: {m}"),
            Error::Bad(m) | Error::Conflict(m) | Error::Internal(m) => f.write_str(m),
            Error::TooLarge => f.write_str("request body too large"),
        }
    }
}

impl From<rusqlite::Error> for Error {
    /// Turn a query that found no row into `NotFound` and any other database error into `Internal`.
    fn from(e: rusqlite::Error) -> Self {
        match e {
            rusqlite::Error::QueryReturnedNoRows => Error::NotFound("row".into()),
            other => Error::Internal(other.to_string()),
        }
    }
}

impl From<std::io::Error> for Error {
    /// Turn a file system error into `Internal`.
    fn from(e: std::io::Error) -> Self {
        Error::Internal(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Return the AnyFeedback state directory (ANYFEEDBACK_HOME, or .anyfeedback in the user's home folder), creating it if missing.
pub fn home() -> std::path::PathBuf {
    let p = std::env::var_os("ANYFEEDBACK_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let h = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default();
            std::path::PathBuf::from(h).join(".anyfeedback")
        });
    let _ = std::fs::create_dir_all(&p);
    p
}
