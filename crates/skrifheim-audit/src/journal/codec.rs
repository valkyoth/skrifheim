use super::*;
use alloc::vec::Vec;

pub(super) const MAX_ENTRY: usize = 512;
struct Writer(Vec<u8>);
impl Writer {
    fn byte(&mut self, v: u8) {
        self.0.push(v);
    }
    fn n(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn id(&mut self, v: u128) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn seal(&mut self, v: Commitment) {
        self.0.extend_from_slice(&v.0);
    }
    fn opt(&mut self, v: Option<Commitment>) {
        self.byte(u8::from(v.is_some()));
        if let Some(v) = v {
            self.seal(v);
        }
    }
    fn check(&mut self, v: ReleaseCheck) {
        self.n(v.time);
        self.n(v.policy_epoch);
        self.n(v.revocation_epoch);
    }
    fn commit(&mut self, v: WriteCommitReceipt) {
        self.id(v.tx.get());
        self.seal(v.wal_root);
        self.seal(v.world_revision);
        self.n(v.output_generation);
    }
}

/// v1 fields have fixed widths and order; optional digests have a 0/1 tag.
pub fn encode_entry(entry: &Entry) -> Vec<u8> {
    let mut w = Writer(Vec::with_capacity(MAX_ENTRY));
    w.byte(1);
    match *entry {
        Entry::Intent(v) => {
            w.byte(1);
            w.id(v.actor.get());
            w.id(v.policy.get());
            w.n(v.occurred_at);
            w.seal(v.trusted_time_evidence);
            w.seal(v.protected_details);
            match v.action {
                Action::Read(p) => {
                    w.byte(1);
                    w.byte(p as u8);
                }
                Action::FactWrite { fact, tx } => {
                    w.byte(2);
                    w.id(fact.get());
                    w.id(tx.get());
                }
                Action::WorldPromotion {
                    source,
                    target,
                    base,
                    tx,
                } => {
                    w.byte(3);
                    w.seal(source);
                    w.seal(target);
                    w.seal(base);
                    w.id(tx.get());
                }
                Action::Administrative {
                    kind,
                    tx,
                    target,
                    approval,
                } => {
                    w.byte(4);
                    w.byte(kind as u8);
                    w.id(tx.get());
                    w.seal(target);
                    w.seal(approval);
                }
            }
        }
        Entry::Permit(v) => {
            w.byte(2);
            w.byte(u8::from(v.empty_result));
            w.seal(v.snapshot);
            w.seal(v.query);
            w.seal(v.plan);
            w.seal(v.label);
            w.id(v.response_stream.get());
            w.n(v.expires_at);
            w.n(v.revocation_epoch);
        }
        Entry::ReleaseStarted(v) => {
            w.byte(3);
            w.check(v);
        }
        Entry::Batch(v) => {
            w.byte(4);
            w.check(v.check);
            w.n(v.sequence);
            w.opt(v.previous);
            w.seal(v.payload);
            w.n(v.items);
            w.n(v.encoded_bytes);
        }
        Entry::Terminal(v) => {
            w.byte(5);
            w.byte(v.outcome as u8);
            w.n(v.time);
            w.opt(v.denial_proof);
            match v.evidence {
                ReleasePrefixEvidence::NoRelease(r) => {
                    w.byte(1);
                    w.byte(r as u8);
                }
                ReleasePrefixEvidence::ExactZero { result } => {
                    w.byte(2);
                    w.seal(result);
                }
                ReleasePrefixEvidence::Exact {
                    last_sequence,
                    last_marker,
                    items,
                    encoded_bytes,
                    batch_root,
                } => {
                    w.byte(3);
                    w.n(last_sequence);
                    w.seal(last_marker);
                    w.n(items);
                    w.n(encoded_bytes);
                    w.seal(batch_root);
                }
                ReleasePrefixEvidence::Unknown(r) => {
                    w.byte(4);
                    w.byte(r as u8);
                }
            }
        }
        Entry::Write(v) => {
            w.byte(6);
            w.commit(v);
        }
        Entry::AdministrativeReceipt {
            commit,
            outcome_proof,
        } => {
            w.byte(7);
            w.commit(commit);
            w.seal(outcome_proof);
        }
    }
    w.0
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (v, rest) = self.0.split_first_chunk().ok_or(JournalError::Invalid)?;
        self.0 = rest;
        Ok(*v)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take::<1>()?[0])
    }
    fn n(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take()?))
    }
    fn id(&mut self) -> Result<NonZeroU128> {
        NonZeroU128::new(u128::from_le_bytes(self.take()?)).ok_or(JournalError::Invalid)
    }
    fn seal(&mut self) -> Result<Commitment> {
        Ok(Commitment(self.take()?))
    }
    fn opt(&mut self) -> Result<Option<Commitment>> {
        match self.byte()? {
            0 => Ok(None),
            1 => Ok(Some(self.seal()?)),
            _ => Err(JournalError::Invalid),
        }
    }
    fn check(&mut self) -> Result<ReleaseCheck> {
        Ok(ReleaseCheck {
            time: self.n()?,
            policy_epoch: self.n()?,
            revocation_epoch: self.n()?,
        })
    }
    fn commit(&mut self) -> Result<WriteCommitReceipt> {
        Ok(WriteCommitReceipt {
            tx: TxId::new(self.id()?),
            wal_root: self.seal()?,
            world_revision: self.seal()?,
            output_generation: self.n()?,
        })
    }
}
macro_rules! enumeration {
    ($r:expr,$ty:ident,$($case:ident),+) => {match $r.byte()? {
        $(n if n==$ty::$case as u8=>$ty::$case,)+ _=>return Err(JournalError::Invalid),
    }};
}

/// Decode syntax only. Replay must additionally verify signature, sequence,
/// scope, and transition before treating these bytes as evidence.
pub fn decode_entry(bytes: &[u8]) -> Result<Entry> {
    let mut r = Reader(bytes);
    if bytes.len() > MAX_ENTRY || r.byte()? != 1 {
        return Err(JournalError::Invalid);
    }
    let e = match r.byte()? {
        1 => Entry::Intent(AuditIntent {
            actor: ActorId::new(r.id()?),
            policy: PolicyId::new(r.id()?),
            occurred_at: r.n()?,
            trusted_time_evidence: r.seal()?,
            protected_details: r.seal()?,
            action: match r.byte()? {
                1 => Action::Read(enumeration!(r, Profile, Standard, High)),
                2 => Action::FactWrite {
                    fact: FactId::new(r.id()?),
                    tx: TxId::new(r.id()?),
                },
                3 => Action::WorldPromotion {
                    source: r.seal()?,
                    target: r.seal()?,
                    base: r.seal()?,
                    tx: TxId::new(r.id()?),
                },
                4 => Action::Administrative {
                    kind: enumeration!(
                        r,
                        AdminKind,
                        PolicyDecision,
                        PolicyChange,
                        KeyLifecycle,
                        BackupRestore,
                        BreakGlass,
                        Declassification,
                        Operator,
                        Release
                    ),
                    tx: TxId::new(r.id()?),
                    target: r.seal()?,
                    approval: r.seal()?,
                },
                _ => return Err(JournalError::Invalid),
            },
        }),
        2 => Entry::Permit(ReadReleasePermit {
            empty_result: match r.byte()? {
                0 => false,
                1 => true,
                _ => return Err(JournalError::Invalid),
            },
            snapshot: r.seal()?,
            query: r.seal()?,
            plan: r.seal()?,
            label: r.seal()?,
            response_stream: r.id()?,
            expires_at: r.n()?,
            revocation_epoch: r.n()?,
        }),
        3 => Entry::ReleaseStarted(r.check()?),
        4 => Entry::Batch(BatchMayRelease {
            check: r.check()?,
            sequence: r.n()?,
            previous: r.opt()?,
            payload: r.seal()?,
            items: r.n()?,
            encoded_bytes: r.n()?,
        }),
        5 => Entry::Terminal(Terminal {
            outcome: enumeration!(
                r,
                Outcome,
                Denied,
                FailedBeforePermit,
                ExpiredUnused,
                CancelledBeforeRelease,
                Completed,
                Partial,
                FailedAfterStart,
                Disconnected,
                Indeterminate
            ),
            time: r.n()?,
            denial_proof: r.opt()?,
            evidence: match r.byte()? {
                1 => ReleasePrefixEvidence::NoRelease(enumeration!(
                    r,
                    NoReleaseReason,
                    Denied,
                    FailedBeforePermit,
                    ExpiredUnused,
                    CancelledBeforeRelease
                )),
                2 => ReleasePrefixEvidence::ExactZero { result: r.seal()? },
                3 => ReleasePrefixEvidence::Exact {
                    last_sequence: r.n()?,
                    last_marker: r.seal()?,
                    items: r.n()?,
                    encoded_bytes: r.n()?,
                    batch_root: r.seal()?,
                },
                4 => ReleasePrefixEvidence::Unknown(enumeration!(
                    r,
                    PrefixUnknownReason,
                    UnmarkedStream,
                    Interrupted
                )),
                _ => return Err(JournalError::Invalid),
            },
        }),
        6 => Entry::Write(r.commit()?),
        7 => Entry::AdministrativeReceipt {
            commit: r.commit()?,
            outcome_proof: r.seal()?,
        },
        _ => return Err(JournalError::Invalid),
    };
    if !r.0.is_empty() {
        return Err(JournalError::Invalid);
    }
    Ok(e)
}
