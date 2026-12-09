use alloc::vec::Vec;
use core::num::{NonZeroU64, NonZeroU128};
use skrifheim::{
    anchor::*,
    core::{DatabaseId, TenantId},
    crypto::*,
    crypto_provider::*,
};

const POLICY: DigestPolicy = DigestPolicy::HIGH_SECURITY;
const BINDING: WitnessBinding = WitnessBinding {
    service: NonZeroU128::MIN,
    credential_epoch: NonZeroU64::MIN,
};
fn db() -> DatabaseId {
    DatabaseId::new(NonZeroU128::MIN)
}
fn state() -> Result<RootState> {
    Ok(RootState {
        manifest: ManifestDigest::new(POLICY, &[1; 32])?,
        policy_epoch: 1,
        key_state: KeyStateDigest::new(POLICY, &[2; 32])?,
        audit_root: AuditRootDigest::new(POLICY, &[3; 32])?,
    })
}
fn genesis() -> Result<AnchoredDatabaseRoot> {
    AnchoredDatabaseRoot::new(db(), NonZeroU64::MIN, state()?, None)
}
fn next(parent: &AnchoredDatabaseRoot, state: RootState) -> Result<AnchoredDatabaseRoot> {
    AnchoredDatabaseRoot::new(
        db(),
        NonZeroU64::new(parent.generation() + 1).ok_or(AnchorError::Invalid)?,
        state,
        Some(parent.digest(&RustCryptoProvider)?),
    )
}

// A test-only, independently keyed authenticator using the admitted AEAD
// provider with an empty body and the complete observation transcript as AAD.
struct Sequence(u8);
impl EntropySource for Sequence {
    fn fill(&mut self, out: &mut [u8]) -> CryptoResult<()> {
        self.0 = self
            .0
            .checked_add(1)
            .ok_or(CryptoError::EntropyUnavailable)?;
        out.fill(self.0);
        Ok(())
    }
}
fn context(t: CryptoTranscript) -> Result<AeadContext> {
    AeadContext::new(
        KeyId::from_u128(1).ok_or(AnchorError::Invalid)?,
        CryptoEpoch::new(1),
        EncryptionDomain::wal(TenantId::new(NonZeroU128::MIN), None, None),
        [99; 32],
        t,
    )
    .map_err(|_| AnchorError::Invalid)
}
fn key(seed: u8) -> Result<SecretKeyBuffer> {
    SecretKeyBuffer::generate(
        &mut Sequence(seed),
        &context(CryptoTranscript::new(TranscriptKind::WitnessObservation))?,
    )
    .map_err(|_| AnchorError::Invalid)
}
struct Verifier(SecretKeyBuffer);
impl WitnessAuthenticator for Verifier {
    fn verify(&self, _: WitnessBinding, t: CryptoTranscript, proof: &[u8]) -> Result<()> {
        let ctx = context(t)?;
        let proof = AeadEnvelope::decode(proof).map_err(|_| AnchorError::Authentication)?;
        AeadEngine::new(RustCryptoProvider, Sequence(0))
            .open(&self.0, &ctx, &proof)
            .map(|_| ())
            .map_err(|_| AnchorError::Authentication)
    }
}
type Client = AnchorClient<RustCryptoProvider, Sequence, Verifier>;

#[test]
fn a_valid_observation_of_the_old_head_is_not_a_commit_acknowledgement() -> Result<()> {
    struct ReadOnly(Witness);
    impl FreshnessAnchor for ReadOnly {
        fn current(&mut self, r: &WitnessRequest) -> Result<WitnessReply> {
            self.0.current(r)
        }
        fn compare_and_advance(
            &mut self,
            r: &WitnessRequest,
            _: &AnchoredDatabaseRoot,
            _: &AnchoredDatabaseRoot,
        ) -> Result<WitnessReply> {
            self.current(r)
        }
    }
    let mut witness = ReadOnly(Witness::new()?);
    let mut c = client(BINDING, 42)?;
    let first = genesis()?;
    let staged = next(&first, state()?)?;
    assert_eq!(
        c.advance(&mut witness, &first, &staged),
        Err(AnchorError::LocalAhead)
    );
    c.check_active(Some(&mut witness), &first)?;
    Ok(())
}
fn client(binding: WitnessBinding, seed: u8) -> Result<Client> {
    Ok(AnchorClient::new(
        db(),
        POLICY,
        binding,
        RustCryptoProvider,
        Sequence(20),
        Verifier(key(seed)?),
    ))
}
struct Witness {
    root: AnchoredDatabaseRoot,
    key: SecretKeyBuffer,
    engine: AeadEngine<RustCryptoProvider, Sequence>,
    cached: Vec<u8>,
    replay: bool,
    failure: Option<AnchorError>,
    lose_ack: bool,
}
impl Witness {
    fn new() -> Result<Self> {
        Ok(Self {
            root: genesis()?,
            key: key(42)?,
            engine: AeadEngine::new(RustCryptoProvider, Sequence(100)),
            cached: Vec::new(),
            replay: false,
            failure: None,
            lose_ack: false,
        })
    }
}
impl FreshnessAnchor for Witness {
    fn current(&mut self, r: &WitnessRequest) -> Result<WitnessReply> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        if !self.replay {
            if r.binding != BINDING {
                return Err(AnchorError::WrongBinding);
            }
            let ctx = context(r.observation_transcript(&self.root, &RustCryptoProvider)?)?;
            self.cached = self
                .engine
                .seal(
                    &self.key,
                    &ctx,
                    SensitivePlaintextBuffer::from_vec(Vec::new())
                        .map_err(|_| AnchorError::Invalid)?,
                )
                .map_err(|_| AnchorError::Invalid)?
                .encode();
        }
        WitnessReply::new(self.root.clone(), self.cached.clone())
    }
    fn compare_and_advance(
        &mut self,
        r: &WitnessRequest,
        expected: &AnchoredDatabaseRoot,
        to: &AnchoredDatabaseRoot,
    ) -> Result<WitnessReply> {
        if r.binding != BINDING {
            return Err(AnchorError::WrongBinding);
        }
        if compare_and_advance(&RustCryptoProvider, &self.root, expected, to)? == Advance::Install {
            self.root = to.clone();
        }
        if self.lose_ack {
            self.lose_ack = false;
            return Err(AnchorError::Ambiguous);
        }
        self.current(r)
    }
}

#[test]
fn anchor_root_transcript_matches_independent_sha3_fixtures() -> Result<()> {
    let first = genesis()?;
    let second = next(&first, state()?)?;
    assert_eq!(
        first.digest(&RustCryptoProvider)?.digest_bytes(),
        &[
            30, 10, 233, 69, 27, 157, 210, 146, 248, 143, 73, 188, 61, 179, 19, 147, 19, 226, 97,
            82, 103, 224, 154, 204, 140, 95, 160, 216, 207, 193, 13, 175
        ]
    );
    assert_eq!(
        second.digest(&RustCryptoProvider)?.digest_bytes(),
        &[
            97, 17, 70, 251, 128, 46, 173, 126, 43, 177, 217, 134, 59, 187, 129, 143, 153, 36, 156,
            166, 217, 253, 117, 82, 230, 198, 124, 12, 16, 95, 106, 32
        ]
    );
    Ok(())
}

#[test]
fn active_startup_and_ambiguous_retry_require_exact_witness_head() -> Result<()> {
    let mut c = client(BINDING, 42)?;
    let mut w = Witness::new()?;
    let first = genesis()?;
    let second = next(&first, state()?)?;
    assert_eq!(c.check_active(None, &first), Err(AnchorError::Unavailable));
    c.check_active(Some(&mut w), &first)?;
    assert_eq!(
        c.check_active(Some(&mut w), &second),
        Err(AnchorError::LocalAhead)
    );
    w.lose_ack = true;
    assert_eq!(
        c.advance(&mut w, &first, &second),
        Err(AnchorError::Ambiguous)
    );
    c.advance(&mut w, &first, &second)?;
    c.check_active(Some(&mut w), &second)?;
    assert_eq!(
        c.check_active(Some(&mut w), &first),
        Err(AnchorError::Stale)
    );
    for e in [AnchorError::Unavailable, AnchorError::Timeout] {
        w.failure = Some(e);
        assert_eq!(c.check_active(Some(&mut w), &second), Err(e));
        assert_eq!(
            HistoricalInspection::open(db(), &first)?
                .root()
                .generation(),
            1
        );
        assert_eq!(w.root.generation(), 2);
    }
    Ok(())
}

#[test]
fn authenticated_comparisons_detect_splits_and_do_not_bridge_gaps() -> Result<()> {
    let mut w = Witness::new()?;
    let mut c = client(BINDING, 42)?;
    let first = c.current(&mut w)?;
    let second = next(first.root(), state()?)?;
    w.root = second.clone();
    let a = c.current(&mut w)?;
    a.check_after(&first)?;
    c.check_active_after(&mut w, &second, &first)?;
    w.root = first.root().clone();
    assert_eq!(
        c.check_active_after(&mut w, first.root(), &a),
        Err(AnchorError::Stale)
    );
    w.root = second.clone();
    c.current(&mut w)?.check_after(&a)?;
    assert_eq!(first.check_after(&a), Err(AnchorError::Stale));
    let mut s = state()?;
    s.policy_epoch = 2;
    let fork = next(first.root(), s)?;
    w.root = fork.clone();
    assert_eq!(
        c.current(&mut w)?.check_after(&a),
        Err(AnchorError::Conflict)
    );
    assert_eq!(
        c.advance(&mut w, first.root(), &second),
        Err(AnchorError::Conflict)
    );
    let third = next(&fork, fork.state().clone())?;
    c.advance(&mut w, &fork, &third)?;
    let b = c.current(&mut w)?;
    assert_eq!(b.check_after(&first), Err(AnchorError::MissingHistory));
    assert_eq!(b.check_after(&a), Err(AnchorError::ChainMismatch));
    assert_eq!(
        c.advance(&mut w, first.root(), &second),
        Err(AnchorError::Stale)
    );
    Ok(())
}

#[test]
fn replay_wrong_keys_and_replacement_are_denied() -> Result<()> {
    let mut w = Witness::new()?;
    let mut c = client(BINDING, 42)?;
    c.current(&mut w)?;
    w.replay = true;
    assert!(matches!(
        c.current(&mut w),
        Err(AnchorError::Authentication)
    ));
    let mut replacement = BINDING;
    replacement.credential_epoch = NonZeroU64::new(2).ok_or(AnchorError::Invalid)?;
    assert!(matches!(
        client(replacement, 42)?.current(&mut w),
        Err(AnchorError::Authentication)
    ));
    replacement = BINDING;
    replacement.service = NonZeroU128::new(2).ok_or(AnchorError::Invalid)?;
    assert!(matches!(
        client(replacement, 42)?.current(&mut w),
        Err(AnchorError::Authentication)
    ));
    w.replay = false;
    assert!(matches!(
        client(BINDING, 43)?.current(&mut w),
        Err(AnchorError::Authentication)
    ));
    Ok(())
}

#[test]
fn malformed_chain_and_profile_transitions_do_not_install() -> Result<()> {
    let first = genesis()?;
    let two = NonZeroU64::new(2).ok_or(AnchorError::Invalid)?;
    let digest = first.digest(&RustCryptoProvider)?;
    assert!(
        AnchoredDatabaseRoot::new(db(), NonZeroU64::MIN, state()?, Some(digest.clone())).is_err()
    );
    assert!(AnchoredDatabaseRoot::new(db(), two, state()?, None).is_err());
    let mut mixed = state()?;
    mixed.audit_root =
        AuditRootDigest::new(DigestPolicy::new(DigestStrength::Shake256_256), &[3; 32])?;
    assert!(AnchoredDatabaseRoot::new(db(), two, mixed, Some(digest.clone())).is_err());
    let wrong = AnchoredDatabaseRoot::new(
        db(),
        two,
        state()?,
        Some(AnchorDigest::new(POLICY, &[9; 32])?),
    )?;
    let mut w = Witness::new()?;
    let mut c = client(BINDING, 42)?;
    assert_eq!(
        c.advance(&mut w, &first, &wrong),
        Err(AnchorError::ChainMismatch)
    );
    let mut regressed = state()?;
    regressed.policy_epoch = 0;
    assert_eq!(
        c.advance(&mut w, &first, &next(&first, regressed)?),
        Err(AnchorError::Stale)
    );
    let last = AnchoredDatabaseRoot::new(db(), NonZeroU64::MAX, state()?, Some(digest))?;
    assert_eq!(c.advance(&mut w, &last, &first), Err(AnchorError::Stale));
    assert_eq!(w.root.generation(), 1);
    let other = DatabaseId::from_u128(2).ok_or(AnchorError::Invalid)?;
    assert!(HistoricalInspection::open(other, &first).is_err());
    let foreign = AnchoredDatabaseRoot::new(other, NonZeroU64::MIN, state()?, None)?;
    assert_eq!(
        c.check_active(Some(&mut w), &foreign),
        Err(AnchorError::WrongBinding)
    );
    Ok(())
}

#[test]
fn same_generation_different_security_state_and_entropy_failure_deny_open() -> Result<()> {
    let mut w = Witness::new()?;
    let mut c = client(BINDING, 42)?;
    for i in 0..4 {
        let mut s = state()?;
        match i {
            0 => s.manifest = ManifestDigest::new(POLICY, &[4; 32])?,
            1 => s.policy_epoch += 1,
            2 => s.key_state = KeyStateDigest::new(POLICY, &[4; 32])?,
            _ => s.audit_root = AuditRootDigest::new(POLICY, &[4; 32])?,
        }
        let different = AnchoredDatabaseRoot::new(db(), NonZeroU64::MIN, s, None)?;
        assert_eq!(
            c.check_active(Some(&mut w), &different),
            Err(AnchorError::Conflict)
        );
    }
    let mut offline = AnchorClient::new(
        db(),
        POLICY,
        BINDING,
        RustCryptoProvider,
        Sequence(255),
        Verifier(key(42)?),
    );
    assert_eq!(
        offline.check_active(Some(&mut w), &genesis()?),
        Err(AnchorError::Unavailable)
    );
    assert!(WitnessReply::new(genesis()?, Vec::new()).is_err());
    assert!(WitnessReply::new(genesis()?, alloc::vec![0; MAX_VARIABLE_SIGNATURE_BYTES+1]).is_err());
    Ok(())
}
