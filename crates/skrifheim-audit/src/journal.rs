//! Portable audit journal v1. One operation per tenant/stream generation.
//! Inputs are commitments, not plaintext payloads or proof of policy authority.
use core::num::{NonZeroU64, NonZeroU128};
use skrifheim_core::{ActorId, FactId, PolicyId, TenantId, TxId};
use skrifheim_crypto::{
    CryptoTranscript, DigestProvider, DigestStrength, DigestValue, TranscriptKind,
};

mod codec;
mod evidence;
mod log;
mod transition;
pub use codec::{decode_entry, encode_entry};
pub use evidence::{
    NoReleaseReason, Outcome, PrefixUnknownReason, ReleasePrefixEvidence, Terminal,
};
pub use log::{
    AuditAuthority, AuditBarrier, AuditSink, AuditVerifier, JournalVerifier, JournalWriter,
    SignedRecord,
};
pub use transition::batch_payload_digest;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JournalError {
    Invalid,
    Limit,
    Authority,
    Durability,
    Poisoned,
    Integrity,
}
pub type Result<T> = core::result::Result<T, JournalError>;
impl From<skrifheim_core::SkrifheimError> for JournalError {
    fn from(_: skrifheim_core::SkrifheimError) -> Self {
        Self::Invalid
    }
}

/// v1 internal commitments use full-width SHA3-512. No automatic profile
/// selection from records. The external anchor root uses its provisioned policy.
#[derive(Clone, Copy)]
pub struct Commitment(pub [u8; 64]);
impl Commitment {
    pub fn matches(self, other: Self) -> bool {
        let value = |s: Self| DigestValue::Bytes64 {
            strength: DigestStrength::Sha3_512,
            bytes: s.0,
        };
        value(self).structurally_equal_ct(&value(other))
    }
}
fn transcript(role: u8, fields: &[&[u8]]) -> Result<CryptoTranscript> {
    let mut t = CryptoTranscript::new(TranscriptKind::Audit);
    t.field(1, b"skrifheim/audit-journal/v1")?;
    t.field(2, &[role])?;
    for (i, field) in fields.iter().enumerate() {
        t.field(
            u16::try_from(i + 3).map_err(|_| JournalError::Limit)?,
            field,
        )?;
    }
    Ok(t)
}
fn hash(d: &impl DigestProvider, role: u8, fields: &[&[u8]]) -> Result<Commitment> {
    match d.compute(DigestStrength::Sha3_512, &transcript(role, fields)?)? {
        DigestValue::Bytes64 {
            strength: DigestStrength::Sha3_512,
            bytes,
        } => Ok(Commitment(bytes)),
        _ => Err(JournalError::Integrity),
    }
}

#[derive(Clone, Copy)]
pub struct StreamScope {
    pub tenant: TenantId,
    pub stream: NonZeroU128,
    pub generation: NonZeroU64,
    pub operation: NonZeroU128,
    pub predecessor_manifest: Commitment,
    pub manifest_generation: u64,
    pub previous_segment: Option<Commitment>,
    pub policy_epoch: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Profile {
    Standard = 1,
    High = 2,
}
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AdminKind {
    PolicyDecision = 1,
    PolicyChange,
    KeyLifecycle,
    BackupRestore,
    BreakGlass,
    Declassification,
    Operator,
    Release,
}
#[derive(Clone, Copy)]
pub enum Action {
    Read(Profile),
    FactWrite {
        fact: FactId,
        tx: TxId,
    },
    WorldPromotion {
        source: Commitment,
        target: Commitment,
        base: Commitment,
        tx: TxId,
    },
    Administrative {
        kind: AdminKind,
        tx: TxId,
        target: Commitment,
        approval: Commitment,
    },
}
#[derive(Clone, Copy)]
pub struct AuditIntent {
    pub actor: ActorId,
    pub policy: PolicyId,
    pub occurred_at: u64,
    pub trusted_time_evidence: Commitment,
    pub protected_details: Commitment,
    pub action: Action,
}
#[derive(Clone, Copy)]
pub struct ReadReleasePermit {
    /// Authorized result shape; an unmarked nonempty result cannot close as empty.
    pub empty_result: bool,
    pub snapshot: Commitment,
    pub query: Commitment,
    pub plan: Commitment,
    pub label: Commitment,
    pub response_stream: NonZeroU128,
    pub expires_at: u64,
    pub revocation_epoch: u64,
}
/// Values resolved by trusted host policy/time, not by the requesting client.
#[derive(Clone, Copy)]
pub struct ReleaseCheck {
    pub time: u64,
    pub policy_epoch: u64,
    pub revocation_epoch: u64,
}
#[derive(Clone, Copy)]
pub struct BatchMayRelease {
    pub check: ReleaseCheck,
    pub sequence: u64,
    pub previous: Option<Commitment>,
    pub payload: Commitment,
    pub items: u64,
    pub encoded_bytes: u64,
}
#[derive(Clone, Copy)]
pub struct WriteCommitReceipt {
    pub tx: TxId,
    pub wal_root: Commitment,
    pub world_revision: Commitment,
    pub output_generation: u64,
}
#[derive(Clone, Copy)]
pub enum Entry {
    Intent(AuditIntent),
    Permit(ReadReleasePermit),
    ReleaseStarted(ReleaseCheck),
    Batch(BatchMayRelease),
    Terminal(Terminal),
    Write(WriteCommitReceipt),
    AdministrativeReceipt {
        commit: WriteCommitReceipt,
        outcome_proof: Commitment,
    },
}
