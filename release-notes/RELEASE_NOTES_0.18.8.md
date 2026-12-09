# skrifheim v0.18.8

Status: implementation candidate; independent pentest pending.

- Portable chained audit records cover protected reads, fact writes, world
  promotion and administrative operations. Live construction and offline
  verification share the same transition rules. A failed durability call
  stops the writer even when the outcome on disk is ambiguous.
- A read permit, release-start record and high-profile batch markers describe
  what may have left the process, never what a client received.
- Tests cover the terminal evidence matrix, strict encoding, missing and
  reordered records, stale scope, signed-head substitution, root mismatch,
  WAL intent coupling and durability failure. No new external dependencies.

See the [contract and host obligations](../docs/chained-audit.md). Run
`scripts/release_0_18_8_gate.sh` for the candidate. A production audit signer,
durable WAL coupling, manifest publication and external checkpoints remain
unimplemented; this is not a production audit log.
