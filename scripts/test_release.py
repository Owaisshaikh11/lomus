#!/usr/bin/env python3
"""Unit tests for scripts/release.py."""

from __future__ import annotations

import hashlib
import json
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("release.py")

SAMPLE_CARGO_TOML = """\
[workspace]
resolver = "2"
members = [
    "crates/lomus-core",
    "crates/lomus-server",
    "crates/lomus-cli",
]

[workspace.package]
version = "0.1.0"
edition = "2024"
license = "MIT"
"""

SAMPLE_CHANGELOG = """\
# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### Added
- Pending unreleased item.

## [0.1.0] - 2026-12-23

### Added
- Initial `lomus` CLI release.

### Fixed
- Handled edge case on sync retry.

## [0.0.9] - 2026-12-01

### Added
- Earlier release.
"""


def run_cli(*args: str, stdin_text: str | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT), *args],
        input=stdin_text,
        text=True,
        capture_output=True,
        check=False,
    )


class ValidateCommandTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.cargo_toml = self.dir / "Cargo.toml"
        self.changelog = self.dir / "CHANGELOG.md"
        self.notes_out = self.dir / "release-notes.md"
        self.cargo_toml.write_text(SAMPLE_CARGO_TOML, encoding="utf-8")
        self.changelog.write_text(SAMPLE_CHANGELOG, encoding="utf-8")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_valid_tag_extracts_exact_changelog_section(self) -> None:
        res = run_cli(
            "validate",
            "--tag",
            "v0.1.0",
            "--cargo-toml",
            str(self.cargo_toml),
            "--changelog",
            str(self.changelog),
            "--notes-out",
            str(self.notes_out),
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)
        self.assertEqual(
            self.notes_out.read_text(encoding="utf-8"),
            "### Added\n- Initial `lomus` CLI release.\n\n### Fixed\n- Handled edge case on sync retry.\n",
        )
        self.assertIn("version=0.1.0", res.stdout)

    def test_supports_heading_without_date_suffix(self) -> None:
        self.changelog.write_text(
            "## [0.1.0]\n\n### Added\n- First release.\n\n## [0.0.9]\n- Old.\n",
            encoding="utf-8",
        )
        res = run_cli(
            "validate",
            "--tag",
            "v0.1.0",
            "--cargo-toml",
            str(self.cargo_toml),
            "--changelog",
            str(self.changelog),
            "--notes-out",
            str(self.notes_out),
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)
        self.assertEqual(
            self.notes_out.read_text(encoding="utf-8"),
            "### Added\n- First release.\n",
        )

    def test_rejects_invalid_or_prerelease_tags(self) -> None:
        bad_tags = [
            "0.1.0",
            "android-v0.1.0",
            "v0.1.0-alpha.1",
            "v0.1.0-beta.1",
            "v0.1.0-rc.1",
            "v0.1.0+build.1",
            "v0.1",
            "v01.2.3",
            "v0.01.0",
            "v0.1.00",
        ]
        for tag in bad_tags:
            with self.subTest(tag=tag):
                res = run_cli(
                    "validate",
                    "--tag",
                    tag,
                    "--cargo-toml",
                    str(self.cargo_toml),
                    "--changelog",
                    str(self.changelog),
                    "--notes-out",
                    str(self.notes_out),
                )
                self.assertNotEqual(res.returncode, 0, msg=f"expected failure for {tag}")

    def test_rejects_cargo_version_mismatch(self) -> None:
        res = run_cli(
            "validate",
            "--tag",
            "v0.2.0",
            "--cargo-toml",
            str(self.cargo_toml),
            "--changelog",
            str(self.changelog),
            "--notes-out",
            str(self.notes_out),
        )
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("0.1.0", res.stderr)
        self.assertIn("0.2.0", res.stderr)

    def test_ignores_other_table_version_keys_in_cargo_toml(self) -> None:
        self.cargo_toml.write_text(
            '[package]\nversion = "9.9.9"\n\n[workspace.package]\nversion = "0.1.0"\n',
            encoding="utf-8",
        )
        res = run_cli(
            "validate",
            "--tag",
            "v0.1.0",
            "--cargo-toml",
            str(self.cargo_toml),
            "--changelog",
            str(self.changelog),
            "--notes-out",
            str(self.notes_out),
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)

    def test_rejects_missing_empty_comment_only_or_duplicate_changelog_section(self) -> None:
        cases = {
            "missing": "## [Unreleased]\n- Nothing yet.\n",
            "prefix_collision": "## [0.1.00] - 2026-12-23\n- Wrong version.\n",
            "empty": "## [0.1.0] - 2026-12-23\n\n\n## [0.0.9] - 2026-12-01\n- Old.\n",
            "comment_only": "## [0.1.0] - 2026-12-23\n<!-- placeholder -->\n",
            "duplicate": (
                "## [0.1.0] - 2026-12-23\n- First.\n\n"
                "## [0.1.0] - 2026-12-23\n- Second.\n"
            ),
        }
        for name, content in cases.items():
            with self.subTest(case=name):
                self.changelog.write_text(content, encoding="utf-8")
                res = run_cli(
                    "validate",
                    "--tag",
                    "v0.1.0",
                    "--cargo-toml",
                    str(self.cargo_toml),
                    "--changelog",
                    str(self.changelog),
                    "--notes-out",
                    str(self.notes_out),
                )
                self.assertNotEqual(res.returncode, 0, msg=f"expected failure for {name}")


class PackageCommandTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_packages_linux_tar_gz_with_binary_at_root(self) -> None:
        binary = self.dir / "lomus"
        binary.write_bytes(b"fake-linux-elf")
        binary.chmod(0o755)
        out_dir = self.dir / "dist"

        res = run_cli(
            "package",
            "--target",
            "x86_64-unknown-linux-musl",
            "--version",
            "0.1.0",
            "--binary",
            str(binary),
            "--out-dir",
            str(out_dir),
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)
        archive = out_dir / "lomus-v0.1.0-x86_64-unknown-linux-musl.tar.gz"
        self.assertTrue(archive.is_file())
        with tarfile.open(archive, "r:gz") as tf:
            names = tf.getnames()
            self.assertEqual(names, ["lomus"])
            member = tf.getmember("lomus")
            self.assertEqual(member.mode & 0o777, 0o755)
            extracted = tf.extractfile(member)
            assert extracted is not None
            self.assertEqual(extracted.read(), b"fake-linux-elf")

    def test_packages_windows_zip_with_binary_at_root(self) -> None:
        binary = self.dir / "lomus.exe"
        binary.write_bytes(b"fake-windows-pe")
        out_dir = self.dir / "dist"

        res = run_cli(
            "package",
            "--target",
            "x86_64-pc-windows-msvc",
            "--version",
            "0.1.0",
            "--binary",
            str(binary),
            "--out-dir",
            str(out_dir),
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)
        archive = out_dir / "lomus-v0.1.0-x86_64-pc-windows-msvc.zip"
        self.assertTrue(archive.is_file())
        with zipfile.ZipFile(archive, "r") as zf:
            self.assertEqual(zf.namelist(), ["lomus.exe"])
            self.assertEqual(zf.read("lomus.exe"), b"fake-windows-pe")


class ManifestAndVerifyTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.dist = self.dir / "dist"
        self.dist.mkdir()
        self.linux_bytes = b"linux-archive-bytes"
        self.win_bytes = b"windows-archive-bytes"
        self.linux_name = "lomus-v0.1.0-x86_64-unknown-linux-musl.tar.gz"
        self.win_name = "lomus-v0.1.0-x86_64-pc-windows-msvc.zip"
        (self.dist / self.linux_name).write_bytes(self.linux_bytes)
        (self.dist / self.win_name).write_bytes(self.win_bytes)
        self.sums_out = self.dist / "SHA256SUMS.txt"
        self.manifest_out = self.dist / "release-manifest.json"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_generates_checksums_and_manifest_matching_contract(self) -> None:
        res = run_cli(
            "manifest",
            "--tag",
            "v0.1.0",
            "--repo",
            "Owaisshaikh11/lomus",
            "--dist-dir",
            str(self.dist),
            "--published-at",
            "2026-12-23T12:34:56Z",
            "--sums-out",
            str(self.sums_out),
            "--manifest-out",
            str(self.manifest_out),
        )
        self.assertEqual(res.returncode, 0, msg=res.stderr)

        linux_sha = hashlib.sha256(self.linux_bytes).hexdigest()
        win_sha = hashlib.sha256(self.win_bytes).hexdigest()

        self.assertEqual(
            self.sums_out.read_text(encoding="utf-8"),
            f"{linux_sha}  {self.linux_name}\n{win_sha}  {self.win_name}\n",
        )
        manifest = json.loads(self.manifest_out.read_text(encoding="utf-8"))
        self.assertEqual(
            manifest,
            {
                "version": "0.1.0",
                "tag": "v0.1.0",
                "published_at": "2026-12-23T12:34:56Z",
                "notes_url": "https://github.com/Owaisshaikh11/lomus/releases/tag/v0.1.0",
                "assets": {
                    "x86_64-unknown-linux-musl": {
                        "filename": self.linux_name,
                        "sha256": linux_sha,
                    },
                    "x86_64-pc-windows-msvc": {
                        "filename": self.win_name,
                        "sha256": win_sha,
                    },
                },
            },
        )
        self.assertNotIn("android", manifest)

    def test_manifest_rejects_missing_or_extra_archives(self) -> None:
        extra = self.dist / "unexpected.tar.gz"
        extra.write_bytes(b"oops")
        res = run_cli(
            "manifest",
            "--tag",
            "v0.1.0",
            "--repo",
            "Owaisshaikh11/lomus",
            "--dist-dir",
            str(self.dist),
            "--published-at",
            "2026-12-23T12:34:56Z",
            "--sums-out",
            str(self.sums_out),
            "--manifest-out",
            str(self.manifest_out),
        )
        self.assertNotEqual(res.returncode, 0)
        extra.unlink()

        (self.dist / self.win_name).unlink()
        res = run_cli(
            "manifest",
            "--tag",
            "v0.1.0",
            "--repo",
            "Owaisshaikh11/lomus",
            "--dist-dir",
            str(self.dist),
            "--published-at",
            "2026-12-23T12:34:56Z",
            "--sums-out",
            str(self.sums_out),
            "--manifest-out",
            str(self.manifest_out),
        )
        self.assertNotEqual(res.returncode, 0)

    def test_manifest_rejects_non_utc_timestamp(self) -> None:
        res = run_cli(
            "manifest",
            "--tag",
            "v0.1.0",
            "--repo",
            "Owaisshaikh11/lomus",
            "--dist-dir",
            str(self.dist),
            "--published-at",
            "2026-12-23 12:34:56",
            "--sums-out",
            str(self.sums_out),
            "--manifest-out",
            str(self.manifest_out),
        )
        self.assertNotEqual(res.returncode, 0)

    def test_verify_assets_accepts_exact_set_and_rejects_mismatch(self) -> None:
        good = json.dumps(
            {
                "assets": [
                    {"name": self.linux_name},
                    {"name": self.win_name},
                    {"name": "SHA256SUMS.txt"},
                    {"name": "release-manifest.json"},
                    {"name": "install.sh"},
                    {"name": "install.ps1"},
                ]
            }
        )
        res = run_cli("verify-assets", "--tag", "v0.1.0", "--assets-json", good)
        self.assertEqual(res.returncode, 0, msg=res.stderr)

        missing_installer = json.dumps(
            {
                "assets": [
                    {"name": self.linux_name},
                    {"name": self.win_name},
                    {"name": "SHA256SUMS.txt"},
                    {"name": "release-manifest.json"},
                    {"name": "install.sh"},
                ]
            }
        )
        res = run_cli("verify-assets", "--tag", "v0.1.0", "--assets-json", missing_installer)
        self.assertNotEqual(res.returncode, 0)

        missing = json.dumps({"assets": [{"name": self.linux_name}]})
        res = run_cli("verify-assets", "--tag", "v0.1.0", "--assets-json", missing)
        self.assertNotEqual(res.returncode, 0)

        extra = json.dumps(
            {
                "assets": [
                    {"name": self.linux_name},
                    {"name": self.win_name},
                    {"name": "SHA256SUMS.txt"},
                    {"name": "release-manifest.json"},
                    {"name": "install.sh"},
                    {"name": "install.ps1"},
                    {"name": "rogue.bin"},
                ]
            }
        )
        res = run_cli("verify-assets", "--tag", "v0.1.0", "--assets-json", extra)
        self.assertNotEqual(res.returncode, 0)

    def test_manifest_rejects_stray_output_named_files_when_outputs_elsewhere(self) -> None:
        stray_sums = self.dist / "SHA256SUMS.txt"
        stray_sums.write_text("rogue\n", encoding="utf-8")
        res = run_cli(
            "manifest",
            "--tag",
            "v0.1.0",
            "--repo",
            "Owaisshaikh11/lomus",
            "--dist-dir",
            str(self.dist),
            "--published-at",
            "2026-12-23T12:34:56Z",
            "--sums-out",
            str(self.dir / "out" / "SHA256SUMS.txt"),
            "--manifest-out",
            str(self.dir / "out" / "release-manifest.json"),
        )
        self.assertNotEqual(res.returncode, 0)
        self.assertIn("ERROR:", res.stderr)
        self.assertIn("SHA256SUMS.txt", res.stderr)

    def test_verify_assets_reads_stdin_and_reports_invalid_json_cleanly(self) -> None:
        good = json.dumps(
            {
                "assets": [
                    {"name": self.linux_name},
                    {"name": self.win_name},
                    {"name": "SHA256SUMS.txt"},
                    {"name": "release-manifest.json"},
                    {"name": "install.sh"},
                    {"name": "install.ps1"},
                ]
            }
        )
        res = run_cli("verify-assets", "--tag", "v0.1.0", "--assets-json", "-", stdin_text=good)
        self.assertEqual(res.returncode, 0, msg=res.stderr)

        for bad in ["{not-json", "[]", json.dumps({"assets": "nope"}), json.dumps({"assets": [{}]})]:
            with self.subTest(bad=bad):
                res = run_cli(
                    "verify-assets", "--tag", "v0.1.0", "--assets-json", "-", stdin_text=bad
                )
                self.assertEqual(res.returncode, 1)
                self.assertIn("ERROR: invalid assets JSON", res.stderr)


if __name__ == "__main__":
    unittest.main()
