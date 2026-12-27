//! Native SMB shares through an in-process client. Every `smb2` type stays in
//! this module. Paths are relative to the share root and keep the spelling the
//! server lists, with no Unicode normalization.
mod client;
mod password;
mod server;
mod url;

pub use client::{Client, File, Purpose, Upload, client, forget, shares};
pub use password::Password;
pub use server::Server;
pub use url::{Location, is_url};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    NotFound,
    /// Offline, disconnected or busy. Retry later.
    Unreachable,
    /// An open file was replaced or changed on the server. Open it again.
    Changed,
    Denied,
    /// The name is taken.
    Taken,
    Full,
    /// The two names lie on different disks of the share.
    OtherDisk,
    NotEmpty,
    Other,
}

impl Kind {
    /// The problem code that the admin API and the CLI report.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unreachable => "smb_unreachable",
            Self::Denied => "smb_denied",
            Self::NotFound => "smb_not_found",
            Self::Changed
            | Self::Taken
            | Self::Full
            | Self::OtherDisk
            | Self::NotEmpty
            | Self::Other => "smb_failed",
        }
    }
}

#[derive(Debug)]
pub struct Error {
    pub kind: Kind,
    message: String,
}

impl Error {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<smb2::Error> for Error {
    fn from(error: smb2::Error) -> Self {
        use smb2::ErrorKind::*;
        let kind = match error.kind() {
            _ if error.status().is_some_and(|s| s.0 == 0xC000_00D4) => Kind::OtherDisk,
            _ if error.status().is_some_and(|s| s.0 == 0xC000_0101) => Kind::NotEmpty,
            NotFound | InvalidName | NotADirectory | IsADirectory => Kind::NotFound,
            AccessDenied | AuthRequired | SigningRequired | GuestSessionRefused => Kind::Denied,
            FileChanged => Kind::Changed,
            AlreadyExists => Kind::Taken,
            DiskFull => Kind::Full,
            ConnectionLost | TimedOut | SessionExpired | HostLookupFailed | SharingViolation
            | DfsTargetUnreachable => Kind::Unreachable,
            _ if error.is_retryable() => Kind::Unreachable,
            _ => Kind::Other,
        };
        // Client errors may carry login details. Report only the error category.
        Self::new(kind, kind.code())
    }
}

/// A listed or stat'ed name. Times are nanoseconds since the Unix epoch.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    /// A junction, symlink or other reparse point. Do not descend into it.
    pub reparse: bool,
    pub size: u64,
    pub modified_ns: Option<i64>,
    /// ChangeTime. Some servers report one value for every file, so treat it as a hint.
    pub changed_ns: Option<i64>,
    pub created_ns: Option<i64>,
    /// The server's file ID. Unique within one volume.
    pub file_id: Option<u64>,
}

/// Check the requested directory without scanning or using the client pool.
pub async fn directory(server: Server, path: &str) -> Result<(), Error> {
    let entry = client::probe_directory(server, path).await?;
    if entry.is_dir && !entry.reparse {
        Ok(())
    } else {
        Err(Error::new(Kind::NotFound, "not a directory"))
    }
}

fn nanos(time: smb2::pack::FileTime) -> Option<i64> {
    // FILETIME counts 100 ns ticks from 1601. Zero means unset.
    const UNIX: i64 = 116_444_736_000_000_000;
    i64::try_from(time.0)
        .ok()
        .filter(|ticks| *ticks != 0)?
        .checked_sub(UNIX)?
        .checked_mul(100)
}
