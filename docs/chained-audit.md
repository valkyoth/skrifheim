# Chained audit journal

v0.18.8 defines what a verifier can establish from signed records and a
trusted checkpoint. It does not provide the signing service, trusted clock,
persistent audit store, or protected response transport. An internally
consistent chain alone cannot detect rollback or an omitted tail.

## Roots and ordering

One tenant stream generation contains one operation. Scope binds tenant,
stream, generation, unique operation ID, predecessor manifest and generation,
prior segment commitment, and policy epoch. Sequence numbers start at one.
Each signed message binds scope, sequence, previous signed head, intent and
tagged receipt. The head commits to the ordered signature envelopes, including
algorithms, credential epochs and key IDs. Scope and the expected latest root
come from an authenticated catalog and an independent freshness observation,
never from the candidate records. Verify successive generations with
`require_predecessor`, then compare the latest root with `require_root`.
The verifier distinguishes an anchored prefix from a terminal operation.

Publish manifest M[n] with audit root A[n]. Intents bind M[n-1], never the
resulting WAL, manifest or audit root. A mutating WAL transaction commits
the intent digest (or a durable outbox binding it). Only after the WAL commit
is known can its receipt bind that intent, the WAL root, resulting world
revision and output generation. Administrative receipts also bind the outcome
proof. Promotion identifies source, target and fork base. Administrative key
events identify key state in the target commitment; break-glass identifies
scope and approval. The host must verify what each commitment names.

## Protected reads

| Durable phase | Permitted evidence |
| --- | --- |
| Intent only | Denial with policy-denial proof, or failure before permit; matching no-release reason only. |
| Permit, not started | Unused expiration at or after expiry, or cancellation; matching no-release reason only. |
| Started, completed | Authorized empty result: exact empty digest. Nonempty high profile: exact marked prefix. Nonempty standard profile: unknown, unmarked stream. |
| Started, interrupted | Partial, failed, disconnected or indeterminate; exact if marked, otherwise explicitly unknown. |

No phase permits two terminals. A permit binds snapshot, query, authorized
plan, result label, response stream, expiry and revocation epoch. Resolve these
from trusted services, not request parameters. Recheck trusted time and
policy/revocation epochs before starting or marking a batch. High-profile
transport may hand off only the canonical items whose marker is durable;
an empty permit may not release any items. The standard profile admits
uncertainty about the prefix, not weaker authorization. A marker proves an
upper bound on possible release, not delivery, even after normal completion.

The v1 entry codec uses fixed-width little-endian integers, one-byte tags,
full 64-byte commitments and exact consumption (512-byte entry limit).
Audit transcripts use ordered length-delimited fields under
`skrifheim/audit-journal/v1`. Independent roles distinguish scope (1),
receipt (2), batch marker (3), cumulative batch root (4), record (5), segment
(6), signed head (7), external typed root (8), empty batch (10), item (11)
and ordered fold (12). Internal commitments are SHA3-512. External root
strength is configured by the anchor owner. Batch keys are nonempty,
strictly increasing bytes; duplicate keys are invalid. Count canonical bytes
as two u32 lengths, key, presence byte and value. Redaction differs from an
empty value. Compression and transport framing do not enter the commitment.

## Host obligations

Only a separate scoped authority may sign; missing, stale and revoked keys
all fail as authority errors. Structural decoding is never verification.
Atomically compare-and-append against the durable stream head and enforce
unique operations across generations. Implement the requested WAL or audit
stream barrier before returning success. An in-memory queue is not durable.
Do not release bytes or acknowledge mandatory operations on failure. After
an ambiguous persist, stop and reconcile with authenticated storage; never
retry by blindly starting a new generation. A production service also needs
bounded admission and crash recovery for operations left without a terminal.

Compaction must retain verifiable signed sequences (or authenticated
inclusion evidence under a separately reviewed format), their segment roots,
manifest bindings and external receipts. Never silently replace a historical
root with a compacted one. No compactor or multi-stream root catalog is
implemented in this milestone.
