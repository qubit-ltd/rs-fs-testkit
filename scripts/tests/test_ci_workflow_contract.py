"""Verify project CI workflow contracts."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".github/workflows/ci.yml"
REUSABLE_WORKFLOW = ROOT / ".github/workflows/rs-infra-ci.yml"


class WorkflowIntegrityTests(unittest.TestCase):

    def test_workflow_invocation_propagates_identity_check_failure(self):
        command = "python3 -B scripts/check-fs-ecosystem.py --phase check --sibling-root .."
        self.assertEqual(WORKFLOW.read_text().count(command), 2)
        workflow = WORKFLOW.read_text()
        self.assertEqual(workflow.count("python3 -B scripts/prepare-pinned-path-dependencies.py"), 2)
        self.assertNotIn("--check-locked", workflow)
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        fake_bin = Path(temporary.name) / "bin"
        fake_bin.mkdir()
        python = fake_bin / "python3"
        python.write_text("#!/usr/bin/env bash\nexit 37\n")
        python.chmod(0o755)
        environment = {**os.environ, "PATH": f"{fake_bin}:{os.environ['PATH']}"}
        result = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", command],
                                cwd=ROOT, env=environment, check=False)
        self.assertEqual(result.returncode, 37)

    def test_local_core_pins_match_migration_candidates(self):
        pin = ROOT / ".infra/ci/pinned-fs-core.tsv"
        self.assertEqual(
            pin.read_text().splitlines(),
            [
                "../rs-fs\thttps://github.com/qubit-ltd/rs-fs\t722ce8b6453705378105e997e2b11052f2a98bca",
                "../rs-atomic\thttps://github.com/qubit-ltd/rs-atomic\t2cc8150f019ba8827ece1d88327a8aa46af84f12",
            ],
        )
        workflows = (WORKFLOW.read_text(), REUSABLE_WORKFLOW.read_text())
        self.assertNotIn("--checkout-branch", "".join(workflows))
        self.assertNotIn("dev-starfish", "".join(workflows))

    def test_all_reusable_ci_jobs_guard_atomic_migration_lock_snapshots(self):
        workflow = REUSABLE_WORKFLOW.read_text()
        self.assertIn("uses: ./.github/workflows/rs-infra-ci.yml", WORKFLOW.read_text())
        self.assertEqual(workflow.count("name: Verify atomic migration lock snapshots before job"), 13)
        self.assertEqual(workflow.count("name: Verify atomic migration lock snapshots after job"), 13)
        self.assertIn("if: always()\n        run: python3 -B scripts/check-cargo-lock-snapshot.py", workflow)
        self.assertEqual(
            WORKFLOW.read_text().count("run: python3 -B scripts/check-cargo-lock-snapshot.py"),
            4,
        )

    def test_workflow_toolchains_match_migration_defaults(self):
        workflows = WORKFLOW.read_text() + REUSABLE_WORKFLOW.read_text()
        self.assertNotIn("1.94", workflows)
        self.assertNotIn("nightly-2026-06-05", workflows)
        self.assertIn("toolchain: 1.100.1", workflows)
        self.assertIn("cargo +1.100.1", workflows)
        self.assertIn("nightly-2026-12-12", workflows)
        self.assertIn("rust1.100.1", workflows)
        self.assertEqual(workflows.count("RUSTUP_TOOLCHAIN: 1.100.1"), 4)


if __name__ == "__main__":
    unittest.main()
