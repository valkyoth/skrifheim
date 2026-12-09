"""Local stable-only portability gate. Cargo check is never execution evidence."""
import json
import os
from pathlib import Path
import shutil
import subprocess

from dependency_baseline import ROOT, VERSION


REQUIRED = ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-pc-windows-msvc",
            "aarch64-apple-darwin", "x86_64-unknown-freebsd")
OPTIONAL = ("x86_64-unknown-netbsd", "aarch64-linux-android", "aarch64-apple-ios",
            "riscv64gc-unknown-linux-gnu", "powerpc64-unknown-linux-gnu", "i686-unknown-linux-gnu")
BARE = ("riscv32imac-unknown-none-elf", "thumbv7em-none-eabi")
CONSUMERS = ("public_wire_fixtures_are_accepted_and_exact", "public_crypto_consumer_matches_independent_vectors",
             "unaligned_wal_fixture_preserves_full_width", "anchor::anchor_root_transcript_matches_independent_sha3_fixtures",
             "journal::canonical_bytes_are_strict_and_payloads_distinguish_redaction")
HOST_PROBES = ("create_open_and_exclusive_ownership", "no_replace_publication_rename_and_directory_sync")


def run(*args, env=None, reject=None):
    p = subprocess.run(args, cwd=ROOT, env=env, text=True, stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, timeout=600)
    if reject is not None:
        if p.returncode and reject in p.stdout:
            return ""
        raise ValueError(f"expected explicit unsupported adapter rejection: {p.stdout}")
    if p.returncode:
        raise RuntimeError(p.stdout)
    return p.stdout


def require_tests(output, names):
    for name in names:
        if not any(row in (f"test tests::{name} ... ok", f"test {name} ... ok")
                   for row in output.splitlines()):
            raise ValueError(f"missing executed portability case: {name}")


def main():
    host = next(line.split()[1] for line in run("rustc", "-vV").splitlines() if line.startswith("host:"))
    installed = set(run("rustup", "target", "list", "--installed").splitlines())
    missing = set(REQUIRED) - installed
    if missing:
        raise ValueError("install required rust-std targets with rustup target add: " + " ".join(sorted(missing)))
    evidence = {"host": host, "native": [], "cross_checked": [], "emulated": [], "optional_checks_not_run": []}
    for target in (*REQUIRED, *OPTIONAL):
        if target not in installed:
            evidence["optional_checks_not_run"].append(target)
            continue
        args = ["cargo", "check", "--locked", "--target", target]
        run(*args, "--lib", "-p", "skrifheim", "--no-default-features")
        # Type-check the actual annotated test bodies, not only their library.
        run(*args, "--tests", "-p", "skrifheim-assurance")
        run(*args, "-p", "xtask", "--test", "host_contract")
        run(*args, "--lib", "-p", "skrifheim-storage-host",
            reject="no qualified non-Unix storage adapter" if "windows" in target else None)
        if target != host:
            evidence["cross_checked"].append(target)
        print(f"{target}: compile checks passed", flush=True)
    for target in BARE:
        if target in installed:
            run("cargo", "check", "--locked", "--target", target, "-p", "skrifheim", "--lib", "--no-default-features")
            evidence["cross_checked"].append(target)
        else:
            evidence["optional_checks_not_run"].append(target)
    require_tests(run("cargo", "test", "--locked", "--color", "never", "--target", host,
                      "-p", "xtask", "--test", "host_contract"), HOST_PROBES)
    tests = ["cargo", "test", "--locked", "--color", "never", "-p", "skrifheim-assurance", "--lib"]
    require_tests(run(*tests, "--target", host), CONSUMERS)
    evidence["native"].append(host)
    wasi = "wasm32-wasip1"
    if wasi in installed and shutil.which("wasmtime"):
        require_tests(run(*tests, "--target", wasi, env={**os.environ,
                          "CARGO_TARGET_WASM32_WASIP1_RUNNER": "wasmtime"}), CONSUMERS)
        evidence["emulated"].append(wasi)
    else:
        evidence["optional_checks_not_run"].append(wasi)
    arm = "aarch64-unknown-linux-musl"
    linker = Path(run("rustc", "--print", "sysroot").strip()) / "lib/rustlib" / host / "bin/rust-lld"
    if host.endswith("linux-gnu") and arm in installed and shutil.which("qemu-aarch64") and linker.is_file():
        case = "nofollow_opens_a_file_but_not_its_symlink"
        require_tests(run("cargo", "test", "--color", "never", "--locked", "--target", arm, "-p",
                          "skrifheim-storage-host", "--lib", case, env={**os.environ,
                          "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER": str(linker),
                          "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER": "qemu-aarch64"}), (case,))
        evidence["emulated"].append(arm + ": nofollow")
    else:
        evidence["optional_checks_not_run"].append(arm + ": nofollow")
    path = ROOT / "target/release-evidence" / f"v{VERSION}" / "portability.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(evidence, indent=2) + "\n")
    print(json.dumps(evidence))


if __name__ == "__main__":
    main()
