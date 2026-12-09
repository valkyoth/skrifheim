use super::Commitment;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Outcome {
    Denied = 1,
    FailedBeforePermit,
    ExpiredUnused,
    CancelledBeforeRelease,
    Completed,
    Partial,
    FailedAfterStart,
    Disconnected,
    Indeterminate,
}
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NoReleaseReason {
    Denied = 1,
    FailedBeforePermit,
    ExpiredUnused,
    CancelledBeforeRelease,
}
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PrefixUnknownReason {
    UnmarkedStream = 1,
    Interrupted,
}
#[derive(Clone, Copy)]
pub enum ReleasePrefixEvidence {
    NoRelease(NoReleaseReason),
    ExactZero {
        result: Commitment,
    },
    Exact {
        last_sequence: u64,
        last_marker: Commitment,
        items: u64,
        encoded_bytes: u64,
        batch_root: Commitment,
    },
    Unknown(PrefixUnknownReason),
}
#[derive(Clone, Copy)]
pub struct Terminal {
    pub outcome: Outcome,
    pub evidence: ReleasePrefixEvidence,
    pub time: u64,
    pub denial_proof: Option<Commitment>,
}
