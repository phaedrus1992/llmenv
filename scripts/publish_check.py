#!/usr/bin/env python3
"""Find a workspace package that depends on itself with a version requirement.

Usage: cargo metadata --no-deps --format-version 1 | publish_check.py

Exit 0: no package depends on itself with a version.
Exit 1: at least one does. One line per dependency on stderr.
Exit 2: the input is not `cargo metadata` JSON.

A path-only self dependency is fine: cargo drops a path-only dev dependency when it
packages the crate. A self dependency with a version stays in the package. Then
`cargo publish` looks for the crate that it is publishing on the registry (#3937).
"""

import argparse
import json
import sys
from typing import Any

# cargo metadata prints `*` for a dependency that has no version requirement.
NO_VERSION = "*"


def self_dependencies(metadata: dict[str, Any]) -> list[str]:
    """Return one message for each dependency that names its own package and has a version."""
    packages = metadata.get("packages")
    if not isinstance(packages, list):
        raise ValueError('"packages" is missing or is not a list')
    found = []
    for package in packages:
        name = package.get("name")
        for dep in package.get("dependencies", []):
            if dep.get("name") != name or dep.get("req", NO_VERSION) == NO_VERSION:
                continue
            table = {
                None: "dependencies",
                "dev": "dev-dependencies",
                "build": "build-dependencies",
            }
            kind = table.get(dep.get("kind"), str(dep.get("kind")))
            found.append(
                f'{name} lists itself in [{kind}] with version "{dep["req"]}". '
                "cargo publish then looks for the crate on the registry. "
                "Fix: remove the version and keep only the path."
            )
    return found


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.parse_args(argv)
    try:
        metadata = json.load(sys.stdin)
        findings = self_dependencies(metadata)
    except (ValueError, AttributeError) as err:
        print(
            f"publish_check.py: input is not cargo metadata JSON: {err}",
            file=sys.stderr,
        )
        return 2
    for line in findings:
        print(f"publish_check.py: {line}", file=sys.stderr)
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
