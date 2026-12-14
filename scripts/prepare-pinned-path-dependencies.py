#!/usr/bin/env python3
"""Prepare the Cargo sibling checkout at the exact revision recorded in TSV."""

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib


PIN_FILE = Path(".infra/ci/pinned-fs-core.tsv")
EXPECTED_DEPENDENCIES = {
    "../rs-fs": ("qubit-fs", "0.4.0"),
    "../rs-atomic": ("qubit-atomic", "0.19.0"),
}


def run_git(path: Path, *arguments: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(path), *arguments],
        check=True,
        capture_output=True,
        text=True,
    )
    return result.stdout.strip()


def canonical_url(url: str) -> str:
    if url.startswith("git@") and ":" in url:
        host, path = url[4:].split(":", 1)
        url = f"{host}/{path}"
    elif url.startswith(("https://", "http://", "ssh://")):
        url = url.split("://", 1)[1]
        if url.startswith("git@"):
            url = url[4:]
    url = url.rstrip("/")
    return url[:-4] if url.endswith(".git") else url


def read_pins(root: Path) -> list[tuple[str, Path, str, str, str, str]]:
    entries = {}
    for line in (root / PIN_FILE).read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != 3:
            raise ValueError(f"invalid local path dependency entry: {line!r}")
        relative, url, revision = fields
        if relative not in EXPECTED_DEPENDENCIES:
            raise ValueError(f"unexpected local dependency path {relative!r}")
        if relative in entries:
            raise ValueError(f"duplicate local dependency path {relative!r}")
        if not url or re.fullmatch(r"[0-9a-f]{40}", revision) is None:
            raise ValueError("local path dependency must have a repository URL and full lowercase Git SHA")
        entries[relative] = (url, revision)
    missing = EXPECTED_DEPENDENCIES.keys() - entries.keys()
    if missing:
        raise ValueError(f"missing pinned local path dependencies: {', '.join(sorted(missing))}")
    pins = []
    for relative, (package, version) in EXPECTED_DEPENDENCIES.items():
        url, revision = entries[relative]
        target = root / relative
        if target.is_symlink():
            raise ValueError(f"refusing dependency path symlink: {target}")
        pins.append((relative, target.resolve(), url, revision, package, version))
    return pins


def validate_checkout(target: Path, url: str, revision: str, package_name: str, version: str) -> None:
    if target.is_symlink() or not target.is_dir() or not (
        (target / ".git").is_dir() or (target / ".git").is_file()
    ):
        raise ValueError(f"dependency path is not a Git checkout root: {target}")
    git_root = Path(run_git(target, "rev-parse", "--show-toplevel")).resolve()
    if git_root != target.resolve():
        raise ValueError(f"dependency path is not the Git checkout root: {target}")
    actual_url = run_git(target, "remote", "get-url", "origin")
    if canonical_url(actual_url) != canonical_url(url):
        raise ValueError(f"dependency origin mismatch: actual {actual_url}; expected {url}")
    actual_revision = run_git(target, "rev-parse", "HEAD")
    if actual_revision != revision:
        raise ValueError(f"dependency SHA mismatch: actual {actual_revision}; expected {revision}")
    if run_git(target, "status", "--porcelain", "--untracked-files=all"):
        raise ValueError(f"dependency checkout is dirty: {target}")
    manifest = target / "Cargo.toml"
    package = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]
    if package.get("name") != package_name or package.get("version") != version:
        raise ValueError(
            f"dependency package mismatch: expected {package_name} {version}; "
            f"got {package.get('name')} {package.get('version')}"
        )


def prepare_dependency(target: Path, url: str, revision: str, package: str, version: str) -> Path:
    if os.path.lexists(target):
        validate_checkout(target, url, revision, package, version)
        return target

    target.parent.mkdir(parents=True, exist_ok=True)
    lock = target.parent / f".{target.name}.prepare.lock"
    try:
        descriptor = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError as error:
        raise ValueError(f"another process is preparing dependency path: {target}") from error

    staging = None
    try:
        os.close(descriptor)
        descriptor = -1
        staging = Path(tempfile.mkdtemp(prefix=f".{target.name}.prepare.", dir=target.parent))
        checkout = staging / "checkout"
        if os.path.lexists(target):
            raise ValueError(f"dependency path appeared during preparation; preserving it: {target}")
        subprocess.run(["git", "init", str(checkout)], check=True, capture_output=True, text=True)
        run_git(checkout, "remote", "add", "origin", url)
        subprocess.run(
            ["git", "-C", str(checkout), "fetch", "--depth", "1", "origin", revision],
            check=True,
            capture_output=True,
            text=True,
        )
        run_git(checkout, "checkout", "--detach", "FETCH_HEAD")
        validate_checkout(checkout, url, revision, package, version)
        if os.path.lexists(target):
            raise ValueError(f"dependency path appeared during preparation; preserving it: {target}")
        os.rename(checkout, target)
    finally:
        if staging is not None:
            shutil.rmtree(staging, ignore_errors=True)
        if descriptor >= 0:
            os.close(descriptor)
        lock.unlink(missing_ok=True)

    print(f"Prepared {package} {version} at {revision}: {target}")
    return target


def prepare(root: Path) -> list[Path]:
    root = root.resolve()
    return [
        prepare_dependency(target, url, revision, package, version)
        for _, target, url, revision, package, version in read_pins(root)
    ]


def main() -> int:
    try:
        prepare(Path(__file__).resolve().parents[1])
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f"pinned path dependency preparation failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
