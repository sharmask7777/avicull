#!/usr/bin/env python3
"""Fail CI when a PR modifies production code without adding or updating tests.

Covers the entire repository: ``src/``, ``avicull_gui/src/``, and ``scripts/``.
A change is considered to have tests if the diff touches any file under
``tests/`` or ``avicull_gui/tests/``, touches a ``test_*.py`` / ``*_test.py``
file, or adds a Rust test attribute (``#[test]``, ``#[gpui::test]``,
``#[tokio::test]``) inside a modified ``.rs`` file.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from collections.abc import Sequence

PROD_PREFIXES = ("src/", "avicull_gui/src/", "scripts/")
PROD_EXTENSIONS = (".rs", ".py", ".ts")
TEST_PREFIXES = ("tests/", "avicull_gui/tests/")
TEST_ATTR_RE = re.compile(r"^\+.*#\[(?:gpui::|tokio::)?test\]")


def is_test_file(path: str) -> bool:
    """Return True if *path* is a test file."""
    if path.startswith(TEST_PREFIXES):
        return True
    name = path.rsplit("/", 1)[-1]
    return (name.startswith("test_") and name.endswith(".py")) or name.endswith(
        ("_test.py", "_test.rs")
    )


def is_production_file(path: str) -> bool:
    """Return True if *path* is a production source file requiring tests."""
    if is_test_file(path):
        return False
    return path.startswith(PROD_PREFIXES) and path.endswith(PROD_EXTENSIONS)


def has_inline_rust_test_addition(diff_text: str) -> bool:
    """Return True if *diff_text* adds a Rust test attribute on an added line."""
    return any(TEST_ATTR_RE.match(line) for line in diff_text.splitlines())


def evaluate_diff(changed_files: Sequence[str], diff_text: str) -> tuple[bool, list[str]]:
    """Evaluate whether *changed_files* / *diff_text* satisfy the test requirement.

    Returns ``(ok, prod_files_missing_tests)``.
    """
    prod_files = [p for p in changed_files if is_production_file(p)]
    if not prod_files:
        return True, []
    if any(is_test_file(p) for p in changed_files):
        return True, []
    if has_inline_rust_test_addition(diff_text):
        return True, []
    return False, prod_files


def _git(*args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        check=True,
        capture_output=True,
        text=True,
    )
    return proc.stdout


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--base",
        default="origin/main",
        help="Base git ref to diff against (default: origin/main)",
    )
    args = parser.parse_args(argv)

    changed_output = _git("diff", "--name-only", f"{args.base}...HEAD")
    changed_files = [line.strip() for line in changed_output.splitlines() if line.strip()]
    diff_text = _git("diff", "-U0", f"{args.base}...HEAD", "--", "*.rs")

    ok, prod_files = evaluate_diff(changed_files, diff_text)
    if ok:
        print("OK: test coverage check passed.")
        return 0

    print(
        "ERROR: Production code changed without any accompanying test changes:",
        file=sys.stderr,
    )
    for path in prod_files:
        print(f"  - {path}", file=sys.stderr)
    print(
        "\nAdd or update unit/integration tests under tests/, avicull_gui/tests/, "
        "or an inline #[test]/#[gpui::test] block.",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
