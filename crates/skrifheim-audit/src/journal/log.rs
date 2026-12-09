use super::{
    transition::{State, option_bytes, same_option},
    *,
};
use alloc::vec::Vec;
use skrifheim_crypto::{AlgorithmId, AuditRootDigest, DigestPolicy, SignatureSet};

pub struct SignedRecord {
    pub sequence: u64,
    pub previous: Option<Commitment>,
    body: Vec<u8>,
    pub signatures: SignatureSet,
}
impl SignedRecord {
    /// Structural import only; signature envelopes alone are not verification.
    pub fn from_parts(
        sequence: u64,
        previous: Option<Commitment>,
        body: &[u8],
        signatures: SignatureSet,
    ) -> Result<Self> {
        decode_entry(body)?;
        Ok(Self {
            sequence,
            previous,
            body: body.to_vec(),
            signatures,
        })
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}
pub trait AuditVerifier {
    /// Verify every envelope against independently pinned, currently valid
    /// audit authority for this tenant, stream, policy and purpose.
    fn verify(
        &self,
        scope: &StreamScope,
        message: Commitment,
        signatures: &SignatureSet,
    ) -> Result<()>;
}
pub trait AuditAuthority: AuditVerifier {
    fn sign(&mut self, scope: &StreamScope, message: Commitment) -> Result<SignatureSet>;
}
#[derive(Clone, Copy)]
pub enum AuditBarrier {
    AuditStream,
    SameWal {
        tx: TxId,
        intent: Commitment,
    },
    CommittedWal {
        tx: TxId,
        intent: Commitment,
        wal_root: Commitment,
    },
}
pub trait AuditSink {
    /// Atomically reject competing heads/reused operations. Success means
    /// *durable*, not queued. Enforce the named WAL coupling or reject.
    fn persist(
        &mut self,
        scope: &StreamScope,
        record: &SignedRecord,
        new_head: Commitment,
        barrier: AuditBarrier,
    ) -> Result<()>;
}

fn signed_head(
    d: &impl DigestProvider,
    message: Commitment,
    sigs: &SignatureSet,
) -> Result<Commitment> {
    sigs.require_non_empty()
        .map_err(|_| JournalError::Authority)?;
    let mut head = message;
    for s in sigs.envelopes() {
        let (tag, a, b): (u8, &[u8], &[u8]) = match s.algorithm() {
            AlgorithmId::Ed25519 => (1, &[], &[]),
            AlgorithmId::MlDsa65 => (2, &[], &[]),
            AlgorithmId::SlhDsaSha2S128s => (3, &[], &[]),
            AlgorithmId::HybridClassicalPq {
                classical,
                post_quantum,
            } => (4, classical.as_bytes(), post_quantum.as_bytes()),
            AlgorithmId::Named(name) => (5, name.as_bytes(), &[]),
            AlgorithmId::Blake3 => return Err(JournalError::Authority),
        };
        head = hash(
            d,
            7,
            &[
                &head.0,
                &[tag],
                a,
                b,
                &s.epoch().get().to_le_bytes(),
                s.key_id().as_bytes(),
                s.signature(),
            ],
        )?;
    }
    Ok(head)
}

pub struct JournalVerifier<'a, D> {
    d: &'a D,
    scope: StreamScope,
    context: Commitment,
    state: State,
}
impl<'a, D: DigestProvider> JournalVerifier<'a, D> {
    /// Scope and predecessor must come from an authenticated catalog/manifest,
    /// never from the record being checked.
    pub fn new(d: &'a D, scope: StreamScope) -> Result<Self> {
        if (scope.generation.get() == 1) != scope.previous_segment.is_none() {
            return Err(JournalError::Invalid);
        }
        let context = hash(
            d,
            1,
            &[
                &scope.tenant.get().to_le_bytes(),
                &scope.stream.get().to_le_bytes(),
                &scope.generation.get().to_le_bytes(),
                &scope.operation.get().to_le_bytes(),
                &scope.predecessor_manifest.0,
                &scope.manifest_generation.to_le_bytes(),
                option_bytes(&scope.previous_segment),
                &scope.policy_epoch.to_le_bytes(),
            ],
        )?;
        Ok(Self {
            d,
            scope,
            context,
            state: State::empty(),
        })
    }
    fn prepare(&self, entry: &Entry, body: &[u8]) -> Result<(State, Commitment, AuditBarrier)> {
        let mut next = self.state;
        let (message, barrier) = next.step(self.d, &self.scope, self.context, entry, body)?;
        Ok((next, message, barrier))
    }
    /// A rejected record cannot change the replay cursor.
    pub fn accept(&mut self, record: &SignedRecord, verifier: &impl AuditVerifier) -> Result<()> {
        if self.state.sequence.checked_add(1) != Some(record.sequence)
            || !same_option(self.state.head, record.previous)
        {
            return Err(JournalError::Integrity);
        }
        let entry = decode_entry(&record.body)?;
        let (mut next, message, _) = self.prepare(&entry, &record.body)?;
        verifier
            .verify(&self.scope, message, &record.signatures)
            .map_err(|_| JournalError::Authority)?;
        next.head = Some(signed_head(self.d, message, &record.signatures)?);
        self.state = next;
        Ok(())
    }
    pub fn is_terminal(&self) -> bool {
        self.state.terminal()
    }
    pub fn require_predecessor(&self, prior: &Self) -> Result<()> {
        if !prior.is_terminal()
            || self.scope.tenant != prior.scope.tenant
            || self.scope.stream != prior.scope.stream
            || self.scope.operation == prior.scope.operation
            || prior.scope.generation.get().checked_add(1) != Some(self.scope.generation.get())
            || self.scope.manifest_generation < prior.scope.manifest_generation
            || self.scope.policy_epoch < prior.scope.policy_epoch
            || (self.scope.manifest_generation == prior.scope.manifest_generation
                && !self
                    .scope
                    .predecessor_manifest
                    .matches(prior.scope.predecessor_manifest))
            || !same_option(
                self.scope.previous_segment,
                Some(prior.segment_commitment()?),
            )
        {
            return Err(JournalError::Integrity);
        }
        Ok(())
    }
    pub fn segment_commitment(&self) -> Result<Commitment> {
        let head = self.state.head.ok_or(JournalError::Invalid)?;
        hash(
            self.d,
            6,
            &[
                &self.context.0,
                &self.state.sequence.to_le_bytes(),
                &head.0,
                &[u8::from(self.is_terminal())],
            ],
        )
    }
    /// An intermediate prefix can be anchored before releasing bytes. Only
    /// a terminal segment is evidence that the operation was closed.
    pub fn anchor_root(&self, policy: DigestPolicy) -> Result<AuditRootDigest> {
        let value = self.d.compute(
            policy.strength(),
            &transcript(8, &[&self.segment_commitment()?.0])?,
        )?;
        if value.strength() != policy.strength() {
            return Err(JournalError::Integrity);
        }
        Ok(AuditRootDigest::new(policy, value.as_bytes())?)
    }
    pub fn require_root(&self, external: &AuditRootDigest, policy: DigestPolicy) -> Result<()> {
        if !self.anchor_root(policy)?.structurally_equal_ct(external) {
            return Err(JournalError::Integrity);
        }
        Ok(())
    }
}

/// Only this sealed cursor advances first-party state. Entry values are
/// proposals, not evidence. Live and imported proposals use the same table.
pub struct JournalWriter<'a, D, A, S> {
    log: JournalVerifier<'a, D>,
    authority: &'a mut A,
    sink: &'a mut S,
    poisoned: bool,
}
impl<'a, D: DigestProvider, A: AuditAuthority, S: AuditSink> JournalWriter<'a, D, A, S> {
    pub fn new(
        d: &'a D,
        scope: StreamScope,
        authority: &'a mut A,
        sink: &'a mut S,
    ) -> Result<Self> {
        Ok(Self {
            log: JournalVerifier::new(d, scope)?,
            authority,
            sink,
            poisoned: false,
        })
    }
    pub fn append(&mut self, entry: Entry) -> Result<SignedRecord> {
        if matches!(entry, Entry::Batch(_)) {
            return Err(JournalError::Invalid);
        }
        self.persist(entry)
    }
    /// Derive the marker from actual authorized, canonical items. A caller
    /// cannot supply mismatched totals, a skipped sequence or previous marker.
    pub fn append_batch<'b>(
        &mut self,
        check: ReleaseCheck,
        rows: impl IntoIterator<Item = (&'b [u8], Option<&'b [u8]>)>,
    ) -> Result<SignedRecord> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }
        self.log
            .state
            .require_batch(check, self.log.scope.policy_epoch)?;
        let (payload, items, encoded_bytes) = batch_payload_digest(self.log.d, rows)?;
        let sequence = self.log.state.next_batch()?;
        self.persist(Entry::Batch(BatchMayRelease {
            check,
            sequence,
            previous: self.last_marker(),
            payload,
            items,
            encoded_bytes,
        }))
    }
    fn persist(&mut self, entry: Entry) -> Result<SignedRecord> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }
        let body = encode_entry(&entry);
        let (mut next, message, barrier) = self.log.prepare(&entry, &body)?;
        let signatures = self
            .authority
            .sign(&self.log.scope, message)
            .map_err(|_| JournalError::Authority)?;
        self.authority
            .verify(&self.log.scope, message, &signatures)
            .map_err(|_| JournalError::Authority)?;
        let head = signed_head(self.log.d, message, &signatures)?;
        let record = SignedRecord {
            sequence: next.sequence,
            previous: self.log.state.head,
            body,
            signatures,
        };
        self.poisoned = true;
        self.sink
            .persist(&self.log.scope, &record, head, barrier)
            .map_err(|_| JournalError::Durability)?;
        next.head = Some(head);
        self.log.state = next;
        self.poisoned = false;
        Ok(record)
    }
    pub fn last_marker(&self) -> Option<Commitment> {
        self.log.state.marker()
    }
    pub fn exact_prefix(&self) -> Option<ReleasePrefixEvidence> {
        self.log.state.exact()
    }
    pub fn checkpoint(&self, policy: DigestPolicy) -> Result<AuditRootDigest> {
        if self.poisoned {
            return Err(JournalError::Poisoned);
        }
        self.log.anchor_root(policy)
    }
}
