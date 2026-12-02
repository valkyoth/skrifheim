#!/usr/bin/env sh
set -eu
. "${0%/*}/policy_scan.sh"

failed=0

for lib in crates/*/src/lib.rs; do
    case "$lib" in
    crates/skrifheim-storage-host/src/lib.rs)
        continue
        ;;
    esac
    if ! grep -q '#!\[no_std\]' "$lib"; then
        echo "$lib must use #![no_std]" >&2
        failed=1
    fi
    if ! grep -q '#!\[forbid(unsafe_code)\]' "$lib"; then
        echo "$lib must use #![forbid(unsafe_code)]" >&2
        failed=1
    fi
done

if policy_matches -n '\bstd::|extern crate std|use std' crates --glob '*.rs' --glob '!crates/skrifheim-assurance/src/main.rs' --glob '!crates/skrifheim/src/main.rs' --glob '!crates/skrifheim-storage-host/**'; then
    echo "core crates must not import std; use core/alloc or move host-only code into an explicit host-boundary crate" >&2
    failed=1
fi

if policy_matches -n 'target_arch|target_feature|std::arch|core::arch' crates --glob '*.rs'; then
    echo "database crates must not add architecture-specific code paths without an admitted portable-baseline design" >&2
    failed=1
fi

if policy_matches -n '\b(to_ne_bytes|from_ne_bytes)\b' crates --glob '*.rs'; then
    echo "database formats must not use native-endian conversion" >&2
    failed=1
fi

if policy_matches -n 'zeroize' Cargo.toml crates --glob '*.toml' --glob '*.rs' --glob '!crates/skrifheim-crypto-rustcrypto/Cargo.toml'; then
    echo "zeroize is restricted to admitted RustCrypto feature flags; project buffers use sanitization" >&2
    failed=1
fi

if policy_matches -n '^zeroize[[:space:]]*=' crates/skrifheim-crypto-rustcrypto/Cargo.toml; then
    echo "direct zeroize dependency is not admitted" >&2
    failed=1
fi

if policy_matches -n '(^|[^[:alnum:]_-])base64[[:space:]]*=|base64::' Cargo.toml Cargo.lock crates; then
    echo "the base64 crate is not admitted; use base64-ng only after dependency review" >&2
    failed=1
fi

exit "$failed"
