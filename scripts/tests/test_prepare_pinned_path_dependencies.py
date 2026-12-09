"""Test exact SHA preparation without accessing a remote service."""

import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


source = Path(__file__).resolve().parents[1] / "prepare-pinned-path-dependencies.py"
spec = importlib.util.spec_from_file_location("pinned_path_dependencies", source)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class PinnedPreparationTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.base = Path(self.temporary.name)
        self.root = self.base / "rs-fs-testkit"
        self.root.mkdir()
        self.source = self.base / "source"
        self.source.mkdir()
        self.git_env = {
            **os.environ,
            "GIT_AUTHOR_NAME": "Test",
            "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_NAME": "Test",
            "GIT_COMMITTER_EMAIL": "test@example.invalid",
        }
        self.git(self.source, "init", "-b", "candidate")
        (self.source / "Cargo.toml").write_text(
            '[package]\nname = "qubit-fs"\nversion = "0.4.0"\n'
        )
        (self.source / "README.md").write_text("candidate\n")
        self.commit("candidate")
        self.candidate = self.git(self.source, "rev-parse", "HEAD")
        (self.source / "README.md").write_text("branch moved\n")
        self.commit("branch advanced")
        self.advanced = self.git(self.source, "rev-parse", "HEAD")
        self.pin(self.candidate)

    def git(self, directory, *arguments):
        return subprocess.run(
            ["git", "-C", str(directory), *arguments],
            check=True,
            capture_output=True,
            text=True,
            env=self.git_env,
        ).stdout.strip()

    def commit(self, message):
        self.git(self.source, "add", "Cargo.toml", "README.md")
        self.git(self.source, "commit", "-m", message)

    def pin(self, revision):
        pin = self.root / module.PIN_FILE
        pin.parent.mkdir(parents=True, exist_ok=True)
        pin.write_text(f"../rs-fs\t{self.source}\t{revision}\n")

    def test_missing_sibling_uses_pinned_sha_after_branch_moves(self):
        target = module.prepare(self.root)
        self.assertEqual(module.run_git(target, "rev-parse", "HEAD"), self.candidate)
        self.assertNotEqual(self.candidate, self.advanced)

    def test_matching_checkout_is_accepted(self):
        target = self.root.parent / "rs-fs"
        subprocess.run(
            ["git", "clone", str(self.source), str(target)],
            check=True,
            capture_output=True,
            text=True,
            env=self.git_env,
        )
        self.git(target, "checkout", "--detach", self.candidate)
        self.assertEqual(module.prepare(self.root), target.resolve())

    def test_wrong_sha_is_rejected_without_replacing_checkout(self):
        target = self.root.parent / "rs-fs"
        subprocess.run(
            ["git", "clone", str(self.source), str(target)],
            check=True,
            capture_output=True,
            text=True,
            env=self.git_env,
        )
        actual = self.git(target, "rev-parse", "HEAD")
        with self.assertRaisesRegex(ValueError, "SHA mismatch"):
            module.prepare(self.root)
        self.assertEqual(self.git(target, "rev-parse", "HEAD"), actual)

    def test_empty_sibling_is_rejected_and_preserved(self):
        target = self.root.parent / "rs-fs"
        target.mkdir()
        with self.assertRaisesRegex(ValueError, "not a Git checkout root"):
            module.prepare(self.root)
        self.assertEqual(list(target.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
