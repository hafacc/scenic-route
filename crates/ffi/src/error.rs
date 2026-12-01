//! The one error every call can raise.

use std::fmt;

use scenic_core::{DecodeError, SnapFailure};

/// One end of a trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TripEnd {
    /// Where the trip starts.
    Start,
    /// Where it goes.
    Destination,
}

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum ScenicError {
    /// A file the app named could not be read.
    Read {
        /// The path.
        path: String,
        /// The system's reason.
        reason: String,
    },
    /// A data file the app was asked for could not be fetched.
    Fetch {
        /// The data path.
        path: String,
        /// The system's reason.
        reason: String,
    },
    /// A file is a newer format than this core reads; the app needs an update.
    TooNew {
        /// Which format.
        format: String,
        /// The version the file says it is.
        found: u32,
        /// The newest version this core reads.
        supported: u32,
    },
    /// A file is not what the core expected: wrong tag, old version, cut short or inconsistent.
    Decode {
        /// What was wrong.
        reason: String,
    },
    /// No walking edge near the start.
    StartTooFar,
    /// No walking edge near the destination.
    DestTooFar,
    /// The two ends lie in no shared component.
    Disconnected,
    /// An edge from another graph, such as a route kept across a data update; snap the trip again.
    StaleEdge {
        /// The edge asked for.
        edge: u32,
        /// How many edges the loaded graph has.
        edge_count: u32,
    },
    /// A newer plan, or `cancel_plans`, overtook this one.
    Cancelled,
    /// A trip's end lies outside the region's bounds.
    OutsideRegion {
        /// Which end.
        end: TripEnd,
    },
}

impl fmt::Display for ScenicError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, reason } | Self::Fetch { path, reason } => {
                write!(formatter, "{path}: {reason}")
            }
            Self::TooNew {
                format,
                found,
                supported,
            } => write!(
                formatter,
                "{format} version {found} is newer than this core reads ({supported})"
            ),
            Self::Decode { reason } => formatter.write_str(reason),
            Self::StartTooFar => formatter.write_str("no walking edge near the start"),
            Self::DestTooFar => formatter.write_str("no walking edge near the destination"),
            Self::Disconnected => formatter.write_str("the two ends are not connected"),
            Self::StaleEdge { edge, edge_count } => write!(
                formatter,
                "edge {edge} is not in the loaded graph of {edge_count} edges"
            ),
            Self::Cancelled => formatter.write_str("a newer plan overtook this one"),
            Self::OutsideRegion { end } => write!(formatter, "the {end:?} is outside the region"),
        }
    }
}

impl std::error::Error for ScenicError {}

impl From<DecodeError> for ScenicError {
    fn from(error: DecodeError) -> Self {
        match error {
            DecodeError::TooNew {
                format,
                found,
                supported,
            } => Self::TooNew {
                format: format.to_owned(),
                found,
                supported,
            },
            other => Self::Decode {
                reason: other.to_string(),
            },
        }
    }
}

impl From<SnapFailure> for ScenicError {
    fn from(failure: SnapFailure) -> Self {
        match failure {
            SnapFailure::StartTooFar => Self::StartTooFar,
            SnapFailure::DestTooFar => Self::DestTooFar,
            SnapFailure::Disconnected => Self::Disconnected,
        }
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for ScenicError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Fetch {
            path: String::new(),
            reason: error.reason,
        }
    }
}
