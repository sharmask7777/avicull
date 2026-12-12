"""Shared pytest fixtures for the ``tests_python/`` suite.

See ``tests/conftest.py`` — repository root on ``sys.path`` for direct
``pytest`` invocation; individual modules no longer duplicate the bootstrap.
"""

from __future__ import annotations

import sys
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parent.parent
if str(_REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(_REPO_ROOT))
