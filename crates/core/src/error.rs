use std::fmt;

/// Why a file handed to the core could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The file does not start with the expected four-byte tag.
    BadMagic {
        /// The tag the format expects.
        expected: &'static str,
    },
    /// The file is a format version this core does not read.
    UnsupportedVersion {
        /// Which format.
        format: &'static str,
        /// The version the file says it is.
        found: u32,
        /// The version this core reads.
        supported: u32,
    },
    /// The file is a newer version than this core knows; the app needs an update.
    TooNew {
        /// Which format.
        format: &'static str,
        /// The version the file says it is.
        found: u32,
        /// The newest version this core reads.
        supported: u32,
    },
    /// A read ran past the end of the bytes or of a section.
    Truncated {
        /// What was being read.
        what: &'static str,
    },
    /// The bytes are well formed but disagree with themselves or with another input.
    Invalid(String),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadMagic { expected } => write!(formatter, "not a {expected} file"),
            Self::UnsupportedVersion {
                format,
                found,
                supported,
            } => write!(
                formatter,
                "{format} version {found} is not supported (this core reads {supported})"
            ),
            Self::TooNew {
                format,
                found,
                supported,
            } => write!(
                formatter,
                "{format} version {found} is newer than this core reads ({supported})"
            ),
            Self::Truncated { what } => write!(formatter, "{what} runs past the end of the bytes"),
            Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Checks a format's version, telling a file too new to read from one too old.
pub(crate) fn check_version(
    format: &'static str,
    found: u32,
    supported: u32,
) -> Result<(), DecodeError> {
    if found > supported {
        Err(DecodeError::TooNew {
            format,
            found,
            supported,
        })
    } else if found != supported {
        Err(DecodeError::UnsupportedVersion {
            format,
            found,
            supported,
        })
    } else {
        Ok(())
    }
}
