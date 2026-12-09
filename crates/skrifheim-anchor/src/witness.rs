use crate::{AnchorError, AnchoredDatabaseRoot, Result, root::profile_tag};
use alloc::vec::Vec;
use core::num::{NonZeroU64, NonZeroU128};
use skrifheim_core::DatabaseId;
use skrifheim_crypto::{
    AnchorDigest, CryptoTranscript, DigestPolicy, DigestProvider, EntropySource, TranscriptKind,
};

/// Provisioned independently of the database directory. The credential epoch
/// identifies a pinned key, not a key selector supplied by the witness.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct WitnessBinding {
    pub service: NonZeroU128,
    pub credential_epoch: NonZeroU64,
}

pub struct WitnessRequest {
    pub binding: WitnessBinding,
    pub database: DatabaseId,
    pub policy: DigestPolicy,
    pub challenge: [u8; 32],
}

impl WitnessRequest {
    pub fn observation_transcript(
        &self,
        root: &AnchoredDatabaseRoot,
        digest: &impl DigestProvider,
    ) -> Result<CryptoTranscript> {
        self.observation(root, digest)
            .map(|(transcript, _)| transcript)
    }

    fn observation(
        &self,
        root: &AnchoredDatabaseRoot,
        digest: &impl DigestProvider,
    ) -> Result<(CryptoTranscript, AnchorDigest)> {
        if self.database != root.database() || self.policy != root.policy() {
            return Err(AnchorError::WrongBinding);
        }
        let mut t = CryptoTranscript::new(TranscriptKind::WitnessObservation);
        t.field(1, &self.binding.service.get().to_le_bytes())?;
        t.field(2, &self.binding.credential_epoch.get().to_le_bytes())?;
        t.field(3, &self.challenge)?;
        t.field(4, &self.database.get().to_le_bytes())?;
        t.field(5, &[profile_tag(self.policy)])?;
        t.field(6, &root.generation().to_le_bytes())?;
        let commitment = root.digest(digest)?;
        t.field(7, commitment.digest_bytes())?;
        Ok((t, commitment))
    }
}

pub struct WitnessReply {
    root: AnchoredDatabaseRoot,
    proof: Vec<u8>,
}

impl WitnessReply {
    /// Host decoders must bound input before allocating it as well.
    pub fn new(root: AnchoredDatabaseRoot, proof: Vec<u8>) -> Result<Self> {
        if proof.is_empty() || proof.capacity() > skrifheim_crypto::MAX_VARIABLE_SIGNATURE_BYTES {
            return Err(AnchorError::Invalid);
        }
        Ok(Self { root, proof })
    }
}

/// Trusted, independently pinned signature/MAC verifier supplied at composition.
pub trait WitnessAuthenticator {
    fn verify(
        &self,
        binding: WitnessBinding,
        transcript: CryptoTranscript,
        proof: &[u8],
    ) -> Result<()>;
}

/// Host boundary. CAS authenticates the writer and durably serializes the
/// decision with other writers before attesting the resulting current root.
/// An unknown write outcome must not be reported as a successful advance.
pub trait FreshnessAnchor {
    fn current(&mut self, request: &WitnessRequest) -> Result<WitnessReply>;
    fn compare_and_advance(
        &mut self,
        request: &WitnessRequest,
        expected: &AnchoredDatabaseRoot,
        next: &AnchoredDatabaseRoot,
    ) -> Result<WitnessReply>;
}

/// Verified at observation time only. Never reuse this as an active-open permit.
pub struct AuthenticatedObservation {
    binding: WitnessBinding,
    root: AnchoredDatabaseRoot,
    digest: AnchorDigest,
}

impl AuthenticatedObservation {
    pub fn root(&self) -> &AnchoredDatabaseRoot {
        &self.root
    }

    /// Compare to an independently retained observation. Gaps need additional
    /// authenticated history; matching signatures alone cannot bridge them.
    pub fn check_after(&self, prior: &Self) -> Result<()> {
        if self.binding != prior.binding
            || self.root.database() != prior.root.database()
            || self.root.policy() != prior.root.policy()
        {
            return Err(AnchorError::WrongBinding);
        }
        match self.root.generation().checked_sub(prior.root.generation()) {
            None => Err(AnchorError::Stale),
            Some(0) if self.digest.structurally_equal_ct(&prior.digest) => Ok(()),
            Some(0) => Err(AnchorError::Conflict),
            Some(1)
                if self.root.state().policy_epoch >= prior.root.state().policy_epoch
                    && self
                        .root
                        .previous()
                        .is_some_and(|p| p.structurally_equal_ct(&prior.digest)) =>
            {
                Ok(())
            }
            Some(1) => Err(AnchorError::ChainMismatch),
            _ => Err(AnchorError::MissingHistory),
        }
    }
}

pub struct AnchorClient<D, E, V> {
    database: DatabaseId,
    policy: DigestPolicy,
    binding: WitnessBinding,
    digest: D,
    entropy: E,
    verifier: V,
}

impl<D: DigestProvider, E: EntropySource, V: WitnessAuthenticator> AnchorClient<D, E, V> {
    pub fn new(
        database: DatabaseId,
        policy: DigestPolicy,
        binding: WitnessBinding,
        digest: D,
        entropy: E,
        verifier: V,
    ) -> Self {
        Self {
            database,
            policy,
            binding,
            digest,
            entropy,
            verifier,
        }
    }

    fn request(&mut self) -> Result<WitnessRequest> {
        let mut challenge = [0; 32];
        self.entropy
            .fill(&mut challenge)
            .map_err(|_| AnchorError::Unavailable)?;
        if challenge == [0; 32] {
            return Err(AnchorError::Unavailable);
        }
        Ok(WitnessRequest {
            binding: self.binding,
            database: self.database,
            policy: self.policy,
            challenge,
        })
    }

    fn authenticate(
        &self,
        request: &WitnessRequest,
        reply: WitnessReply,
    ) -> Result<AuthenticatedObservation> {
        let (t, commitment) = request.observation(&reply.root, &self.digest)?;
        self.verifier
            .verify(self.binding, t, &reply.proof)
            .map_err(|_| AnchorError::Authentication)?;
        Ok(AuthenticatedObservation {
            binding: self.binding,
            digest: commitment,
            root: reply.root,
        })
    }

    pub fn current(
        &mut self,
        anchor: &mut dyn FreshnessAnchor,
    ) -> Result<AuthenticatedObservation> {
        let r = self.request()?;
        let reply = anchor.current(&r)?;
        self.authenticate(&r, reply)
    }

    fn require_match(
        &self,
        local: &AnchoredDatabaseRoot,
        observed: &AuthenticatedObservation,
    ) -> Result<()> {
        if local.database() != self.database || local.policy() != self.policy {
            return Err(AnchorError::WrongBinding);
        }
        match local.generation().cmp(&observed.root.generation()) {
            core::cmp::Ordering::Less => Err(AnchorError::Stale),
            core::cmp::Ordering::Greater => Err(AnchorError::LocalAhead),
            _ if observed
                .digest
                .structurally_equal_ct(&local.digest(&self.digest)?) =>
            {
                Ok(())
            }
            _ => Err(AnchorError::Conflict),
        }
    }

    /// Active startup always needs a live authenticated match, even for genesis.
    pub fn check_active(
        &mut self,
        anchor: Option<&mut dyn FreshnessAnchor>,
        local: &AnchoredDatabaseRoot,
    ) -> Result<()> {
        let observed = self.current(anchor.ok_or(AnchorError::Unavailable)?)?;
        self.require_match(local, &observed)
    }

    /// Additionally check an independent observation against the *same* live
    /// reply. A gap requires authenticated continuity, not an unchecked jump.
    pub fn check_active_after(
        &mut self,
        anchor: &mut dyn FreshnessAnchor,
        local: &AnchoredDatabaseRoot,
        prior: &AuthenticatedObservation,
    ) -> Result<()> {
        let observed = self.current(anchor)?;
        observed.check_after(prior)?;
        self.require_match(local, &observed)
    }

    /// Only call after the exact local candidate and recovery bytes are durable.
    pub fn advance(
        &mut self,
        anchor: &mut dyn FreshnessAnchor,
        expected: &AnchoredDatabaseRoot,
        next: &AnchoredDatabaseRoot,
    ) -> Result<()> {
        if expected.database() != self.database || expected.policy() != self.policy {
            return Err(AnchorError::WrongBinding);
        }
        expected.validate_successor(next, &self.digest)?;
        let r = self.request()?;
        let reply = anchor.compare_and_advance(&r, expected, next)?;
        let observed = self.authenticate(&r, reply)?;
        self.require_match(next, &observed)
    }
}
