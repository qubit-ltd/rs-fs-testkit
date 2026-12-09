#!/usr/bin/env python3
"""Verify that the committed T0 root and S3 Cargo lockfiles are unchanged."""

import hashlib
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
EXPECTED_LOCKS = {
    "Cargo.lock": "d75e48284a17918ca900cfd31f64df74af091c13cec52f22384f1aa3e638178e",
    "fixtures/s3-contract/Cargo.lock": "7b51eef3fc8b8f63f493e79cbe2ba15e765c0c81bc14fc5096a13b0d21aed4e0",
}


def verify_lock_snapshot(root: Path = ROOT, expected=EXPECTED_LOCKS) -> None:
    for relative_path, expected_sha256 in expected.items():
        path = root / relative_path
        if not path.is_file():
            raise ValueError(f"missing T0 Cargo lockfile: {relative_path}")
        actual_sha256 = hashlib.sha256(path.read_bytes()).hexdigest()
        if actual_sha256 != expected_sha256:
            raise ValueError(
                f"T0 Cargo lockfile changed: {relative_path}; "
                f"expected SHA256 {expected_sha256}, got {actual_sha256}"
            )


def main() -> int:
    try:
        verify_lock_snapshot()
    except (OSError, ValueError) as error:
        print(f"Cargo lock snapshot check failed: {error}", file=sys.stderr)
        return 1
    print("Cargo lock snapshot check passed: root and S3 locks match T0")
    return 0


if __name__ == "__main__":
    sys.exit(main())
