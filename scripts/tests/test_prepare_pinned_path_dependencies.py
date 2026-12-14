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
        self.atomic_source = self.base / "atomic-source"
        self.atomic_source.mkdir()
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
        self.git(self.atomic_source, "init", "-b", "candidate")
        (self.atomic_source / "Cargo.toml").write_text(
            '[package]\nname = "qubit-atomic"\nversion = "0.19.0"\n'
        )
        (self.atomic_source / "README.md").write_text("candidate\n")
        self.git(self.atomic_source, "add", "Cargo.toml", "README.md")
        self.git(self.atomic_source, "commit", "-m", "candidate")
        self.atomic_candidate = self.git(self.atomic_source, "rev-parse", "HEAD")
        self.pin(self.candidate, self.atomic_candidate)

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

    def pin(self, revision, atomic_revision=None, contents=None):
        pin = self.root / module.PIN_FILE
        pin.parent.mkdir(parents=True, exist_ok=True)
        if contents is None:
            contents = (
                f"../rs-fs\t{self.source}\t{revision}\n"
                f"../rs-atomic\t{self.atomic_source}\t{atomic_revision}\n"
            )
        pin.write_text(contents)

    def test_missing_sibling_uses_pinned_sha_after_branch_moves(self):
        targets = module.prepare(self.root)
        self.assertEqual(module.run_git(self.root.parent / "rs-fs", "rev-parse", "HEAD"), self.candidate)
        self.assertNotEqual(self.candidate, self.advanced)
        self.assertEqual(module.run_git(self.root.parent / "rs-atomic", "rev-parse", "HEAD"), self.atomic_candidate)
        self.assertEqual(len(targets), 2)

    def test_both_pin_rows_are_required_and_duplicate_rows_are_rejected(self):
        self.pin(self.candidate, contents=f"../rs-fs\t{self.source}\t{self.candidate}\n")
        with self.assertRaisesRegex(ValueError, "missing pinned"):
            module.prepare(self.root)
        self.pin(self.candidate, contents=(
            f"../rs-fs\t{self.source}\t{self.candidate}\n"
            f"../rs-fs\t{self.source}\t{self.candidate}\n"
            f"../rs-atomic\t{self.atomic_source}\t{self.atomic_candidate}\n"
        ))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            module.prepare(self.root)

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
        targets = module.prepare(self.root)
        self.assertEqual(targets[0], target.resolve())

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
