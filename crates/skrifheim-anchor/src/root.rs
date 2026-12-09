use crate::{AnchorError, Result};
use core::{fmt, num::NonZeroU64};
use skrifheim_core::DatabaseId;
use skrifheim_crypto::{
    AnchorDigest, AuditRootDigest, CryptoTranscript, DigestPolicy, DigestProvider, DigestStrength,
    KeyStateDigest, ManifestDigest, TranscriptKind,
};

#[derive(Clone)]
pub struct RootState {
    pub manifest: ManifestDigest,
    pub policy_epoch: u64,
    pub key_state: KeyStateDigest,
    pub audit_root: AuditRootDigest,
}

#[derive(Clone)]
pub struct AnchoredDatabaseRoot {
    database: DatabaseId,
    generation: NonZeroU64,
    state: RootState,
    previous: Option<AnchorDigest>,
}

impl fmt::Debug for AnchoredDatabaseRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AnchoredDatabaseRoot(<redacted>)")
    }
}

pub(super) fn profile_tag(policy: DigestPolicy) -> u8 {
    match policy.strength() {
        DigestStrength::Sha3_256 => 1,
        DigestStrength::Sha3_384 => 2,
        DigestStrength::Sha3_512 => 3,
        DigestStrength::Shake256_256 => 4,
        DigestStrength::Shake256_512 => 5,
    }
}

impl AnchoredDatabaseRoot {
    /// Structural constructor, including for decoded witness data. Not a freshness proof.
    pub fn new(
        database: DatabaseId,
        generation: NonZeroU64,
        state: RootState,
        previous: Option<AnchorDigest>,
    ) -> Result<Self> {
        if (generation.get() == 1) != previous.is_none() {
            return Err(AnchorError::Invalid);
        }
        let policy = DigestPolicy::new(state.manifest.strength());
        state.key_state.require_policy(policy)?;
        state.audit_root.require_policy(policy)?;
        if let Some(parent) = &previous {
            parent.require_policy(policy)?;
        }
        Ok(Self {
            database,
            generation,
            state,
            previous,
        })
    }

    pub const fn database(&self) -> DatabaseId {
        self.database
    }
    pub const fn generation(&self) -> u64 {
        self.generation.get()
    }
    pub const fn state(&self) -> &RootState {
        &self.state
    }
    pub fn previous(&self) -> Option<&AnchorDigest> {
        self.previous.as_ref()
    }
    pub const fn policy(&self) -> DigestPolicy {
        DigestPolicy::new(self.state.manifest.strength())
    }

    pub fn digest(&self, provider: &impl DigestProvider) -> Result<AnchorDigest> {
        let mut t = CryptoTranscript::new(TranscriptKind::AnchorRoot);
        t.field(1, &self.database.get().to_le_bytes())?;
        t.field(2, &self.generation().to_le_bytes())?;
        t.field(3, &[profile_tag(self.policy())])?;
        t.field(4, self.state.manifest.digest_bytes())?;
        t.field(5, &self.state.policy_epoch.to_le_bytes())?;
        t.field(6, self.state.key_state.digest_bytes())?;
        t.field(7, self.state.audit_root.digest_bytes())?;
        t.field(
            8,
            self.previous
                .as_ref()
                .map_or(&[], AnchorDigest::digest_bytes),
        )?;
        Ok(AnchorDigest::compute(provider, self.policy(), &t)?)
    }

    pub(super) fn validate_successor(
        &self,
        next: &Self,
        provider: &impl DigestProvider,
    ) -> Result<()> {
        if self.database != next.database || self.policy() != next.policy() {
            return Err(AnchorError::WrongBinding);
        }
        if self.generation().checked_add(1) != Some(next.generation())
            || self.state.policy_epoch > next.state.policy_epoch
        {
            return Err(AnchorError::Stale);
        }
        if !next
            .previous()
            .ok_or(AnchorError::ChainMismatch)?
            .structurally_equal_ct(&self.digest(provider)?)
        {
            return Err(AnchorError::ChainMismatch);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advance {
    Install,
    AlreadyInstalled,
}

/// Witness-side decision. The host must execute read/decision/durable install atomically.
pub fn compare_and_advance(
    provider: &impl DigestProvider,
    current: &AnchoredDatabaseRoot,
    expected: &AnchoredDatabaseRoot,
    next: &AnchoredDatabaseRoot,
) -> Result<Advance> {
    expected.validate_successor(next, provider)?;
    if current.database != expected.database || current.policy() != expected.policy() {
        return Err(AnchorError::WrongBinding);
    }
    let actual = current.digest(provider)?;
    if current.generation == next.generation {
        return if actual.structurally_equal_ct(&next.digest(provider)?) {
            Ok(Advance::AlreadyInstalled)
        } else {
            Err(AnchorError::Conflict)
        };
    }
    if current.generation != expected.generation {
        return Err(AnchorError::Stale);
    }
    if !actual.structurally_equal_ct(&expected.digest(provider)?) {
        return Err(AnchorError::Conflict);
    }
    Ok(Advance::Install)
}
