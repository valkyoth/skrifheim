use core::{
    cell::Cell,
    num::{NonZeroU64, NonZeroU128},
};
use skrifheim::{
    audit::journal::*,
    core::{ActorId, FactId, PolicyId, TenantId, TxId},
    crypto::{AlgorithmId, CryptoEpoch, DigestPolicy, SignatureEnvelope, SignatureSet},
    crypto_provider::RustCryptoProvider,
};
mod matrix;
const D: RustCryptoProvider = RustCryptoProvider;
const POLICY: DigestPolicy = DigestPolicy::HIGH_SECURITY;
const N: NonZeroU128 = NonZeroU128::MIN;
fn c(v: u8) -> Commitment {
    Commitment([v; 64])
}
fn scope() -> StreamScope {
    StreamScope {
        tenant: TenantId::new(N),
        stream: N,
        operation: N,
        generation: NonZeroU64::MIN,
        previous_segment: None,
        manifest_generation: 3,
        predecessor_manifest: c(1),
        policy_epoch: 2,
    }
}
fn intent(action: Action) -> Entry {
    Entry::Intent(AuditIntent {
        actor: ActorId::new(N),
        policy: PolicyId::new(N),
        occurred_at: 10,
        trusted_time_evidence: c(2),
        protected_details: c(1),
        action,
    })
}
fn permit(empty_result: bool) -> Entry {
    Entry::Permit(ReadReleasePermit {
        empty_result,
        snapshot: c(1),
        query: c(2),
        plan: c(3),
        label: c(4),
        response_stream: N,
        expires_at: 20,
        revocation_epoch: 5,
    })
}
fn check() -> ReleaseCheck {
    ReleaseCheck {
        time: 11,
        policy_epoch: 2,
        revocation_epoch: 5,
    }
}
fn fail() -> Entry {
    Entry::Terminal(Terminal {
        outcome: Outcome::FailedBeforePermit,
        evidence: ReleasePrefixEvidence::NoRelease(NoReleaseReason::FailedBeforePermit),
        time: 12,
        denial_proof: None,
    })
}
// Echo fixture isolates transcript binding. It is not a signature implementation.
struct Authority;
impl AuditAuthority for Authority {
    fn sign(&mut self, _: &StreamScope, m: Commitment) -> Result<SignatureSet> {
        Ok(SignatureSet::new(alloc::vec![SignatureEnvelope::new(
            AlgorithmId::Ed25519,
            CryptoEpoch::new(1),
            "test-only",
            m.0.to_vec()
        )?])?)
    }
}
impl AuditVerifier for Authority {
    fn verify(&self, _: &StreamScope, m: Commitment, s: &SignatureSet) -> Result<()> {
        match s.envelopes() {
            [v] if v.signature() == m.0 => Ok(()),
            _ => Err(JournalError::Authority),
        }
    }
}
#[derive(Default)]
struct Sink {
    head: Cell<Option<Commitment>>,
    barriers: alloc::vec::Vec<AuditBarrier>,
    fail: u64,
}
impl AuditSink for Sink {
    fn persist(
        &mut self,
        _: &StreamScope,
        r: &SignedRecord,
        h: Commitment,
        b: AuditBarrier,
    ) -> Result<()> {
        if self.fail == r.sequence {
            return Err(JournalError::Durability);
        }
        self.head.set(Some(h));
        self.barriers.push(b);
        Ok(())
    }
}
#[test]
fn committed_checkpoints_detect_missing_reordered_and_rebound_records() -> Result<()> {
    let (mut a, mut sink) = (Authority, Sink::default());
    let mut w = JournalWriter::new(&D, scope(), &mut a, &mut sink)?;
    let first = w.append(intent(Action::Read(Profile::High)))?;
    let p = w.append(permit(false))?;
    assert!(
        w.append(Entry::ReleaseStarted(ReleaseCheck {
            time: 20,
            ..check()
        }))
        .is_err()
    );
    assert!(
        w.append(Entry::ReleaseStarted(ReleaseCheck {
            revocation_epoch: 6,
            ..check()
        }))
        .is_err()
    );
    let start = w.append(Entry::ReleaseStarted(check()))?;
    assert!(
        w.append_batch(
            ReleaseCheck {
                policy_epoch: 3,
                ..check()
            },
            [(b"a".as_slice(), None)]
        )
        .is_err()
    );
    let b = w.append_batch(check(), [(b"a".as_slice(), None)])?;
    let last = w.append(Entry::Terminal(Terminal {
        outcome: Outcome::Completed,
        evidence: w.exact_prefix().ok_or(JournalError::Invalid)?,
        time: 12,
        denial_proof: None,
    }))?;
    assert!(w.append(fail()).is_err());
    let root = w.checkpoint(POLICY)?;
    let mut r = JournalVerifier::new(&D, scope())?;
    assert!(r.accept(&p, &Authority).is_err());
    r.accept(&first, &Authority)?;
    assert!(r.accept(&first, &Authority).is_err());
    assert!(r.accept(&start, &Authority).is_err());
    assert!(r.require_root(&root, POLICY).is_err());
    let mut bad_scope = scope();
    bad_scope.predecessor_manifest = c(99);
    assert!(
        JournalVerifier::new(&D, bad_scope)?
            .accept(&first, &Authority)
            .is_err()
    );
    let tampered = SignedRecord::from_parts(
        p.sequence,
        p.previous,
        &encode_entry(&permit(true)),
        p.signatures.clone(),
    )?;
    assert!(r.accept(&tampered, &Authority).is_err());
    for record in [&p, &start, &b, &last] {
        r.accept(record, &Authority)?;
    }
    r.require_root(&root, POLICY)?;
    assert!(r.is_terminal());
    let next = StreamScope {
        generation: NonZeroU64::new(2).ok_or(JournalError::Invalid)?,
        operation: NonZeroU128::new(2).ok_or(JournalError::Invalid)?,
        previous_segment: Some(r.segment_commitment()?),
        ..scope()
    };
    JournalVerifier::new(&D, next)?.require_predecessor(&r)?;
    for wrong in [
        StreamScope {
            predecessor_manifest: c(0),
            ..next
        },
        StreamScope {
            previous_segment: Some(c(9)),
            ..next
        },
        StreamScope {
            operation: N,
            ..next
        },
    ] {
        assert!(
            JournalVerifier::new(&D, wrong)?
                .require_predecessor(&r)
                .is_err()
        );
    }
    Ok(())
}
#[test]
fn ambiguous_durability_stops_release_and_checkpoint() -> Result<()> {
    let (mut a, mut s) = (
        Authority,
        Sink {
            fail: 3,
            ..Sink::default()
        },
    );
    let mut w = JournalWriter::new(&D, scope(), &mut a, &mut s)?;
    w.append(intent(Action::Read(Profile::Standard)))?;
    w.append(permit(false))?;
    assert!(matches!(
        w.append(Entry::ReleaseStarted(check())),
        Err(JournalError::Durability)
    ));
    assert!(matches!(
        w.append(Entry::ReleaseStarted(check())),
        Err(JournalError::Poisoned)
    ));
    assert!(matches!(w.checkpoint(POLICY), Err(JournalError::Poisoned)));
    assert_eq!(s.barriers.len(), 2);
    Ok(())
}
#[test]
fn mutations_require_matching_wal_and_receipt_kind() -> Result<()> {
    let tx = TxId::new(N);
    for action in [
        Action::FactWrite {
            tx,
            fact: FactId::new(N),
        },
        Action::WorldPromotion {
            source: c(1),
            target: c(2),
            base: c(3),
            tx,
        },
        Action::Administrative {
            kind: AdminKind::BreakGlass,
            tx,
            target: c(4),
            approval: c(5),
        },
    ] {
        let (mut a, mut s) = (Authority, Sink::default());
        let mut w = JournalWriter::new(&D, scope(), &mut a, &mut s)?;
        w.append(intent(action))?;
        assert!(w.append(permit(false)).is_err());
        let commit = WriteCommitReceipt {
            tx,
            wal_root: c(6),
            world_revision: c(7),
            output_generation: 4,
        };
        let admin = Entry::AdministrativeReceipt {
            commit,
            outcome_proof: c(8),
        };
        let (valid, wrong) = if matches!(action, Action::Administrative { .. }) {
            (admin, Entry::Write(commit))
        } else {
            (Entry::Write(commit), admin)
        };
        assert!(w.append(wrong).is_err());
        w.append(valid)?;
        assert!(
            matches!(s.barriers.as_slice(),[AuditBarrier::SameWal{tx:a,intent:i},AuditBarrier::CommittedWal{tx:b,intent:j,wal_root}] if *a==tx && *b==tx && i.matches(*j) && wal_root.matches(c(6)))
        );
    }
    Ok(())
}
#[test]
fn canonical_bytes_are_strict_and_payloads_distinguish_redaction() -> Result<()> {
    let bytes = encode_entry(&fail());
    assert_eq!(bytes, [1, 5, 2, 12, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2]);
    for end in 0..bytes.len() {
        assert!(decode_entry(&bytes[..end]).is_err());
    }
    for (i, v) in [(0, 2), (1, 8), (2, 10), (11, 2), (12, 5), (13, 5)] {
        let mut b = bytes.clone();
        b[i] = v;
        assert!(decode_entry(&b).is_err());
    }
    let mut trailing = bytes;
    trailing.push(0);
    assert!(decode_entry(&trailing).is_err());
    let key = b"a".as_slice();
    let (a, n, size) = batch_payload_digest(&D, [(key, None)])?;
    // Independent hashlib SHA3-512: fold(empty, item("a", absent, "")).
    assert_eq!(
        a.0,
        [
            199, 106, 237, 149, 150, 69, 14, 19, 8, 139, 80, 3, 38, 42, 86, 205, 28, 102, 124, 243,
            170, 233, 116, 118, 228, 101, 113, 18, 165, 93, 16, 237, 205, 214, 245, 123, 92, 15,
            43, 151, 60, 3, 218, 38, 11, 116, 178, 32, 99, 48, 219, 130, 177, 33, 115, 245, 167,
            212, 186, 82, 152, 119, 166, 214
        ]
    );
    let (b, _, _) = batch_payload_digest(&D, [(key, Some(&[][..]))])?;
    assert_eq!((n, size), (1, 10));
    assert!(!a.matches(b));
    assert!(batch_payload_digest(&D, [(key, None), (key, None)]).is_err());
    assert!(batch_payload_digest(&D, [(key, Some(&alloc::vec![0;65536][..]))]).is_err());
    Ok(())
}
