"""Run audit entrypoints against disposable vault copies."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class AuditTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name) / "vault"
        shutil.copytree(Path(__file__).resolve().parents[1], self.root,
                        ignore=shutil.ignore_patterns("__pycache__", "Projects"))

    def audit(self):
        result = subprocess.run(
            [sys.executable, str(self.root / "scripts/audit_brain.py"),
             "--repo", str(self.root), "--run-tests", "--json"],
            capture_output=True, timeout=10, text=True, check=False)
        self.assertTrue(result.stdout, result.stderr)
        return json.loads(result.stdout)

    def test_list_suite(self):
        path = self.root / "tests/eval_suite.json"
        path.write_text(json.dumps(json.loads(path.read_text())["cases"]))
        tests = self.audit()["categories"]["tests"]
        self.assertTrue(tests["ok"], tests["notes"])

    def test_broken_script(self):
        for name in ("lint_vault.py", "eval_brain.py"):
            with self.subTest(name=name):
                path = self.root / "scripts" / name
                original = path.read_bytes()
                path.write_text("def broken(")
                report = self.audit()
                path.write_bytes(original)
                self.assertFalse(report["market_ready"])
                self.assertIn(name + " fails to compile", str(report["critical_failures"]))


if __name__ == "__main__":
    unittest.main()
