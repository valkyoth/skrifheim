#!/usr/bin/env sh
set -eu
case "$#:${1:-}" in
    0:) mode=candidate ;;
    1:--release) mode=release ;;
    *) echo "usage: $0 [--release]" >&2; exit 2 ;;
esac
results="$(mktemp)"
trap 'rm -f "$results"' EXIT
step() {
    name="$1"
    shift
    "$@"
    printf '%s\n' "$name" >> "$results"
}
step workspace scripts/checks.sh
step portability python3 scripts/portability.py
step release-tests cargo test --locked --release --workspace --all-features
step policy cargo deny --locked check
step audit cargo audit
step fuzz-policy cargo deny --locked --manifest-path crates/skrifheim-fuzz/Cargo.toml --config crates/skrifheim-fuzz/deny.toml check
step fuzz-audit cargo audit --file crates/skrifheim-fuzz/Cargo.lock
step campaigns python3 scripts/assurance.py fuzz all
step container scripts/podman_smoke.sh
step alpine podman build -t skrifheim:alpine-tests -f containers/Containerfile.alpine .
if [ "$mode" = release ]; then
    step readiness scripts/validate-release-readiness.sh v0.18.6
fi
python3 scripts/release_evidence.py "$mode" "$results"
echo "v0.18.6 $mode gate passed"
