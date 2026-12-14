#!/usr/bin/env python3
"""Verify that the committed atomic migration baseline root and S3 Cargo lockfiles are unchanged."""

import hashlib
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
EXPECTED_LOCKS = {
    "Cargo.lock": "b01eef4a523963bd1a8bafe2694c748491ede950ca50f1b6e581dcb3b115a50c",
    "fixtures/s3-contract/Cargo.lock": "5c6f18707efefc9b05ac3dcfa3366f857001cb604ca3b8ef0b4ff86ff74506a6",
}


def verify_lock_snapshot(root: Path = ROOT, expected=EXPECTED_LOCKS) -> None:
    for relative_path, expected_sha256 in expected.items():
        path = root / relative_path
        if not path.is_file():
            raise ValueError(f"missing atomic migration baseline Cargo lockfile: {relative_path}")
        actual_sha256 = hashlib.sha256(path.read_bytes()).hexdigest()
        if actual_sha256 != expected_sha256:
            raise ValueError(
                f"atomic migration baseline Cargo lockfile changed: {relative_path}; "
                f"expected SHA256 {expected_sha256}, got {actual_sha256}"
            )


def main() -> int:
    try:
        verify_lock_snapshot()
    except (OSError, ValueError) as error:
        print(f"Cargo lock snapshot check failed: {error}", file=sys.stderr)
        return 1
    print("Cargo lock snapshot check passed: root and S3 locks match the atomic migration baseline")
    return 0


if __name__ == "__main__":
    sys.exit(main())
