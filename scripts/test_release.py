"""Release checks must run for the tagged revision before dist starts."""

import importlib.util
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("gate", ROOT / "scripts/check-release.py")
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)


class ReleaseTests(unittest.TestCase):
    def check(self, event="push", ref="refs/tags/v1.2.3-rc.1", sha="abc"):
        metadata = '{"packages":[{"name":"vimanam","version":"1.2.3-rc.1"}]}'
        with patch.object(subprocess, "check_output", side_effect=[metadata, "abc\n"]):
            gate.check_release(event, ref, sha)

    @patch("subprocess.run")
    def test_requires_main_ancestry(self, run):
        self.check()
        run.assert_called_once_with(
            ["git", "merge-base", "--is-ancestor", "abc", "refs/remotes/origin/main"],
            check=True,
        )
        run.side_effect = subprocess.CalledProcessError(1, "git")
        with self.assertRaises(subprocess.CalledProcessError):
            self.check()

    def test_reject_wrong_event_tag_or_checkout(self):
        for args in (
            dict(event="schedule"),
            dict(ref="refs/tags/v1.2.3"),
            dict(ref="refs/heads/v1.2.3-rc.1"),
            dict(sha="other"),
        ):
            with self.subTest(args=args), self.assertRaises(ValueError):
                self.check(**args)

    def test_workflow_dependencies(self):
        workflows = ROOT / ".github/workflows"
        release = (workflows / "release.yml").read_text()
        self.assertIn("  plan:\n    needs: [ci, lean, drift, accuracy]", release)
        for name in ("ci", "lean", "model-drift", "labelled-accuracy"):
            self.assertIn(f"uses: ./.github/workflows/{name}.yml", release)
            workflow = (workflows / f"{name}.yml").read_text()
            self.assertIn("\n  workflow_call:", workflow)
            self.assertNotIn("\n  push:", workflow)
            self.assertNotIn("\n  pull_request:", workflow)
        self.assertLess(
            release.index("python3 scripts/check-release.py"),
            release.index("- name: Install dist"),
        )
        self.assertIn("needs.plan.result == 'success'", release)
