# skrifheim v0.18.6

Status: release candidate; final maintainer retest passed on `a651f99`.

- Fixed Unix storage opens using the wrong Linux no-follow flag on AArch64.
  The Unix host uses only a constant from the already locked libc crate.
  No unsafe API or new external package added.
- Selected the pure Rust BLAKE3 backend and pinned a previously generated
  world identity in a regression test. No format or identity migration.
- Added a local compile matrix, filesystem probes, an unaligned wire
  fixture and release evidence that distinguishes native from emulated runs.
  Windows storage remains disabled; the matrix does not certify durability.
- Candidate gate: `scripts/release_0_18_6_gate.sh`. Use `--release` only
  after the maintainer's pentest digest is committed. No new GitHub job.

See the [platform and format review](../docs/portability.md) for precise
target coverage, reproduction and remaining qualification work. WAL v1 is
still unauthenticated; neither secure recovery nor crash safety is claimed.

## First pentest

Report on `6b085df`, SHA-256:
`20451df4117e1520e08d7ae77c33cf8baf0c5652fd5fb7c861e2d23d68a775d7`.

- F-01: the materializing WAL reader defaults to 16 MiB per body; explicit
  budgets cannot exceed the 64 MiB format limit. It checks remaining file
  length, reserves fallibly, and stops after an error. Streaming writer
  validation and existing wire bytes are unchanged.
- F-02/F-06: world diffs and both preflights require distinct same-tenant
  direct parent/child IDs and adjacent depths. Ordered sets replace repeated
  vector shifts; duplicate-at-cap remains idempotent and rejected batches
  leave the overlay unchanged. Reports over 4,096 conflicts fail closed.
- F-03: hybrid signature envelopes require Ed25519 in the classical role and
  ML-DSA-65 in the post-quantum role. This is structural, not verification.
- F-04/F-05: removed both public secret callbacks and guarded all heap fact
  payloads before labeling. No raw text/byte access, plaintext cloning or
  ordinary value comparison. Existing alloc-only sanitization, no new package.
- F-07: the compiler forbids unsafe code in the CLI and inheriting workspace
  targets. The existing test suite checks a disposable CLI fixture.

The four deployment blockers remain: unauthenticated storage, caller-supplied
planner inputs, trusted ancestor directories, and no durable revision CAS or
external freshness anchor. None is claimed fixed. No change to release steps.

## Follow-up pentest

The retest of `debea41` confirmed F-01 through F-07, subject to the documented
memory limitations. Report SHA-256:
`a31ccacd04c0587f2d35c2ac470e8fa212a7c31c45c10120d9fc283a2ff42d48`.

- R-01: every root borrows a tenant budget and every fork inherits it.
  Hard maxima are 256 live world handles and 32,768 tracked references per
  scope, with 8,192 references per added or hidden set. Hosts may lower the
  scope limits. Batches charge only new members; failure leaves the overlay
  and quota unchanged. Dropping a world returns its charges. World is no
  longer cloneable. Bounds limit exposure; BTreeSet allocation is not
  fallible and these counts are not byte or process-wide memory guarantees.
  Trusted callers own one single-threaded budget per tenant. A durable/shared
  registry and service-wide limits remain required before untrusted ingress.
- N-01: maintainer decision: keep v0.18.6 as a GitHub source checkpoint,
  not a registry patch release. Cargo publication is disabled for all project
  packages. No version renumbering, insecure shim, RSS gate or new release step.

**Source migration:** move owned strings and byte vectors into `Value::text`
and `Value::bytes`. Move or borrow values, facts, builders and worlds rather
than cloning them; do not compare plaintext values or extract secret bytes via
callbacks. Create `TenantWorldBudget::new(tenant_id)` at tenant scope and pass
a reference to `World::root`; fork from the parent. Use ordered iteration or
membership queries on the fact sets rather than indexing a slice. Pin a
reviewed commit when consuming source, and migrate explicitly between tags.

The final retest found no new Critical, High, Medium or Low vulnerabilities
in the follow-up. N-01 is closed for source checkpoints. R-01 is accepted
only for the trusted single-threaded scaffold: before untrusted ingress,
the host must bind one budget to each authenticated tenant and enforce
service-wide limits. This verdict does not clear the four deployment blockers.
