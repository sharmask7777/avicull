"""Unit tests for scripts/assert_pr_has_tests.py."""

from __future__ import annotations

import importlib.util
from pathlib import Path

_SCRIPT = Path(__file__).resolve().parent.parent / "scripts" / "assert_pr_has_tests.py"
_SPEC = importlib.util.spec_from_file_location("assert_pr_has_tests", _SCRIPT)
assert _SPEC is not None and _SPEC.loader is not None
assert_pr_has_tests = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(assert_pr_has_tests)


def test_docs_only_change_passes() -> None:
    ok, missing = assert_pr_has_tests.evaluate_diff(["README.md", "docs/guide.md"], "")
    assert ok is True
    assert missing == []


def test_prod_change_without_tests_fails() -> None:
    ok, missing = assert_pr_has_tests.evaluate_diff(
        ["src/lib.rs", "avicull_gui/src/app.rs", "scripts/foo.py"],
        "",
    )
    assert ok is False
    assert missing == ["src/lib.rs", "avicull_gui/src/app.rs", "scripts/foo.py"]


def test_prod_change_with_integration_test_file_passes() -> None:
    ok, missing = assert_pr_has_tests.evaluate_diff(
        ["avicull_gui/src/app.rs", "avicull_gui/tests/secondary_views.rs"],
        "",
    )
    assert ok is True
    assert missing == []


def test_prod_change_with_inline_rust_test_passes() -> None:
    diff = "@@ -10,0 +11,3 @@\n+#[gpui::test]\n+fn checks_behavior() {}\n"
    ok, missing = assert_pr_has_tests.evaluate_diff(["avicull_gui/src/catalog_grid.rs"], diff)
    assert ok is True
    assert missing == []
