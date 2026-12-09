# skrifheim freshness anchor

Status: v0.18.7 portable contract, **no qualified production provider**.
An authentic old database directory is still old. Neither an AEAD tag, a
manifest signature nor a checkpoint file beside the data proves freshness.

## What is compared

Provision a database ID, digest profile, witness service identity, credential
epoch and verifier outside the database directory. Do not select any of them
from the candidate manifest. Generation starts at one, without a predecessor.
Subsequent generations advance by exactly one, do not roll back policy epoch,
and commit to the full previous anchor digest. The versioned root transcript
binds database, generation, digest profile, manifest, policy epoch, key state,
audit root and predecessor, using tagged lengths and little-endian integers.

The host supplies an admitted CSPRNG, digest engine and pinned signature or
MAC verifier. Each read or CAS requires a fresh challenge and an authenticated
observation of the resulting head. The observation transcript binds service,
credential epoch, challenge, database, profile, generation and root digest.
Both operations attest **state**, not the identity of the writer that won a
race. Clients must not treat a matching head as proof they were that writer.
The isolated tests authenticate these transcripts with an empty-body AEAD
fixture; this is not a production protocol or a privileged key distribution.

## Provider decision

Use an independent **remote monotonic witness** as the first host adapter.
The storage process must not be able to reset its authority or restore its
backing state from a database backup. The portable crate neither contacts a
service nor implements one. An admitted adapter must pin the service and
verification key, mutually authenticate a versioned transport, authorize the
writer for the specific database, bound messages before allocation, apply
deadlines and return only redacted diagnostics. Store credentials in a host
keystore or HSM. Never accept a key, witness URL, mock or downgrade from a
database file. The witness serializes the comparison and durable installation
in a single transaction, then attests the new head. A timeout after dispatch
is an unknown write outcome; neither timeout nor unavailability is success.

An independent monotonic backend or independently retained and cross-checked
observations are required. Two authenticated divergent roots at one generation
are evidence of inconsistency. Check consecutive predecessor links; a gap
needs authenticated intervening history. A malicious witness can still show
one isolated client a consistent stale history. A signature is not proof of
global consistency; a shared-key MAC is not transferable blame evidence.
No alternate TPM, HSM, WORM or threshold provider is qualified by this release.

## Commit and recovery

1. Retain the old head. Make the candidate WAL, objects, manifest and staging
   directory entries durable and independently verifiable **before** CAS.
2. Compare the full expected head and install its exact successor. If already
   at that successor, a retry succeeds without another increment. Otherwise
   reject a stale generation, competing root, invalid chain or epoch change
   backwards. Never retry by silently rebasing a rejected protected operation.
3. Only after an authenticated match, publish and sync the local active
   pointer. Acknowledge protected success only after both sides are durable.
   Do not prune needed WAL, old state or the staged candidate early.
4. Crash before CAS: the old matching head may resume; a newer staged root
   is not acknowledged. Crash after CAS or lost reply: re-read the witness
   and recover the exact authenticated staged manifest, or retry the identical
   CAS. If those local bytes are gone, stop. Do not roll the witness back.

For active high-assurance startup, authenticate the local manifest and its
dependencies, then require a live exact match. An old generation, local head
ahead, divergent digest, bad proof, missing witness, failure of entropy or
deadline expiry denies active service. This contract does not authenticate
the local manifest itself. There is no degraded writable or cached-read mode.

Per-operation protection covers durable commits, policy changes, credential
revocations, compromised/erased key state, one-time or break-glass approval
consumption, and mandatory audit events before protected data leaves the
process. Batch only operations whose success/release can wait for the same
anchored head. In a checkpoint-only profile **everything after the last
external checkpoint can be lost without detection**; expose the configured
generation/time window and do not acknowledge those operations as protected.
An offline signed checkpoint is a lower bound unless independently proven
latest. It cannot satisfy the live active-open check.

## Operator procedures

- Provision genesis once through a separate authenticated operator workflow;
  ordinary startup or CAS cannot initialize an empty witness.
- Rotate credentials by attesting the same head under old and new pins,
  recording independently approved continuity, advancing the external
  configuration, then revoking the old credential. Treat witness replacement
  as a migration: freeze writes, verify the last independent checkpoint,
  seed and verify the replacement, fence the former writer and audit cutover.
  A changed service or epoch is not accepted as continuity by the API.
- On compromise, revoke and fence credentials externally. Deny active service
  until the trusted head and a clean authority are independently established.
- Permanent loss: explicitly inspect historical **metadata only**. A future
  recovery-world fork requires authorization, verified inputs, isolated scope
  and provenance. Re-provisioning requires explicit approval, evidence of the
  loss, a new fenced database identity and an audited genesis. Never replace
  an active root with a historical one or reuse emergency approvals.

Manifest selection, staged-root discovery, real crash durability and host
provider qualification remain prerequisites for production recovery. No
current WAL v1 append, read, policy action or release uses a live anchor.
