use super::*;
use Outcome::*;
use ReleasePrefixEvidence::*;
// This verifier intentionally accepts every signature: an invalid branch
// must be rejected even when its signer is trusted.
struct Trusted;
impl AuditVerifier for Trusted {
    fn verify(&self, _: &StreamScope, _: Commitment, _: &SignatureSet) -> Result<()> {
        Ok(())
    }
}
struct Capture<'a>(&'a Cell<Option<Commitment>>);
impl AuditSink for Capture<'_> {
    fn persist(
        &mut self,
        _: &StreamScope,
        _: &SignedRecord,
        h: Commitment,
        _: AuditBarrier,
    ) -> Result<()> {
        self.0.set(Some(h));
        Ok(())
    }
}
#[test]
fn terminal_branches_agree_for_live_and_imported_evidence() -> Result<()> {
    let zero = batch_payload_digest(&D, [])?.0;
    for profile in [Profile::High, Profile::Standard] {
        for empty in [true, false] {
            for stage in 1..=4 {
                if stage == 4 && (empty || profile == Profile::Standard) {
                    continue;
                }
                for outcome in [
                    Denied,
                    FailedBeforePermit,
                    ExpiredUnused,
                    CancelledBeforeRelease,
                    Completed,
                    Partial,
                    FailedAfterStart,
                    Disconnected,
                    Indeterminate,
                ] {
                    for index in 0..8 {
                        let head = Cell::new(None);
                        let (mut auth, mut sink) = (Authority, Capture(&head));
                        let mut writer = JournalWriter::new(&D, scope(), &mut auth, &mut sink)?;
                        let mut reader = JournalVerifier::new(&D, scope())?;
                        reader
                            .accept(&writer.append(intent(Action::Read(profile)))?, &Authority)?;
                        if stage >= 2 {
                            reader.accept(&writer.append(permit(empty))?, &Authority)?;
                        }
                        if stage >= 3 {
                            reader.accept(
                                &writer.append(Entry::ReleaseStarted(check()))?,
                                &Authority,
                            )?;
                        }
                        if stage == 4 {
                            reader.accept(
                                &writer.append_batch(check(), [(b"a".as_slice(), None)])?,
                                &Authority,
                            )?;
                        }
                        let evidence = match index {
                            0 => NoRelease(NoReleaseReason::Denied),
                            1 => NoRelease(NoReleaseReason::FailedBeforePermit),
                            2 => NoRelease(NoReleaseReason::ExpiredUnused),
                            3 => NoRelease(NoReleaseReason::CancelledBeforeRelease),
                            4 => ExactZero { result: zero },
                            5 => writer.exact_prefix().unwrap_or(Exact {
                                last_sequence: 0,
                                last_marker: c(0),
                                items: 0,
                                encoded_bytes: 0,
                                batch_root: c(0),
                            }),
                            6 => Unknown(PrefixUnknownReason::UnmarkedStream),
                            _ => Unknown(PrefixUnknownReason::Interrupted),
                        };
                        let wanted = match outcome {
                            Denied => stage == 1 && index == 0,
                            FailedBeforePermit => stage == 1 && index == 1,
                            ExpiredUnused => stage == 2 && index == 2,
                            CancelledBeforeRelease => stage == 2 && index == 3,
                            Completed => match (stage, empty, profile) {
                                (3, true, _) => index == 4,
                                (4, false, _) => index == 5,
                                (3, false, Profile::Standard) => index == 6,
                                _ => false,
                            },
                            _ => (stage == 3 && index == 7) || (stage == 4 && index == 5),
                        };
                        let entry = Entry::Terminal(Terminal {
                            outcome,
                            evidence,
                            time: 21,
                            denial_proof: (outcome == Denied).then_some(c(1)),
                        });
                        let body = encode_entry(&entry);
                        assert_eq!(encode_entry(&decode_entry(&body)?), body);
                        let record = SignedRecord::from_parts(
                            stage + 1,
                            head.get(),
                            &body,
                            Authority.sign(&scope(), c(1))?,
                        )?;
                        assert_eq!(reader.accept(&record, &Trusted).is_ok(), wanted);
                        assert_eq!(writer.append(entry).is_ok(), wanted);
                    }
                }
            }
        }
    }
    Ok(())
}
