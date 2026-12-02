import json
import subprocess
import tempfile
import os
import shutil
import unittest
from pathlib import Path
from unittest.mock import patch

from dependency_baseline import ROOT, VERSION, BASE, PROFILES, snapshot, validate
from release_evidence import completed_steps, public_text, validate_bom


class Evidence(unittest.TestCase):
    def test_source_checkpoints_are_not_registry_releases(self):
        for manifest in ("Cargo.toml", "crates/skrifheim-fuzz/Cargo.toml"):
            metadata = json.loads(subprocess.check_output(
                ["cargo", "metadata", "--locked", "--format-version", "1", "--no-deps",
                 "--manifest-path", manifest], cwd=ROOT))
            for package in metadata["packages"]:
                self.assertEqual(package["publish"], [], package["name"])

    def test_graphs_with_ci_color(self):
        with patch.dict(os.environ, {"CARGO_TERM_COLOR": "always"}):
            for profile in PROFILES:
                self.assertEqual(snapshot(profile), (BASE / (profile + ".tree")).read_text())

    def test_missing_scanner(self):
        with tempfile.TemporaryDirectory() as empty:
            for script in ("validate-engineering-policy.sh", "check_crypto_provider_boundary.sh"):
                proc = subprocess.run(["/bin/sh", ROOT / "scripts" / script], env={"PATH": empty},
                                      capture_output=True, text=True)
                self.assertEqual(proc.returncode, 2)
                self.assertIn("ripgrep (rg) is required", proc.stderr)

    def test_scan_error_is_not_an_empty_match(self):
        with tempfile.TemporaryDirectory() as empty:
            proc = subprocess.run(["sh", "-c",
                '. "$1"; if policy_matches needle missing-file; then exit 3; fi',
                "sh", ROOT / "scripts/policy_scan.sh"], cwd=empty, text=True, capture_output=True)
            self.assertEqual(proc.returncode, 2)
            self.assertIn("policy scan failed", proc.stderr)

    def test_gate_steps(self):
        steps = "workspace portability release-tests policy audit fuzz-policy fuzz-audit campaigns container alpine".split()
        self.assertEqual(completed_steps("candidate", steps), steps)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            completed_steps("release", steps)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            completed_steps("candidate", steps[:-1])

    def test_source_guards(self):
        # Use a private copy: a negative control never changes the real checkout.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("crates", "tools"):
                shutil.copytree(ROOT / name, root / name, ignore=shutil.ignore_patterns(
                    "target", "artifacts", "corpus", "__pycache__", ".cargo-deny-advisory-dbs"))
            for name in ("Cargo.toml", "Cargo.lock"):
                shutil.copyfile(ROOT / name, root / name)
            def guard(name, reason=None):
                result = subprocess.run(["sh", ROOT / "scripts" / name], cwd=root,
                                        text=True, capture_output=True)
                if reason is None:
                    self.assertEqual(result.returncode, 0, result.stderr)
                else:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(reason, result.stderr)
            security = "validate-security-policy.sh"
            crypto = "check_crypto_provider_boundary.sh"
            guard(security)
            guard(crypto)
            # Verify the CLI target itself rejects an unsafe declaration without the grep guard.
            cli = root / "crates/skrifheim/src/main.rs"
            with cli.open("a") as source:
                source.write("\nunsafe fn forbidden_cli_fixture() {}\n")
            result = subprocess.run(["cargo", "check", "--locked", "--color", "never", "--manifest-path",
                                     root / "Cargo.toml", "-p", "skrifheim", "--bin", "skrifheim"],
                                    cwd=ROOT, text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("declaration of an `unsafe` function", result.stderr)
            shutil.copyfile(ROOT / "crates/skrifheim/src/main.rs", cli)
            fixture = root / "crates/skrifheim/src/negative_fixture.rs"
            fixture.write_text("unsafe fn not_admitted() {}\n")
            guard(security, "unsafe code is not allowed")
            fixture.write_text("use sha3::Digest;\n")
            guard(crypto, "must remain inside the admitted provider")
            engineering = "validate-engineering-policy.sh"
            fixture.unlink()
            guard(engineering)
            fixture.write_text("fn encode(x: u64) -> [u8; 8] { x.to_ne_bytes() }\n")
            guard(engineering, "native-endian conversion")
            fixture.write_text('#[cfg(target_arch="x86_64")] fn fast() {}\n')
            guard(engineering, "architecture-specific")

    def test_graph(self):
        validate("default", ["0 skrifheim", "1 subtle"])
        for profile, row, reason in [
                ("default", "1 tokio", "unadmitted"), ("default", "1 skrifheim-crypto-rustcrypto", "boundary"),
                ("entropy", "1 skrifheim-crypto-rustcrypto", "boundary"),
                ("storage-host", "1 skrifheim-assurance", "test tooling")]:
            with self.assertRaisesRegex(ValueError, reason):
                validate(profile, ["0 skrifheim", row])

    def test_bom(self):
        expected = {("skrifheim", VERSION)}
        bom = dict(bomFormat="CycloneDX", specVersion="1.6", components=[dict(name="skrifheim", version=VERSION)])
        validate_bom(bom, expected)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            validate_bom(bom, expected | {("missing", "1")})
        for value in ["file:///tmp/build", "C:\\build", "access_token=test", "https://user:pass@example.org"]:
            with self.assertRaisesRegex(ValueError, "private path or credential"):
                public_text({"nested": [value]})

    def test_readiness(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            def git(*args):
                return subprocess.check_output(["git", "-c", "user.name=fixture", "-c", "user.email=t@example.invalid",
                    "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args], cwd=root, text=True).strip()
            def commit():
                git("add", ".")
                git("commit", "-qm", "test")
            def gate(reason=None):
                proc = subprocess.run([ROOT / "scripts/validate-release-readiness.sh", "v1.2.3"],
                                      cwd=root, text=True, capture_output=True)
                if reason is None:
                    self.assertEqual(proc.returncode, 0, proc.stderr)
                else:
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertIn(reason, proc.stderr)
            git("init", "-q")
            notes = root / "release-notes/RELEASE_NOTES_1.2.3.md"
            notes.parent.mkdir()
            notes.write_text("notes\n")
            gate("missing release notes")
            report = root / "security/pentest/v1.2.3.md"
            report.parent.mkdir(parents=True)
            historical = report.with_name("v1.2.2.md")
            body = "Scope: candidate\nDate: 2026-11-30\n" + "Verification evidence.\n" * 12
            historical.write_text("# skrifheim v1.2.2 Pentest Report\n" + body)
            git("config", "diff.renames", "true")
            commit()
            gate("missing pentest report")
            parent = git("rev-parse", "HEAD")
            valid = (f"# skrifheim v1.2.3 Pentest Report\nStatus: PASS\nReviewed-Commit: {parent}\n"
                     "Tester: tester\n" + body)
            report.write_text(valid.replace("v1.2.3", "v1.2.2"))
            commit()
            gate("version mismatch")
            report.write_text(valid)
            gate("clean worktree")
            git("commit", "-qam", "fix", "--amend")
            gate()
            (root / "PENTEST.md").touch()
            gate("temporary scratch")
            (root / "PENTEST.md").unlink()
            # A later report-only refresh is also allowed.
            report.write_text(valid.replace(parent, git("rev-parse", "HEAD")))
            commit()
            gate()
            git("-c", "tag.gpgSign=false", "tag", "v1.2.3")
            gate("tag already exists")

            # Independent candidate on the original reviewed parent: the
            # historical report must survive even when Git infers a rename.
            git("switch", "-qc", "history-preservation", parent)
            git("tag", "-d", "v1.2.3")
            historical.rename(report)
            report.write_text(valid)
            commit()
            for rename_setting in ("true", "false"):
                with self.subTest(diff_renames=rename_setting):
                    git("config", "diff.renames", rename_setting)
                    gate("may only add or modify")


if __name__ == "__main__":
    unittest.main()
