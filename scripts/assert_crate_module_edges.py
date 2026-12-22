#!/usr/bin/env python3
"""Assert the declared normal dependencies of the root crate match ``FROZEN``.

``cargo metadata --no-deps`` reports the root package (the one whose
``source`` is ``None``) and its declared dependencies. Only ``kind``
``"normal"`` (or ``None``, which cargo metadata emits for normal
dependencies) count; ``dev`` and ``build`` dependencies are ignored.
Names only are compared, so a patch bump cannot fail the check. The
lint crates under ``avicull_lints/`` are a separate workspace and are
out of scope.
"""

from __future__ import annotations

import json
import subprocess
import sys

FROZEN: frozenset[str] = frozenset(
    {
        "anyhow",
        "async-trait",
        "blake3",
        "bytes",
        "chrono",
        "clap",
        "dav-server",
        "flate2",
        "futures-util",
        "image",
        "kamadak-exif",
        "libc",
        "nom-exif",
        "opendal",
        "rayon",
        "rusqlite",
        "serde",
        "serde_json",
        "tempfile",
        "thiserror",
        "tokio",
        "toml",
        "walkdir",
        "webp",
    }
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


def main(argv: list[str]) -> int:
    """Compare declared normal dependencies against ``FROZEN``."""
    if argv:
        print(f"unexpected arguments: {' '.join(argv)}", file=sys.stderr)
        return 2
    completed = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        check=True,
        capture_output=True,
        text=True,
    )
    metadata: dict[str, object] = json.loads(completed.stdout)
    declared = normal_dependency_names(metadata)
    added = sorted(declared - FROZEN)
    removed = sorted(FROZEN - declared)
    if added:
        print(f"dependencies not in FROZEN: {', '.join(added)}", file=sys.stderr)
    if removed:
        print(f"dependencies missing from Cargo.toml: {', '.join(removed)}", file=sys.stderr)
    if added or removed:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
