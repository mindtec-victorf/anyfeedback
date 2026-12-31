pub mod anyc;
pub mod changes;
pub mod blob;
pub mod cli;
pub mod contract;
pub mod cuts;
pub mod flow;
pub mod freeze;
pub mod images;
pub(crate) mod looks;
pub mod mcp;
pub mod meter;
pub mod migrate;
pub mod node;
pub mod parts;
pub mod server;
pub mod shapes;
pub mod shelf;
pub mod shot;
pub mod squeeze;
pub mod store;
pub mod watches;

use std::fmt;

#[derive(Debug)]
pub enum Error {
    NotFound(String),
    Bad(String),
    Conflict(String),
    TooLarge,
    Internal(String),
    /// The database could not be copied to `to` before a newer format changes it, because of `why`; `needs` is how many bytes the copy takes when the disk has no room for it.
    Copy { needs: Option<u64>, to: std::path::PathBuf, why: String },
    Limit { kind: &'static str, max: u64, value: u64 },
}

impl fmt::Display for Error {
    /// Write the message of the error, prefixed with "not found: " for `NotFound`; for `Limit`, a message for an AI agent saying
    /// which limit of a page or file was passed, by how much, and what to offer the user (see [`Error::limit_message`]).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(m) => write!(f, "not found: {m}"),
            Error::Bad(m) | Error::Conflict(m) | Error::Internal(m) => f.write_str(m),
            Error::TooLarge => f.write_str("request body too large"),
            Error::Copy { needs, to, why } => {
                write!(f, "the database must be copied to {} before this version changes it, and the copy failed: {why}. Nothing was changed", to.display())?;
                needs.map_or(Ok(()), |n| write!(f, "; it needs {} GB free there", gb(n)))
            }
            Error::Limit { kind, max, value } => f.write_str(&Error::limit_message(kind, *max, *value)),
        }
    }
}

/// Return `n` bytes as gigabytes with one decimal, rounded up, such as "2.3".
pub fn gb(n: u64) -> String {
    format!("{:.1}", (n as f64 / 1073741824.0 * 10.0).ceil() / 10.0)
}

impl Error {
    /// Return the message for an AI agent of a limit `kind` ("screens", "area" in px, "page_bytes" or "file_bytes" in bytes)
    /// of at most `max` passed with `value`: what happened in plain words, then to tell the user in their language and what to
    /// offer (a new page, or a new file for "file_bytes").
    pub fn limit_message(kind: &str, max: u64, value: u64) -> String {
        let num = |x: f64| format!("{x:.1}").trim_end_matches(".0").to_string();
        let mb = |n: u64| format!("{} MB", num(n as f64 / 1048576.0));
        let screens = |n: u64| num(n as f64 / (1440.0 * 900.0));
        let tell = "Tell the user in their language and offer to";
        match kind {
            "screens" => format!("This page is full: it holds at most {max} screens and this would make {value}. {tell} put the next screens on a new page."),
            "area" => format!("This page is full: its screens may cover at most the area of {} screens of 1440x900 and this would make the area of {}. {tell} put the next screens on a new page or make the screens smaller.", screens(max), screens(value)),
            "page_bytes" => format!("This page is full: it holds at most {} of screens (HTML and images) and this would make {}. {tell} put the next screens on a new page or use lighter images.", mb(max), mb(value)),
            _ => format!("This file is full: all its pages together hold at most {} of screens (HTML and images) and this would make {}. {tell} start a new file for the next screens or remove screens that are no longer needed.", mb(max), mb(value)),
        }
    }

    /// Return {kind, max, value} for a `Limit` error and null for any other.
    pub fn limit(&self) -> serde_json::Value {
        match self {
            Error::Limit { kind, max, value } => serde_json::json!({"kind": kind, "max": max, "value": value}),
            _ => serde_json::Value::Null,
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

pub const MAX_PAGE_SCREENS: u64 = 120;
pub const MAX_PAGE_AREA: u64 = 300 * 1440 * 900;
pub const MAX_PAGE_BYTES: u64 = 320 * 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 900 * 1024 * 1024;

/// Accept a page (canvas) of `screens` screens, every version of a flow screen counted, covering `area` px with `bytes` bytes
/// of HTML and distinct embedded blobs. Fail with `Limit` for the first limit it passes, in this order: [`MAX_PAGE_SCREENS`]
/// screens ("screens"), [`MAX_PAGE_AREA`] px ("area"), [`MAX_PAGE_BYTES`] bytes ("page_bytes").
pub fn check_page(screens: u64, area: u64, bytes: u64) -> Result<()> {
    for (kind, max, value) in [("screens", MAX_PAGE_SCREENS, screens), ("area", MAX_PAGE_AREA, area), ("page_bytes", MAX_PAGE_BYTES, bytes)] {
        if value > max {
            return Err(Error::Limit { kind, max, value });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_limits_stop_at_each_bound() {
        assert!(check_page(MAX_PAGE_SCREENS, MAX_PAGE_AREA, MAX_PAGE_BYTES).is_ok());
        assert!(check_page(MAX_PAGE_SCREENS + 1, 0, 0).is_err());
        assert!(check_page(1, MAX_PAGE_AREA + 1, 0).is_err());
        assert!(check_page(1, 0, MAX_PAGE_BYTES + 1).is_err());
        assert_eq!((MAX_PAGE_SCREENS, MAX_PAGE_AREA, MAX_PAGE_BYTES, MAX_FILE_BYTES), (120, 300 * 1440 * 900, 320 << 20, 900 << 20));
        let kind = |r: Result<()>| match r { Err(Error::Limit { kind, .. }) => kind, _ => "" };
        assert_eq!(kind(check_page(121, MAX_PAGE_AREA + 1, 0)), "screens");
        assert_eq!(kind(check_page(120, MAX_PAGE_AREA + 1, MAX_PAGE_BYTES + 1)), "area");
        assert_eq!(kind(check_page(120, 0, MAX_PAGE_BYTES + 1)), "page_bytes");
    }

    #[test]
    fn limit_error_names_kind_max_value_and_what_to_do() {
        let e = check_page(121, 0, 0).unwrap_err();
        assert_eq!(e.limit(), serde_json::json!({"kind": "screens", "max": 120, "value": 121}));
        assert_eq!(e.to_string(), "This page is full: it holds at most 120 screens and this would make 121. Tell the user in their language and offer to put the next screens on a new page.");
        assert!(Error::Bad("x".into()).limit().is_null());
        let f = Error::Limit { kind: "file_bytes", max: MAX_FILE_BYTES, value: MAX_FILE_BYTES + 1048576 };
        assert!(f.to_string().contains("at most 900 MB") && f.to_string().contains("901 MB") && f.to_string().contains("new file"));
    }
}
