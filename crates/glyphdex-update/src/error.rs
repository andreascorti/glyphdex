use std::fmt;

/// Everything that can go wrong between a check and a staged update.
#[derive(Debug)]
pub enum Error {
    /// The network request failed (curl missing, no connection, bad status).
    Network(String),
    /// The manifest or one of its fields is malformed.
    Manifest(String),
    /// The manifest has no entry for this platform.
    NoPlatform(String),
    /// The release has no signature file: unsigned releases are ignored.
    Unsigned,
    /// A signature does not verify against any trusted key.
    BadSignature(String),
    /// The downloaded file has the wrong size or hash.
    Integrity(String),
    /// The archive is malformed or unsafe.
    Archive(String),
    /// The swap failed or the new version did not start.
    Install(String),
    Io(std::io::Error),
}

impl Error {
    /// True when the release was published without a signature.
    pub fn is_unsigned(&self) -> bool {
        matches!(self, Error::Unsigned)
    }
}

/// Why an update could not be installed, in the terms a person understands.
/// The raw error stays in the log and the Details line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// The download is damaged (wrong size, hash or archive).
    Corrupt,
    /// The download does not verify against the signing key.
    Signature,
    /// The connection failed.
    Network,
    /// The disk or its permissions got in the way.
    Disk,
    Other,
}

impl FailureKind {
    pub const ALL: [FailureKind; 5] = [
        FailureKind::Corrupt,
        FailureKind::Signature,
        FailureKind::Network,
        FailureKind::Disk,
        FailureKind::Other,
    ];

    /// The word stored in the state file.
    pub fn as_str(self) -> &'static str {
        match self {
            FailureKind::Corrupt => "corrupt",
            FailureKind::Signature => "signature",
            FailureKind::Network => "network",
            FailureKind::Disk => "disk",
            FailureKind::Other => "other",
        }
    }

    /// Unknown words read as `Other`.
    pub fn parse(s: &str) -> FailureKind {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .unwrap_or(FailureKind::Other)
    }

    /// The cause, without a full stop.
    pub fn reason(self) -> &'static str {
        match self {
            FailureKind::Corrupt => "the download was damaged",
            FailureKind::Signature => "the download did not match its signature",
            FailureKind::Network => "the connection was lost, check your network",
            FailureKind::Disk => {
                "Glyphdex could not write the update, check free space and permissions"
            }
            FailureKind::Other => "something unexpected went wrong",
        }
    }

    /// The one sentence every surface shows for a failed update.
    pub fn message(self, version: &str) -> String {
        format!(
            "Update {version} could not be installed: {}. Nothing was changed.",
            self.reason()
        )
    }
}

impl Error {
    pub fn failure_kind(&self) -> FailureKind {
        match self {
            Error::Integrity(_) | Error::Archive(_) => FailureKind::Corrupt,
            Error::BadSignature(_) => FailureKind::Signature,
            Error::Network(_) => FailureKind::Network,
            Error::Io(_) | Error::Install(_) => FailureKind::Disk,
            Error::Manifest(_) | Error::NoPlatform(_) | Error::Unsigned => FailureKind::Other,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Network(m) => write!(f, "network error: {m}"),
            Error::Manifest(m) => write!(f, "invalid update manifest: {m}"),
            Error::NoPlatform(p) => write!(f, "no update for platform {p}"),
            Error::Unsigned => write!(f, "the release is not signed"),
            Error::BadSignature(m) => write!(f, "bad signature: {m}"),
            Error::Integrity(m) => write!(f, "the download is corrupt: {m}"),
            Error::Archive(m) => write!(f, "invalid update archive: {m}"),
            Error::Install(m) => write!(f, "{m}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_map_to_kinds() {
        let k = |e: Error| e.failure_kind();
        assert_eq!(k(Error::Integrity("sha256".into())), FailureKind::Corrupt);
        assert_eq!(k(Error::Archive("x".into())), FailureKind::Corrupt);
        assert_eq!(k(Error::BadSignature("x".into())), FailureKind::Signature);
        assert_eq!(k(Error::Network("x".into())), FailureKind::Network);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(k(Error::Io(denied)), FailureKind::Disk);
        assert_eq!(k(Error::Install("swap".into())), FailureKind::Disk);
        assert_eq!(k(Error::Manifest("x".into())), FailureKind::Other);
    }

    #[test]
    fn wording_per_kind() {
        let m = |k: FailureKind| k.message("0.9.0");
        assert_eq!(
            m(FailureKind::Signature),
            "Update 0.9.0 could not be installed: the download did not match its signature. Nothing was changed."
        );
        assert!(m(FailureKind::Corrupt).contains("damaged"));
        assert!(m(FailureKind::Network).contains("network"));
        assert!(m(FailureKind::Disk).contains("free space and permissions"));
        assert!(m(FailureKind::Other).contains("unexpected"));
        for k in FailureKind::ALL {
            assert_eq!(FailureKind::parse(k.as_str()), k);
        }
        assert_eq!(FailureKind::parse("???"), FailureKind::Other);
    }
}
