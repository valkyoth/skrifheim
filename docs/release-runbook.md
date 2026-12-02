# skrifheim Release Runbook

Status: policy

## Normal Development Commits

Regular implementation commits are allowed locally. Pushes are left to the
maintainer. Tags are never created or pushed unless explicitly requested.

Development tags are GitHub source checkpoints, not crates.io releases.
Workspace packages disable registry publication. Rust APIs can change between
checkpoints; document migrations rather than retaining insecure shims.
This policy does not preclude future binary or container distribution.

## Version Stop

1. Confirm the version scope in `docs/VERSION_PLAN.md`.
2. Finish the version deliverables.
3. Run `scripts/checks.sh`.
4. Run `cargo deny check`.
5. Run `cargo audit`.
6. Run the version gate script when one exists, such as `scripts/release_0_7_gate.sh`.
7. Run rootless Podman smoke if the milestone includes container support and it is not already covered by the version gate.
8. Stop and call out the pentest handoff for the exact commit.

Use this handoff text:

```text
vX.Y.Z is ready for pentest. Test this exact commit before release preparation.
```

Do not tag at this stop.

From v0.18.6 keep the [portability checks](portability.md) in subsequent
storage gates. The version script runs them locally and includes the result
digest in provenance; no separate GitHub approval or job is required.

## Pentest Resolution

From v0.18.5 the local version gate generates a validated CycloneDX SBOM
and provenance under `target/release-evidence/<tag>/<mode>`. Record the
command, exit result, tested commit, Rust host and features, lockfile and
SBOM hashes and any explicitly reused (not freshly executed) evidence in
the release notes or permanent digest. Report-only commits cannot include
the hash of their own commit; the final local receipt binds that commit
and digest after the gate checks it. GitHub status is verified separately
for that exact commit. Do not copy raw machine-local logs or credentials
into the report; generated evidence is screened, not guaranteed secret-free.

1. The maintainer writes temporary findings to root `PENTEST.md`.
2. Read `PENTEST.md` completely.
3. Fix release-scope findings.
4. Update tests, docs, and release notes as needed.
5. Remove `PENTEST.md`.
6. Run `scripts/checks.sh`, `cargo deny check`, and `cargo audit` again.
7. Repeat if a new `PENTEST.md` is provided.
8. When the maintainer reports the pentest is green, write or update the
   permanent digest at `security/pentest/<tag>.md`.
9. Commit any final documentation-only release metadata, then commit the
   permanent pentest digest alone as required by the readiness gate. Record
   the exact externally retested implementation commit separately when the
   digest's parent includes locally reviewed documentation-only preparation.
   Source, dependency, tooling or workflow changes require renewed relevant
   verification and must not be presented as documentation-only preparation.
10. Wait for GitHub Actions.

## GitHub Result

1. If GitHub Actions are green, the maintainer tells Codex.
2. Codex verifies the local branch is clean and tags only when explicitly
   instructed.
3. Tags are signed when signing is available in the local Git configuration.
4. Codex pushes only the tag when explicitly instructed.
5. If GitHub Actions fail, the maintainer shares the failure. Codex fixes the
   issue, updates the permanent pentest digest if the fix changes the release
   evidence, commits again, and the project waits for GitHub Actions again.

No release tag is created before both pentest and GitHub Actions are green.
Normal development commits may continue between versions, but a version tag is
only a clean stop after the above loop completes.
