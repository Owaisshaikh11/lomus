#!/usr/bin/env python3
"""Release pipeline helpers for Lomus (used by .github/workflows/release.yml)."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tarfile
import tomllib
import zipfile
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

STABLE_TAG_RE = re.compile(r"^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
HTML_COMMENT_RE = re.compile(r"<!--.*?-->", re.DOTALL)
SECTION_HEADING_RE = re.compile(r"^## \[([^\]]+)\](?:\s*-\s*\S.*)?\s*$")
UTC_TIMESTAMP_RE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")


@dataclass(frozen=True)
class TargetSpec:
    target: str
    bin_name: str
    archive_ext: str

    def archive_name(self, version: str) -> str:
        return f"lomus-v{version}-{self.target}.{self.archive_ext}"


TARGETS: dict[str, TargetSpec] = {
    "x86_64-unknown-linux-musl": TargetSpec(
        target="x86_64-unknown-linux-musl",
        bin_name="lomus",
        archive_ext="tar.gz",
    ),
    "x86_64-pc-windows-msvc": TargetSpec(
        target="x86_64-pc-windows-msvc",
        bin_name="lomus.exe",
        archive_ext="zip",
    ),
}

CHECKSUMS_FILENAME = "SHA256SUMS.txt"
MANIFEST_FILENAME = "release-manifest.json"
INSTALLER_FILENAMES = ("install.sh", "install.ps1")


class ReleaseError(ValueError):
    """Raised when a release invariant is violated."""


def parse_stable_tag(tag: str) -> str:
    """Validate unified stable SemVer tag (`vX.Y.Z`) and return `X.Y.Z`."""
    match = STABLE_TAG_RE.fullmatch(tag)
    if not match:
        raise ReleaseError(
            f"invalid release tag {tag!r}: expected stable SemVer vX.Y.Z "
            "(no prerelease suffixes, build metadata, leading zeros, or android-v* prefix)"
        )
    return tag[1:]


def read_workspace_version(cargo_toml: Path) -> str:
    """Read `[workspace.package].version` from the workspace Cargo.toml."""
    with cargo_toml.open("rb") as fh:
        data = tomllib.load(fh)
    try:
        version = data["workspace"]["package"]["version"]
    except KeyError as exc:
        raise ReleaseError(f"missing [workspace.package].version in {cargo_toml}") from exc
    if not isinstance(version, str) or not version:
        raise ReleaseError(f"invalid [workspace.package].version in {cargo_toml}: {version!r}")
    return version


def extract_changelog_section(changelog_text: str, version: str) -> str:
    """Extract the exact `## [X.Y.Z]` section body from CHANGELOG.md."""
    lines = changelog_text.splitlines()
    matches: list[tuple[int, int]] = []
    current_start: int | None = None

    for idx, line in enumerate(lines):
        heading = SECTION_HEADING_RE.match(line)
        if not heading:
            continue
        if current_start is not None:
            matches.append((current_start, idx))
            current_start = None
        if heading.group(1) == version:
            current_start = idx + 1

    if current_start is not None:
        matches.append((current_start, len(lines)))

    if not matches:
        raise ReleaseError(f"CHANGELOG.md is missing section '## [{version}]'")
    if len(matches) > 1:
        raise ReleaseError(f"CHANGELOG.md contains duplicate '## [{version}]' sections")

    start, end = matches[0]
    body = "\n".join(lines[start:end]).strip()
    meaningful = HTML_COMMENT_RE.sub("", body).strip()
    if not meaningful:
        raise ReleaseError(f"CHANGELOG.md section '## [{version}]' is empty")
    return body + "\n"


def validate_published_at(value: str) -> str:
    if not UTC_TIMESTAMP_RE.fullmatch(value):
        raise ReleaseError(
            f"invalid --published-at timestamp {value!r}: expected YYYY-MM-DDTHH:MM:SSZ"
        )
    try:
        datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)
    except ValueError as exc:
        raise ReleaseError(f"invalid calendar timestamp {value!r}: {exc}") from exc
    return value


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def cmd_validate(args: argparse.Namespace) -> None:
    version = parse_stable_tag(args.tag)
    workspace_version = read_workspace_version(args.cargo_toml)
    if version != workspace_version:
        raise ReleaseError(
            f"tag version {version} does not match Cargo.toml [workspace.package].version "
            f"{workspace_version}"
        )
    changelog_text = args.changelog.read_text(encoding="utf-8")
    notes = extract_changelog_section(changelog_text, version)
    args.notes_out.parent.mkdir(parents=True, exist_ok=True)
    args.notes_out.write_text(notes, encoding="utf-8")
    print(f"version={version}")
    print(f"tag={args.tag}")


def cmd_package(args: argparse.Namespace) -> None:
    version = parse_stable_tag(f"v{args.version}")
    spec = TARGETS.get(args.target)
    if spec is None:
        raise ReleaseError(f"unsupported target {args.target!r}")
    if not args.binary.is_file():
        raise ReleaseError(f"missing binary: {args.binary}")

    args.out_dir.mkdir(parents=True, exist_ok=True)
    archive_path = args.out_dir / spec.archive_name(version)

    if spec.archive_ext == "tar.gz":
        with tarfile.open(archive_path, "w:gz") as tf:
            info = tf.gettarinfo(str(args.binary), arcname=spec.bin_name)
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            info.mode = 0o755
            with args.binary.open("rb") as fh:
                tf.addfile(info, fh)
    elif spec.archive_ext == "zip":
        with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            info = zipfile.ZipInfo(spec.bin_name)
            info.compress_type = zipfile.ZIP_DEFLATED
            zf.writestr(info, args.binary.read_bytes())
    else:
        raise ReleaseError(f"unsupported archive extension: {spec.archive_ext}")

    print(f"archive={archive_path.name}")


def cmd_manifest(args: argparse.Namespace) -> None:
    version = parse_stable_tag(args.tag)
    published_at = validate_published_at(args.published_at)

    expected_archives = {spec.archive_name(version): spec for spec in TARGETS.values()}
    dist_dir_resolved = args.dist_dir.resolve()
    dist_files = {p.name for p in args.dist_dir.iterdir() if p.is_file()}
    # Ignore outputs only when written directly into the same dist directory.
    if args.sums_out.parent.resolve() == dist_dir_resolved:
        dist_files.discard(args.sums_out.name)
    if args.manifest_out.parent.resolve() == dist_dir_resolved:
        dist_files.discard(args.manifest_out.name)

    missing = sorted(set(expected_archives) - dist_files)
    extra = sorted(dist_files - set(expected_archives))
    if missing or extra:
        raise ReleaseError(
            f"dist directory mismatch (missing={missing}, extra={extra})"
        )

    sums_lines: list[str] = []
    assets: dict[str, dict[str, str]] = {}
    for spec in TARGETS.values():
        filename = spec.archive_name(version)
        digest = sha256_file(args.dist_dir / filename)
        sums_lines.append(f"{digest}  {filename}")
        assets[spec.target] = {
            "filename": filename,
            "sha256": digest,
        }

    # Optional "android" block is intentionally omitted until #50 / #78 ships.
    manifest = {
        "version": version,
        "tag": args.tag,
        "published_at": published_at,
        "notes_url": f"https://github.com/{args.repo}/releases/tag/{args.tag}",
        "assets": assets,
    }

    args.sums_out.parent.mkdir(parents=True, exist_ok=True)
    args.sums_out.write_text("\n".join(sums_lines) + "\n", encoding="utf-8")
    args.manifest_out.parent.mkdir(parents=True, exist_ok=True)
    args.manifest_out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


def cmd_verify_assets(args: argparse.Namespace) -> None:
    version = parse_stable_tag(args.tag)
    expected = {spec.archive_name(version) for spec in TARGETS.values()}
    expected.add(CHECKSUMS_FILENAME)
    expected.add(MANIFEST_FILENAME)
    expected.update(INSTALLER_FILENAMES)

    raw_json = sys.stdin.read() if args.assets_json == "-" else args.assets_json
    try:
        payload = json.loads(raw_json)
    except json.JSONDecodeError as exc:
        raise ReleaseError(f"invalid assets JSON: {exc}") from exc
    if not isinstance(payload, dict):
        raise ReleaseError("invalid assets JSON: expected top-level object")
    assets = payload.get("assets", [])
    if not isinstance(assets, list):
        raise ReleaseError("invalid assets JSON: expected 'assets' list")

    actual_list: list[str] = []
    for asset in assets:
        if not isinstance(asset, dict) or not isinstance(asset.get("name"), str):
            raise ReleaseError("invalid assets JSON: each asset must have a string 'name'")
        actual_list.append(asset["name"])
    actual = set(actual_list)
    if len(actual) != len(actual_list):
        raise ReleaseError(f"duplicate asset names reported: {actual_list}")

    missing = sorted(expected - actual)
    extra = sorted(actual - expected)
    if missing or extra:
        raise ReleaseError(
            f"draft release asset mismatch (missing={missing}, extra={extra})"
        )


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Lomus release pipeline helpers.")
    sub = parser.add_subparsers(dest="command", required=True)

    p_validate = sub.add_parser("validate", help="Validate tag, Cargo.toml, and CHANGELOG.md.")
    p_validate.add_argument("--tag", required=True)
    p_validate.add_argument("--cargo-toml", type=Path, required=True)
    p_validate.add_argument("--changelog", type=Path, required=True)
    p_validate.add_argument("--notes-out", type=Path, required=True)
    p_validate.set_defaults(func=cmd_validate)

    p_package = sub.add_parser("package", help="Package a release binary at archive root.")
    p_package.add_argument("--target", required=True)
    p_package.add_argument("--version", required=True)
    p_package.add_argument("--binary", type=Path, required=True)
    p_package.add_argument("--out-dir", type=Path, required=True)
    p_package.set_defaults(func=cmd_package)

    p_manifest = sub.add_parser(
        "manifest", help="Generate SHA256SUMS.txt and release-manifest.json."
    )
    p_manifest.add_argument("--tag", required=True)
    p_manifest.add_argument("--repo", required=True)
    p_manifest.add_argument("--dist-dir", type=Path, required=True)
    p_manifest.add_argument("--published-at", required=True)
    p_manifest.add_argument("--sums-out", type=Path, required=True)
    p_manifest.add_argument("--manifest-out", type=Path, required=True)
    p_manifest.set_defaults(func=cmd_manifest)

    p_verify = sub.add_parser(
        "verify-assets", help="Verify draft GitHub Release contains the exact expected assets."
    )
    p_verify.add_argument("--tag", required=True)
    p_verify.add_argument("--assets-json", required=True)
    p_verify.set_defaults(func=cmd_verify_assets)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.func(args)
    except ReleaseError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
