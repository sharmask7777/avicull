"""Shared pytest fixtures for the root ``tests/`` Python suite.

Consolidates the ``sys.path`` bootstrap previously duplicated in each test
module (``tests/test_infer_guardrails.py`` etc.): the repository root is put
on ``sys.path`` here (``pyproject.toml`` already sets ``pythonpath = ["."]``,
so this is belt-and-suspenders for direct ``pytest`` invocation from other
working directories).
"""

from __future__ import annotations

import sys
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parent.parent
if str(_REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(_REPO_ROOT))
