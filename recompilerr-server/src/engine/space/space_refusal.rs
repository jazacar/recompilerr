use crate::data::model::coded_error::CodedError;
use crate::data::model::error_code::ErrorCode;
use crate::engine::space::disk_place::DiskPlace;
use crate::util::gigabytes::{gigabytes, gigabytes_rounded_up};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    /// Not even with nothing else on the disk that can go away
    NeverFits,
    /// It can fit when other work ends
    InUse,
    /// It would fit, but a build waits for that space. With its game.
    BuildWaiting(String),
    /// Other work changes what it needs all the time, so nobody knows if it fits
    DiskBusy,
}

/// Why a request did not get its space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceRefusal {
    pub reason: RefusalReason,
    pub place: DiskPlace,
    pub needed_bytes: u64,
    /// 0 if it is not known (`DiskBusy`)
    pub missing_bytes: u64,
    /// Who uses the disk, and how much
    pub holders: Vec<(String, u64)>,
}

impl SpaceRefusal {
    pub fn can_fit_later(&self) -> bool {
        self.reason != RefusalReason::NeverFits
    }

    /// Why a build fails.
    pub fn build_failure(&self) -> String {
        if self.reason == RefusalReason::DiskBusy {
            return format!("Other work is using the disk of the {} now. Try again.", self.place.name());
        }
        format!(
            "Not enough disk space to build: it needs at least {} in the {}, and {} are missing even \
             without build caches and other work. Free up space and try again.",
            gigabytes(self.needed_bytes),
            self.place.name(),
            gigabytes_rounded_up(self.missing_bytes)
        )
    }

    /// Why a build waits.
    pub fn waiting_note(&self) -> String {
        if self.reason == RefusalReason::DiskBusy {
            return format!(
                "Waiting for disk space: other work is using the disk of the {} now. The build starts \
                 when there is enough.",
                self.place.name()
            );
        }
        let holders: Vec<String> = self
            .holders
            .iter()
            .map(|(name, bytes)| format!("{} ({})", name, gigabytes(*bytes)))
            .collect();
        format!(
            "Waiting for disk space: {} are missing in the {}. In use by: {}. The build starts when \
             there is enough.",
            gigabytes_rounded_up(self.missing_bytes),
            self.place.name(),
            if holders.is_empty() { "other work".to_string() } else { holders.join("; ") }
        )
    }

    /// For the client that sends or imports a file.
    pub fn file_error(&self) -> CodedError {
        let missing = gigabytes_rounded_up(self.missing_bytes);
        let error = match &self.reason {
            RefusalReason::DiskBusy => {
                return CodedError::new(
                    ErrorCode::DiskBusy,
                    format!(
                        "Other work is using the disk of the {} now, so the space for this file cannot \
                         be reserved. Try again in a moment.",
                        self.place.name()
                    ),
                );
            }
            RefusalReason::NeverFits => CodedError::new(
                ErrorCode::DiskSpaceInsufficient,
                format!(
                    "There is not enough disk space for this file: {} are missing in the {}. Free up \
                     space and try again.",
                    missing,
                    self.place.name()
                ),
            ),
            RefusalReason::InUse => CodedError::new(
                ErrorCode::DiskSpaceReserved,
                format!(
                    "There is no disk space for this file now: {} are missing in the {}, because \
                     running work needs them. Try again when it ends.",
                    missing,
                    self.place.name()
                ),
            ),
            RefusalReason::BuildWaiting(title) => CodedError::new(
                ErrorCode::DiskSpaceReserved,
                format!(
                    "The build of {} is waiting for the disk space that this file needs ({} are \
                     missing in the {}). Try again when that build ends, or cancel it.",
                    title,
                    missing,
                    self.place.name()
                ),
            ),
        };
        error.with("missing_bytes", self.missing_bytes)
    }
}
