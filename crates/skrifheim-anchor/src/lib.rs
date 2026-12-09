#![no_std]
#![forbid(unsafe_code)]
//! Portable contract only. No local or production witness is supplied.

extern crate alloc;
mod root;
mod witness;
pub use root::{Advance, AnchoredDatabaseRoot, RootState, compare_and_advance};
pub use witness::{
    AnchorClient, AuthenticatedObservation, FreshnessAnchor, WitnessAuthenticator, WitnessBinding,
    WitnessReply, WitnessRequest,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AnchorError {
    Invalid,
    WrongBinding,
    Authentication,
    Unavailable,
    Timeout,
    Ambiguous,
    Stale,
    Conflict,
    ChainMismatch,
    LocalAhead,
    MissingHistory,
}

pub type Result<T> = core::result::Result<T, AnchorError>;

/// Explicit historical metadata inspection, not authorization to read data,
/// execute queries, reset a witness, or install an active root.
pub struct HistoricalInspection<'a>(&'a AnchoredDatabaseRoot);

impl<'a> HistoricalInspection<'a> {
    pub fn open(
        database: skrifheim_core::DatabaseId,
        root: &'a AnchoredDatabaseRoot,
    ) -> Result<Self> {
        if database != root.database() {
            return Err(AnchorError::WrongBinding);
        }
        Ok(Self(root))
    }

    pub fn root(&self) -> &AnchoredDatabaseRoot {
        self.0
    }
}

impl From<skrifheim_core::SkrifheimError> for AnchorError {
    fn from(_: skrifheim_core::SkrifheimError) -> Self {
        Self::Invalid
    }
}
