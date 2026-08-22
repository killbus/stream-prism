#!/usr/bin/env python3
"""Create and verify StreamPrism's deterministic, target-qualified release assets."""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import json
import stat
import tarfile
import zipfile
from pathlib import Path

VERSION = "0.2.0"
PRODUCT = "stream-prism"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("tar.gz", "stream-prism"),
    "aarch64-unknown-linux-gnu": ("tar.gz", "stream-prism"),
    "x86_64-apple-darwin": ("tar.gz", "stream-prism"),
    "aarch64-apple-darwin": ("tar.gz", "stream-prism"),
    "x86_64-pc-windows-msvc": ("zip", "stream-prism.exe"),
}
METADATA = ("README.md", "SPECS.md")


def archive_name(target: str, version: str = VERSION) -> str:
    extension, _ = TARGETS[target]
    return f"{PRODUCT}-v{version}-{target}.{extension}"


def expected_names(version: str = VERSION) -> list[str]:
    archives = [archive_name(target, version) for target in TARGETS]
    return sorted(archives + [f"{name}.sha256" for name in archives])


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def payloads(binary: Path, target: str, repository: Path) -> list[tuple[str, bytes, int]]:
    _, binary_name = TARGETS[target]
    result = [(binary_name, binary.read_bytes(), 0o755)]
    for name in METADATA:
        result.append((name, (repository / name).read_bytes(), 0o644))
    return result


def write_tar(path: Path, entries: list[tuple[str, bytes, int]]) -> None:
    with (
        path.open("wb") as raw,
        gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as zipped,
        tarfile.open(fileobj=zipped, mode="w", format=tarfile.PAX_FORMAT) as archive,
    ):
        for name, data, mode in entries:
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = mode
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "root"
            info.mtime = 0
            archive.addfile(info, io.BytesIO(data))


def write_zip(path: Path, entries: list[tuple[str, bytes, int]]) -> None:
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name, data, mode in entries:
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = (stat.S_IFREG | mode) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)


def create(args: argparse.Namespace) -> None:
    target = args.target
    if target not in TARGETS:
        raise SystemExit(f"unsupported release target: {target}")
    binary = Path(args.binary).resolve(strict=True)
    repository = Path(args.repository).resolve(strict=True)
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=True)
    name = archive_name(target, args.version)
    destination = output / name
    entries = payloads(binary, target, repository)
    if name.endswith(".tar.gz"):
        write_tar(destination, entries)
    else:
        write_zip(destination, entries)
    checksum = output / f"{name}.sha256"
    checksum.write_text(f"{sha256(destination)}  {name}\n", encoding="ascii")
    verify_pair(destination, checksum, target, args.version)
    print(json.dumps({"archive": str(destination), "checksum": str(checksum)}, sort_keys=True))


def archive_members(path: Path) -> dict[str, int]:
    if path.name.endswith(".tar.gz"):
        with tarfile.open(path, "r:gz") as archive:
            return {member.name: member.mode for member in archive.getmembers() if member.isfile()}
    with zipfile.ZipFile(path) as archive:
        return {member.filename: (member.external_attr >> 16) & 0o777 for member in archive.infolist()}


def verify_pair(archive: Path, checksum: Path, target: str, version: str = VERSION) -> None:
    expected_archive = archive_name(target, version)
    if archive.name != expected_archive or checksum.name != f"{expected_archive}.sha256":
        raise SystemExit(f"target-qualified asset name mismatch for {target}")
    fields = checksum.read_text(encoding="ascii").strip().split()
    if len(fields) != 2 or fields[1] != archive.name or fields[0] != sha256(archive):
        raise SystemExit(f"checksum verification failed for {archive.name}")
    _, binary_name = TARGETS[target]
    members = archive_members(archive)
    if set(members) != {binary_name, *METADATA}:
        raise SystemExit(f"unexpected archive members for {archive.name}: {sorted(members)}")
    if members[binary_name] & 0o111 == 0:
        raise SystemExit(f"binary is not executable in {archive.name}")


def verify_directory(args: argparse.Namespace) -> None:
    directory = Path(args.directory).resolve(strict=True)
    actual = sorted(path.name for path in directory.iterdir() if path.is_file())
    expected = expected_names(args.version)
    if actual != expected:
        raise SystemExit(f"release asset set mismatch\nexpected={expected}\nactual={actual}")
    for target in TARGETS:
        archive = directory / archive_name(target, args.version)
        checksum = directory / f"{archive.name}.sha256"
        verify_pair(archive, checksum, target, args.version)
    print(json.dumps({"assets": actual, "status": "verified"}, sort_keys=True))


def write_manifest(args: argparse.Namespace) -> None:
    output = Path(args.output)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(expected_names(args.version)) + "\n", encoding="utf-8")


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser()
    commands = root.add_subparsers(dest="command", required=True)
    make = commands.add_parser("create")
    make.add_argument("--binary", required=True)
    make.add_argument("--target", required=True, choices=TARGETS)
    make.add_argument("--version", default=VERSION)
    make.add_argument("--repository", default=".")
    make.add_argument("--output-dir", required=True)
    make.set_defaults(function=create)
    verify = commands.add_parser("verify-directory")
    verify.add_argument("--directory", required=True)
    verify.add_argument("--version", default=VERSION)
    verify.set_defaults(function=verify_directory)
    manifest = commands.add_parser("write-manifest")
    manifest.add_argument("--output", required=True)
    manifest.add_argument("--version", default=VERSION)
    manifest.set_defaults(function=write_manifest)
    return root


if __name__ == "__main__":
    arguments = parser().parse_args()
    arguments.function(arguments)
