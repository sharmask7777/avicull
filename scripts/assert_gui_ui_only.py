#!/usr/bin/env python3
"""Assert the declared normal dependencies of ``avicull_gui`` stay pure-UI.

``cargo metadata --format-version 1 --no-deps`` reports the root package
(the one whose ``source`` is ``None``) and its declared dependencies.
Only ``kind`` ``"normal"`` (or ``None``, which cargo metadata emits for
normal dependencies) count; ``dev`` and ``build`` dependencies are ignored,
so test utilities such as ``tempfile`` may live under ``[dev-dependencies]``.

The GUI crate must never pull in functional/archive/I/O crates directly;
all archive, SQLite, EXIF, hashing, ML, and storage operations belong in the
``avicull`` core library. Explicitly forbidden functional crates include:
``rusqlite``, ``walkdir``, ``blake3``, ``nom-exif``, ``kamadak-exif``,
``rayon``, ``opendal``, ``dav-server``, ``webp``, ``toml``, ``clap``,
and ``tokio``.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

ALLOWED_GUI_DEPS: frozenset[str] = frozenset(
    {
        "anyhow",
        "avicull",
        "gpui",
        "gpui_platform",
        "image",
        "serde",
        "serde_json",
    }
)

FORBIDDEN_FUNCTIONAL_DEPS: frozenset[str] = frozenset(
    {
        "blake3",
        "clap",
        "dav-server",
        "kamadak-exif",
        "nom-exif",
        "opendal",
        "rayon",
        "rusqlite",
        "tokio",
        "toml",
        "walkdir",
        "webp",
    }
)

DEFAULT_MANIFEST_PATH: Path = (
    Path(__file__).resolve().parent.parent / "avicull_gui" / "Cargo.toml"
)


def normal_dependency_names(metadata: dict[str, object]) -> frozenset[str]:
    """Return the declared normal dependency names of the root package."""
    packages = metadata.get("packages")
    if not isinstance(packages, list):
        raise TypeError("cargo metadata has no packages list")
    for package in packages:
        if not isinstance(package, dict) or package.get("source") is not None:
            continue
        dependencies = package.get("dependencies")
        if not isinstance(dependencies, list):
            raise TypeError("root package has no dependencies list")
        names: set[str] = set()
        for dep in dependencies:
            if not isinstance(dep, dict):
                continue
            kind = dep.get("kind")
            if kind is not None and kind != "normal":
                continue
            name = dep.get("name")
            if isinstance(name, str):
                names.add(name)
        return frozenset(names)
    raise ValueError("cargo metadata has no root package (source is None)")


def _parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Verify avicull_gui declares only allowed pure-UI normal dependencies."
    )
    parser.add_argument(
        "--manifest-path",
        type=Path,
        default=DEFAULT_MANIFEST_PATH,
        help="Path to the GUI crate Cargo.toml (default: avicull_gui/Cargo.toml).",
    )
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    """Compare declared normal dependencies against ``ALLOWED_GUI_DEPS``."""
    args = _parse_args(argv)
    manifest_path: Path = args.manifest_path
    if not manifest_path.is_file():
        print(f"manifest not found: {manifest_path}", file=sys.stderr)
        return 2

    completed = subprocess.run(
        [
            "cargo",
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
            str(manifest_path),
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    metadata: dict[str, object] = json.loads(completed.stdout)
    declared = normal_dependency_names(metadata)
    disallowed = sorted(declared - ALLOWED_GUI_DEPS)
    if disallowed:
        print(
            f"disallowed normal dependencies in {manifest_path}: {', '.join(disallowed)}",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
