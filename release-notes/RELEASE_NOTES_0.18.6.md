# skrifheim v0.18.6

Status: implementation candidate; independent pentest pending.

- Fixed Unix storage opens using the wrong Linux no-follow flag on AArch64.
  The only new direct dependency relationship is the already locked libc
  constant in the Unix host. No unsafe API or default-core dependency added.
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
