"""Generate local evidence only from known commands and reviewed, bounded fields."""
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

from dependency_baseline import ROOT, VERSION


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def public_text(value):
    # Inspect decoded strings, including JSON escapes. This is a tripwire,
    # not a guarantee of detecting every possible credential.
    if isinstance(value, dict):
        for key, item in value.items():
            public_text(key)
            public_text(item)
    elif isinstance(value, list):
        for item in value:
            public_text(item)
    elif isinstance(value, str) and re.search(
        r"(?:file://|(?:^|[\s(=])/(?!/)|\b[A-Za-z]:[\\/]|/home/|/Users/|"
        r"-----BEGIN [^-]*PRIVATE KEY|github_pat_|gh[pousr]_[A-Za-z0-9]{20,}|"
        r"AKIA[A-Z0-9]{16}|https?://[^/\s]+@|(?:password|access_token|api_key)\s*[:=]\s*\S+)",
        value, re.I,
    ):
        raise ValueError("private path or credential marker in release evidence")


def validate_bom(bom, expected):
    public_text(bom)
    if bom.get("bomFormat") != "CycloneDX" or bom.get("specVersion") != "1.6":
        raise ValueError("wrong SBOM format")
    packages = {(c["name"], c["version"]) for c in bom["components"]}
    if not expected or not expected <= packages or ("skrifheim", VERSION) not in packages:
        raise ValueError("incomplete SBOM package inventory")


def generate_bom():
    raw = output("cargo", "sbom", "--output-format", "cyclone_dx_json_1_6")
    expected = set()
    tree = output("cargo", "tree", "--color", "never", "--locked", "--target", "all", "--all-features", "-p",
                  "skrifheim", "-e", "normal", "--prefix", "none", "-f", "{p}")
    for row in tree.splitlines():
        name, version, *_ = row.split()
        expected.add((name, version.removeprefix("v")))
    validate_bom(json.loads(raw), expected)
    return raw + "\n"


def completed_steps(mode, results):
    expected = "workspace portability release-tests policy audit fuzz-policy fuzz-audit campaigns container alpine".split()
    if mode == "release":
        expected.append("readiness")
    if results != expected:
        raise ValueError("incomplete or unexpected gate steps")
    return results


def main(mode, results):
    if mode not in ("candidate", "release"):
        raise ValueError("unknown evidence mode")
    directory = ROOT / "target/release-evidence" / f"v{VERSION}" / mode
    directory.mkdir(parents=True, exist_ok=True)
    bom = directory / "sbom.cdx.json"
    bom.write_text(generate_bom())
    report = ROOT / f"security/pentest/v{VERSION}.md"
    notes = ROOT / f"release-notes/RELEASE_NOTES_{VERSION}.md"
    public_text(notes.read_text())
    if mode == "release":
        public_text(report.read_text())
    images = []
    for path in ["Containerfile", "containers/Containerfile.alpine"]:
        for line in (ROOT / path).read_text().splitlines():
            if line.startswith("FROM "):
                image = line.split()[1]
                if not re.fullmatch(r"[a-z0-9./_-]+@sha256:[a-f0-9]{64}", image):
                    raise ValueError("unpinned container image")
                images.append(image)
    receipt = {
        "gate_steps_passed": completed_steps(mode, Path(results).read_text().splitlines()),
        "version": VERSION, "mode": mode, "head": output("git", "rev-parse", "HEAD"),
        "dirty_worktree": bool(output("git", "status", "--porcelain")),
        "rust": output("rustc", "-vV"), "cargo": output("cargo", "-V"),
        "tools": [output("cargo", name, "--version") for name in ("deny", "audit", "fuzz", "sbom")],
        "locks": {name: digest(ROOT / name) for name in ["Cargo.lock", "crates/skrifheim-fuzz/Cargo.lock"]},
        "images": images, "sbom_sha256": digest(bom), "notes_sha256": digest(notes),
        "portability_sha256": digest(directory.parent / "portability.json"),
        "pentest_sha256": digest(report) if mode == "release" else None,
        "github": "not attested locally; confirm Actions for the final commit",
    }
    public_text(receipt)
    (directory / "provenance.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"v{VERSION} {mode}: validated SBOM and wrote local provenance")


if __name__ == "__main__":
    main(*sys.argv[1:])
