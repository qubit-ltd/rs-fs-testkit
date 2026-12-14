"""Test the atomic migration baseline lock snapshot guard."""

import hashlib
from pathlib import Path
import importlib.util
import tempfile
import unittest

source = Path(__file__).resolve().parents[1] / "check-cargo-lock-snapshot.py"
spec = importlib.util.spec_from_file_location("cargo_lock_snapshot", source)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class LockSnapshotTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / "fixtures/s3-contract").mkdir(parents=True)
        (self.root / "Cargo.lock").write_bytes(b"root lock snapshot")
        (self.root / "fixtures/s3-contract/Cargo.lock").write_bytes(b"S3 lock snapshot")
        self.expected = {
            "Cargo.lock": hashlib.sha256(b"root lock snapshot").hexdigest(),
            "fixtures/s3-contract/Cargo.lock": hashlib.sha256(b"S3 lock snapshot").hexdigest(),
        }

    def test_committed_root_and_s3_locks_pass(self):
        module.verify_lock_snapshot(self.root, self.expected)

    def test_root_lock_mutation_fails(self):
        (self.root / "Cargo.lock").write_bytes(b"changed root lock")
        with self.assertRaisesRegex(ValueError, "atomic migration baseline Cargo lockfile changed: Cargo.lock"):
            module.verify_lock_snapshot(self.root, self.expected)

    def test_s3_lock_mutation_fails(self):
        (self.root / "fixtures/s3-contract/Cargo.lock").write_bytes(b"changed S3 lock")
        with self.assertRaisesRegex(ValueError, "atomic migration baseline Cargo lockfile changed: fixtures/s3-contract/Cargo.lock"):
            module.verify_lock_snapshot(self.root, self.expected)

    def test_missing_lock_fails(self):
        (self.root / "Cargo.lock").unlink()
        with self.assertRaisesRegex(ValueError, "missing atomic migration baseline Cargo lockfile: Cargo.lock"):
            module.verify_lock_snapshot(self.root, self.expected)


if __name__ == "__main__":
    unittest.main()
