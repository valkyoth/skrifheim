use super::*;

/// Digest ordered canonical items before compression/framing. None denotes a
/// redaction, not an empty value. Returns digest, item count and canonical bytes.
pub fn batch_payload_digest<'a>(
    d: &impl DigestProvider,
    rows: impl IntoIterator<Item = (&'a [u8], Option<&'a [u8]>)>,
) -> Result<(Commitment, u64, u64)> {
    let mut root = hash(d, 10, &[])?;
    let mut count = 0;
    let mut bytes = 0_usize;
    let mut previous: Option<&[u8]> = None;
    for (key, value) in rows {
        if count == 1024 || key.is_empty() || previous.is_some_and(|p| p >= key) {
            return Err(JournalError::Invalid);
        }
        let body = value.unwrap_or_default();
        bytes = bytes
            .checked_add(9)
            .and_then(|v| v.checked_add(key.len()))
            .and_then(|v| v.checked_add(body.len()))
            .filter(|&v| v <= 65536)
            .ok_or(JournalError::Limit)?;
        let item = hash(d, 11, &[key, &[u8::from(value.is_some())], body])?;
        root = hash(d, 12, &[&root.0, &item.0])?;
        previous = Some(key);
        count += 1;
    }
    Ok((root, count, bytes as u64))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Empty,
    Intent,
    Permit,
    Started,
    Terminal,
}

#[derive(Clone, Copy)]
pub(super) struct State {
    phase: Phase,
    pub sequence: u64,
    pub head: Option<Commitment>,
    intent: Option<(Action, Commitment)>,
    permit: Option<(ReadReleasePermit, Commitment)>,
    last_time: u64,
    batch_count: u64,
    marker: Option<Commitment>,
    cumulative: Option<Commitment>,
    items: u64,
    bytes: u64,
}
impl State {
    pub fn empty() -> Self {
        Self {
            phase: Phase::Empty,
            sequence: 0,
            head: None,
            intent: None,
            permit: None,
            last_time: 0,
            batch_count: 0,
            marker: None,
            cumulative: None,
            items: 0,
            bytes: 0,
        }
    }
    pub fn terminal(&self) -> bool {
        self.phase == Phase::Terminal
    }
    /// Writes only to a private candidate copy, never to the live/replay head.
    pub fn step(
        &mut self,
        d: &impl DigestProvider,
        scope: &StreamScope,
        context: Commitment,
        entry: &Entry,
        body: &[u8],
    ) -> Result<(Commitment, AuditBarrier)> {
        let seq = self.sequence.checked_add(1).ok_or(JournalError::Limit)?;
        let prev = self.head;
        let binding = self.intent.map(|(_, v)| v);
        let mut receipt = hash(d, 2, &[&context.0, option_bytes(&binding), body])?;
        let mut barrier = AuditBarrier::AuditStream;
        let mut output = None;
        match *entry {
            Entry::Intent(v) if self.phase == Phase::Empty => {
                self.intent = Some((v.action, receipt));
                self.phase = Phase::Intent;
                self.last_time = v.occurred_at;
                if let Some(tx) = mutation(v.action) {
                    barrier = AuditBarrier::SameWal {
                        tx,
                        intent: receipt,
                    };
                }
            }
            Entry::Permit(v) if self.phase == Phase::Intent => {
                self.profile()?;
                if v.expires_at <= self.last_time {
                    return Err(JournalError::Invalid);
                }
                self.permit = Some((v, receipt));
                self.phase = Phase::Permit;
            }
            Entry::ReleaseStarted(check) if self.phase == Phase::Permit => {
                self.check_release(check, scope.policy_epoch)?;
                self.phase = Phase::Started;
            }
            Entry::Batch(v) if self.phase == Phase::Started => {
                let (p, permit_digest) = self.check_release(v.check, scope.policy_epoch)?;
                if p.empty_result
                    || self.profile()? != Profile::High
                    || v.sequence != self.batch_count.checked_add(1).ok_or(JournalError::Limit)?
                    || !same_option(self.marker, v.previous)
                    || v.items == 0
                    || v.items > 1024
                    || v.encoded_bytes > 65536
                    || v.encoded_bytes < v.items * 10
                {
                    return Err(JournalError::Invalid);
                }
                // Include the permit fields themselves, not transport framing.
                receipt = hash(
                    d,
                    3,
                    &[
                        &context.0,
                        option_bytes(&binding),
                        &permit_digest.0,
                        &encode_entry(&Entry::Permit(p)),
                        body,
                    ],
                )?;
                self.batch_count = v.sequence;
                self.marker = Some(receipt);
                self.cumulative = Some(hash(d, 4, &[option_bytes(&self.cumulative), &receipt.0])?);
                self.items = self.items.checked_add(v.items).ok_or(JournalError::Limit)?;
                self.bytes = self
                    .bytes
                    .checked_add(v.encoded_bytes)
                    .ok_or(JournalError::Limit)?;
            }
            Entry::Terminal(t) => {
                self.validate_terminal(d, t)?;
                self.phase = Phase::Terminal;
            }
            Entry::Write(v) | Entry::AdministrativeReceipt { commit: v, .. }
                if self.phase == Phase::Intent =>
            {
                let (action, intent) = self.intent.ok_or(JournalError::Invalid)?;
                if matches!(action, Action::Administrative { .. })
                    != matches!(entry, Entry::AdministrativeReceipt { .. })
                    || mutation(action) != Some(v.tx)
                    || scope.manifest_generation.checked_add(1) != Some(v.output_generation)
                {
                    return Err(JournalError::Invalid);
                }
                barrier = AuditBarrier::CommittedWal {
                    tx: v.tx,
                    intent,
                    wal_root: v.wal_root,
                };
                output = Some(v.output_generation.to_le_bytes());
                self.phase = Phase::Terminal;
            }
            _ => return Err(JournalError::Invalid),
        }
        let (_, intent) = self.intent.ok_or(JournalError::Invalid)?;
        let head = hash(
            d,
            5,
            &[
                &context.0,
                &seq.to_le_bytes(),
                option_bytes(&prev),
                &intent.0,
                &receipt.0,
                output.as_ref().map_or(&[], |v| &v[..]),
            ],
        )?;
        self.sequence = seq;
        self.head = Some(head);
        Ok((head, barrier))
    }
    fn profile(&self) -> Result<Profile> {
        match self.intent {
            Some((Action::Read(p), _)) => Ok(p),
            _ => Err(JournalError::Invalid),
        }
    }
    fn check_release(
        &mut self,
        check: ReleaseCheck,
        policy_epoch: u64,
    ) -> Result<(ReadReleasePermit, Commitment)> {
        if check.policy_epoch != policy_epoch {
            return Err(JournalError::Invalid);
        }
        let (p, digest) = self.permit.ok_or(JournalError::Invalid)?;
        if check.time < self.last_time
            || check.time >= p.expires_at
            || check.revocation_epoch != p.revocation_epoch
        {
            return Err(JournalError::Invalid);
        }
        self.last_time = check.time;
        Ok((p, digest))
    }
    pub fn exact(&self) -> Option<ReleasePrefixEvidence> {
        Some(ReleasePrefixEvidence::Exact {
            last_sequence: self.batch_count,
            last_marker: self.marker?,
            items: self.items,
            encoded_bytes: self.bytes,
            batch_root: self.cumulative?,
        })
    }
    pub fn marker(&self) -> Option<Commitment> {
        self.marker
    }
    pub fn next_batch(&self) -> Result<u64> {
        self.batch_count.checked_add(1).ok_or(JournalError::Limit)
    }
    pub fn require_batch(mut self, check: ReleaseCheck, policy_epoch: u64) -> Result<()> {
        if self.phase != Phase::Started
            || self.profile() != Ok(Profile::High)
            || self.check_release(check, policy_epoch)?.0.empty_result
        {
            return Err(JournalError::Invalid);
        }
        Ok(())
    }
    fn validate_terminal(&self, d: &impl DigestProvider, t: Terminal) -> Result<()> {
        use Outcome::*;
        use ReleasePrefixEvidence::*;
        let profile = self.profile()?;
        if t.time < self.last_time || t.denial_proof.is_some() != (t.outcome == Denied) {
            return Err(JournalError::Invalid);
        }
        let valid = match (self.phase, t.outcome, t.evidence) {
            (Phase::Intent, Denied, NoRelease(NoReleaseReason::Denied))
            | (Phase::Intent, FailedBeforePermit, NoRelease(NoReleaseReason::FailedBeforePermit))
            | (
                Phase::Permit,
                CancelledBeforeRelease,
                NoRelease(NoReleaseReason::CancelledBeforeRelease),
            ) => true,
            (Phase::Permit, ExpiredUnused, NoRelease(NoReleaseReason::ExpiredUnused)) => {
                self.permit.is_some_and(|(p, _)| t.time >= p.expires_at)
            }
            (Phase::Started, Completed, ExactZero { result }) => {
                self.permit.is_some_and(|(p, _)| p.empty_result)
                    && self.batch_count == 0
                    && result.matches(hash(d, 10, &[])?)
            }
            (Phase::Started, Completed, Unknown(PrefixUnknownReason::UnmarkedStream)) => {
                self.permit.is_some_and(|(p, _)| !p.empty_result) && profile == Profile::Standard
            }
            (
                Phase::Started,
                Partial | FailedAfterStart | Disconnected | Indeterminate,
                Unknown(PrefixUnknownReason::Interrupted),
            ) => self.batch_count == 0,
            (
                Phase::Started,
                Completed | Partial | FailedAfterStart | Disconnected | Indeterminate,
                Exact {
                    last_sequence,
                    last_marker,
                    items,
                    encoded_bytes,
                    batch_root,
                },
            ) => {
                profile == Profile::High
                    && self.batch_count > 0
                    && self.batch_count == last_sequence
                    && self.items == items
                    && self.bytes == encoded_bytes
                    && self.marker.is_some_and(|m| m.matches(last_marker))
                    && self.cumulative.is_some_and(|r| r.matches(batch_root))
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(JournalError::Invalid)
        }
    }
}
fn mutation(action: Action) -> Option<TxId> {
    match action {
        Action::Read(_) => None,
        Action::FactWrite { tx, .. }
        | Action::WorldPromotion { tx, .. }
        | Action::Administrative { tx, .. } => Some(tx),
    }
}
pub(super) fn option_bytes(c: &Option<Commitment>) -> &[u8] {
    c.as_ref().map_or(&[], |x| &x.0)
}
pub(super) fn same_option(a: Option<Commitment>, b: Option<Commitment>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.matches(b),
        (None, None) => true,
        _ => false,
    }
}
