"""Exercise actual Git hooks against a disposable local remote."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class HookTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.env = dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}")
        self.git("init", "-q", "-b", "main")
        self.git("init", "-q", "--bare", "remote.git")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.com")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "core.hooksPath", str(ROOT / ".githooks"))
        (self.root / ".gitignore").write_text("remote.git/\ncargo\nlog\n")
        cargo = self.root / "cargo"
        cargo.write_text("#!/bin/sh\nexit 0\n")
        cargo.chmod(0o755)
        (self.root / "scripts").mkdir()
        (self.root / "scripts/check-local.sh").write_text(
            'cat value >> "$LOG"\ngrep -q good value\n'
        )
        self.env["LOG"] = str(self.root / "log")
        self.value = self.root / "value"

    def git(self, *args, ok=True):
        result = subprocess.run(
            ["git", *args], cwd=self.root, env=self.env, text=True, capture_output=True
        )
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        return result.stdout.strip()

    def test_hooks(self):
        self.value.write_text("bad  \n")
        self.git("add", ".")
        self.git("commit", "-qm", "whitespace", ok=False)
        self.value.write_text("good\n")
        self.git("add", ".")
        self.git("commit", "-qm", "first")
        self.git("tag", "first")
        self.git("push", "./remote.git", "main", "refs/tags/first")
        self.value.write_text("bad\n")
        self.git("commit", "-qam", "second")
        self.value.write_text("good local edits\n")
        self.git("push", "./remote.git", "main", ok=False)
        self.git("push", "./remote.git", ":refs/tags/first")
        self.assertEqual(self.value.read_text(), "good local edits\n")
        self.assertEqual((self.root / "log").read_text(), "good\nbad\n")
        self.assertEqual(
            self.git("worktree", "list", "--porcelain").count("worktree "), 1
        )
