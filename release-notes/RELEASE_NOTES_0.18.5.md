# skrifheim v0.18.5

Status: release candidate; maintainer retest passed at `793b4c6`.

The local gate generates a CycloneDX 1.6 inventory and checks it against the
all-target, all-feature facade runtime graph. Reviewed normal/build trees in
`security/dependencies/v0.18.5` cover build dependencies too. CI checks the
trees, default core allowlist and independent provider builds; no new job,
nightly CI install or maintainer approval step. Refresh snapshots explicitly
with `python3 scripts/dependency_baseline.py --record` after admission review.

The final gate requires a clean checkout, committed nonempty release notes
and a version-matched PASS digest alone on top of its reviewed parent.
Local provenance includes source revision, Rust host and tool versions,
lockfile and SBOM hashes, pinned container indexes and final digest hash.
Generated output lives in `target/release-evidence`; only reviewed public
evidence belongs in the permanent report. Do not publish raw diagnostic logs.
Source tags do not establish binary reproducibility or GitHub status.

The first pentest reported one Medium finding: Git rename detection could
hide a deletion in the final report-only commit. The readiness check now
accepts exactly one added or modified digest and checks the full tree diff
without rename detection. Regression fixtures cover new and refreshed digests
and preservation of historical evidence with rename detection on or off.
There is no new release step. First report SHA-256:
`21ef8b072d0f566e55e8d13e13d74c61c254ed9789a146a42dacb164d3280fe3`.
The retest confirmed the finding resolved and reported no new vulnerabilities.

## Update review: 2026-11-30

- Updated stable Rust to 1.100.1 (Iterator inference regression fix), BLAKE3
  to 1.8.8 and cargo-deny to 0.22.2. Both Cargo locks were refreshed: arrayvec
  0.7.9, cc 1.12.0, find-msvc-tools 0.1.16 and constant_time_eq 0.6.2.
  The latter adds rustversion 1.0.23 for build-time compiler checks; neither
  it nor upstream assembly is a new project-owned crypto implementation.
- Checked the remaining direct crates and development tools: sanitization
  2.2.0, subtle 2.6.1, sha3 0.12.0, shake 0.1.0, chacha20poly1305 0.11.0,
  poly1305 0.9.1, getrandom 0.4.3, cargo-fuzz 0.13.2, libfuzzer-sys 0.4.13,
  cargo-audit 0.23.0 and cargo-sbom 0.10.0 remain current.
- Compared all 36 external package names across both locks to crates.io stable
  releases. The sole older resolution is r-efi 6.0.0 versus 7.2.0: getrandom
  explicitly requires major 6 for its conditional UEFI backend. No override.
- The only GitHub Action, checkout v7.0.1, remains current and SHA-pinned.
  Default CodeQL is unchanged. Upstream cargo-deny's own locked installer
  warns about yanked sha2 0.11.2; neither project lock includes it.
- The 1.100.1 Docker Hub slim-bookworm and alpine3.24 tags were unavailable.
  The existing reviewed 1.100.0 builder indexes bootstrap the exact 1.100.1
  project toolchain; no floating image tag was substituted.
  The Alpine-only test build links against the image's musl: the bundled
  self-contained link failed to resolve libc getrandom in the test binary.
  No entropy implementation or production build flag changed.

## Verification scope

Run `scripts/release_0_18_5_gate.sh` for the candidate and add `--release`
after a clean pentest. The gate runs debug/release tests, checker controls,
matrix builds, dependency/advisory checks, six ASan fuzz campaigns and both
container checks afresh. The v0.18.4 pentest is historical, not reused as a
verdict on these changes. No change to on-disk semantics or production
storage-security claims.
