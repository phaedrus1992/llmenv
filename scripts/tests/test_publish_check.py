"""Tests for scripts/publish_check.py (#3937)."""

import json
import random
import subprocess
import sys
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "publish_check.py"


def package(name: str, deps: list[dict]) -> dict:
    return {"name": name, "dependencies": deps}


def dep(name: str, req: str = "*", kind: str | None = None) -> dict:
    return {"name": name, "req": req, "kind": kind}


def run_text(text: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-I", str(SCRIPT)],
        input=text,
        capture_output=True,
        text=True,
        check=False,
    )


def run(metadata: object) -> subprocess.CompletedProcess:
    return run_text(json.dumps(metadata))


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

    def test_a_workspace_with_no_packages_exits_2(self) -> None:
        self.assertEqual(run({"packages": []}).returncode, 2)

    def test_a_null_dependency_list_is_not_a_finding(self) -> None:
        result = run({"packages": [{"name": "a", "dependencies": None}]})
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_input_that_is_not_metadata_exits_2(self) -> None:
        for bad in [{"other": 1}, {"packages": "x"}, []]:
            with self.subTest(bad=bad):
                result = run(bad)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("not cargo metadata JSON", result.stderr)

    def test_text_that_is_not_json_exits_2(self) -> None:
        self.assertEqual(run_text("not json").returncode, 2)

    def test_any_json_shape_exits_0_1_or_2_and_never_a_traceback(self) -> None:
        rng = random.Random(3937)  # a fixed seed keeps a failure reproducible

        def value(depth: int) -> object:
            choices = [None, 1, "a", "llmenv", "^1.0.0", "*", True]
            if depth > 0:
                choices += [
                    [value(depth - 1) for _ in range(rng.randint(0, 3))],
                    {
                        key: value(depth - 1)
                        for key in rng.sample(
                            ["name", "req", "kind", "dependencies", "packages"],
                            rng.randint(0, 4),
                        )
                    },
                ]
            return rng.choice(choices)

        for _ in range(150):
            result = run({"packages": value(3)} if rng.random() < 0.7 else value(3))
            self.assertIn(result.returncode, (0, 1, 2), result.stderr)
            self.assertNotIn("Traceback", result.stderr)


if __name__ == "__main__":
    unittest.main()
