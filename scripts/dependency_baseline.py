"""Compare all-target normal/build edges and enabled features with reviewed snapshots."""
import argparse
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
BASE = ROOT / "security/dependencies" / f"v{VERSION}"
PROFILES = {
    "default": [], "crypto": ["--features", "rustcrypto-provider"],
    "entropy": ["--features", "os-entropy"], "all": ["--all-features"],
    "storage-host": [],
}
CORE = {"skrifheim", *("skrifheim-" + name for name in
        ("anchor", "core", "audit", "crypto", "fact", "world", "query", "policy", "storage"))}
PORTABLE = {"subtle", "sanitization", "blake3", "arrayvec", "cfg-if", "constant_time_eq",
            "cpufeatures", "libc", "cc", "rustversion", "find-msvc-tools", "shlex"}


def validate(profile, rows):
    packages = {line.split()[1] for line in rows}
    optional = {"skrifheim-crypto-rustcrypto": profile in ("all", "crypto"),
                "skrifheim-entropy-host": profile in ("all", "entropy")}
    if profile != "storage-host":
        for package, required in optional.items():
            if (package in packages) != required:
                raise ValueError(f"{profile}: wrong boundary for {package}")
    if profile == "default" and packages - CORE - PORTABLE:
        raise ValueError("unadmitted default core dependency")
    if packages & {"skrifheim-assurance", "skrifheim-fuzz", "libfuzzer-sys"}:
        raise ValueError("test tooling in production")


def snapshot(profile):
    package = "skrifheim-storage-host" if profile == "storage-host" else "skrifheim"
    args = ["cargo", "tree", "--color", "never", "--locked", "--target", "all", "-e", "normal,build",
            "-p", package, "--prefix", "depth", "-f", "{p}|{f}", *PROFILES[profile]]
    out = subprocess.check_output(args, cwd=ROOT, text=True)
    rows = []
    for line in out.splitlines():
        # Only strip the exact workspace crate path; reject other paths/sources.
        match = re.fullmatch(r"(\d+)([\w-]+) v([\w.+-]+)(?: \(([^)]+)\))?\|([\w,.-]*)( \(\*\))?", line)
        if not match:
            raise ValueError("unexpected cargo tree record")
        depth, name, version, path, features, repeated = match.groups()
        if path and path != "proc-macro" and Path(path) != ROOT / "crates" / name:
            raise ValueError("unexpected dependency source")
        rows.append(f"{depth} {name} {version} [{features}]" +
                    (" (proc-macro)" if path == "proc-macro" else "") + (" (*)" if repeated else ""))
    if not rows or rows[0].split()[:2] != ["0", package]:
        raise ValueError("missing graph root")
    validate(profile, rows)
    return "\n".join(rows) + "\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--record", action="store_true", help="explicitly refresh for admission review")
    args = parser.parse_args()
    for profile in PROFILES:
        tree = snapshot(profile)
        path = BASE / (profile + ".tree")
        if args.record:
            BASE.mkdir(parents=True, exist_ok=True)
            path.write_text(tree)
        elif path.read_text() != tree:
            raise ValueError(f"{profile} dependency graph changed: admission review required")


if __name__ == "__main__":
    main()
