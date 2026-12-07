"""Tests for scripts/publish_check.py (#3937)."""

import json
import subprocess
import sys
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "publish_check.py"


def package(name: str, deps: list[dict]) -> dict:
    return {"name": name, "dependencies": deps}


def dep(name: str, req: str = "*", kind: str | None = None) -> dict:
    return {"name": name, "req": req, "kind": kind}


def run(metadata: object) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-I", str(SCRIPT)],
        input=json.dumps(metadata),
        capture_output=True,
        text=True,
        check=False,
    )


class PublishCheckTest(unittest.TestCase):
    def test_a_self_dependency_with_a_version_fails_and_names_the_table(self) -> None:
        for kind, table in [
            (None, "dependencies"),
            ("dev", "dev-dependencies"),
            ("build", "build-dependencies"),
        ]:
            with self.subTest(kind=kind):
                result = run(
                    {"packages": [package("llmenv", [dep("llmenv", "^3.14.1", kind)])]}
                )
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(
                    f'llmenv lists itself in [{table}] with version "^3.14.1"',
                    result.stderr,
                )

    def test_a_path_only_self_dev_dependency_passes(self) -> None:
        result = run({"packages": [package("llmenv", [dep("llmenv", "*", "dev")])]})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, "")

    def test_a_dependency_on_another_crate_with_a_version_passes(self) -> None:
        result = run({"packages": [package("llmenv", [dep("llmenv-util", "^3.14.1")])]})
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_each_offender_is_reported(self) -> None:
        result = run(
            {
                "packages": [
                    package("a", [dep("a", "^1.0.0")]),
                    package("b", [dep("b", "^2.0.0", "dev")]),
                ]
            }
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("a lists itself", result.stderr)
        self.assertIn("b lists itself", result.stderr)

    def test_a_workspace_with_no_packages_passes(self) -> None:
        self.assertEqual(run({"packages": []}).returncode, 0)

    def test_input_that_is_not_metadata_exits_2(self) -> None:
        for bad in [{"other": 1}, {"packages": "x"}, []]:
            with self.subTest(bad=bad):
                result = run(bad)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("not cargo metadata JSON", result.stderr)

    def test_text_that_is_not_json_exits_2(self) -> None:
        result = subprocess.run(
            [sys.executable, "-I", str(SCRIPT)],
            input="not json",
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
