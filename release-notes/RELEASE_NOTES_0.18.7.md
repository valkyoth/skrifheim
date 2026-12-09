# skrifheim v0.18.7

Status: release candidate; maintainer-supplied pentest passed on `0685f3f`.

- New no-std anchor crate defines canonical root and witness transcripts,
  idempotent CAS decisions, live authenticated active-open checks, historical
  metadata inspection and comparison of independent observations. A remote
  monotonic witness is the reference design, not an available deployment.
- Updated sanitization to 2.2.1 (packaged Rust source unchanged) and BLAKE3
  to 1.8.9 (upstream input checks and backend fixes). Retained alloc-only
  sanitization and pure BLAKE3, defaults disabled. Updated both Cargo locks;
  no new external package. The existing frozen world-ID test remains in force.
- Verification includes independent SHA3 root fixtures, authenticated
  retry/timeout, stale and competing head, changed policy/key/audit state,
  replay and replacement tests. Run `scripts/release_0_18_7_gate.sh` for the
  candidate; the normal pentest and GitHub process is unchanged.

See the [freshness contract](../docs/freshness-anchor.md) for credential
lifecycle, crash ordering and acknowledgement rules. No production transport,
external monotonic state, durable manifests, storage encryption migration or
production anti-rollback guarantee is introduced.

The review found no new implementation vulnerability. Its five deployment
blockers remain open: the witness is not on the storage path, WAL and segment
integrity is not authenticated, branch IDs do not identify immutable state,
world budgets are not service-wide, and query inputs are not bound to an
authenticated snapshot. No code change was required for this checkpoint.
