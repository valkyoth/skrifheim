#!/usr/bin/env sh
set -eu

cargo fmt --all --check
scripts/check_shell_syntax.sh
sh scripts/check_version_plan_semver_tests.sh
scripts/check_doc_links.sh
scripts/validate-release-metadata.sh
scripts/validate-engineering-policy.sh
sh scripts/check_crypto_provider_boundary.sh
python3 scripts/dependency_baseline.py
python3 scripts/test_release_baseline.py
for profile in '' rustcrypto-provider os-entropy 'rustcrypto-provider,os-entropy'; do
    cargo test --locked -p skrifheim --no-default-features --features "$profile"
done
scripts/validate-modularity-policy.sh
scripts/validate-security-policy.sh
sh scripts/check_security_derive_tests.sh
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
python3 scripts/assurance_tests.py
python3 scripts/assurance.py smoke all
