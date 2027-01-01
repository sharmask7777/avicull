#!/usr/bin/env python3
"""Assert the declared dependencies of ``avicull_gui`` stay pure-UI.

``cargo metadata --format-version 1 --no-deps`` reports the package matching
the requested manifest and its declared dependencies, including ``normal``
(``kind`` is ``None``), ``dev``, and ``build`` kinds. Every kind is checked so
functional/archive/I/O crates cannot enter through ``[dev-dependencies]`` or
``[build-dependencies]`` either:

* Normal and build dependencies must be in ``ALLOWED_GUI_DEPS``. Dev
  dependencies may additionally use ``ALLOWED_GUI_DEV_DEPS`` (for example
  ``tempfile`` for fixture tests).
* The ``avicull`` dependency must be a path dependency on the repository root
  crate; every other dependency (normal, build, or dev) must come from the
  crates.io registry (no path or git overrides).
* Explicitly forbidden functional crates are rejected in every dependency kind.
* ``[patch]``/``[replace]`` manifest overrides are rejected because they can
  redirect a crates.io dependency to a local path or git source that
  ``--no-deps`` metadata does not expose.
* Cargo config files next to the GUI manifest (``avicull_gui/.cargo/config.toml``
  and ``avicull_gui/.cargo/config``) are also scanned for ``[patch]``,
  ``[replace]``, and ``[source.*] replace-with`` overrides, which Cargo honors
  independently of the manifest.

The GUI crate must never pull in functional/archive/I/O crates directly; all
archive, SQLite, EXIF, hashing, ML, and storage operations belong in the
``avicull`` core library. Explicitly forbidden functional crates include:
``rusqlite``, ``walkdir``, ``blake3``, ``nom-exif``, ``kamadak-exif``,
``rayon``, ``opendal``, ``dav-server``, ``webp``, ``toml``, ``clap``,
and ``tokio``.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass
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

ALLOWED_GUI_DEV_DEPS: frozenset[str] = ALLOWED_GUI_DEPS | frozenset({"tempfile"})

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

CRATES_IO_SOURCES: frozenset[str] = frozenset(
    {
        "registry+https://github.com/rust-lang/crates.io-index",
        "sparse+https://index.crates.io/",
    }
)

KNOWN_DEPENDENCY_KINDS: frozenset[str] = frozenset({"normal", "dev", "build"})

# Matches TOML table headers with optional internal whitespace: ``[patch]``,
# ``[ patch.crates-io ]``, ``[replace]``, etc. Python 3.10 is supported by this
# repository, so stdlib ``tomllib`` (3.11+) is unavailable.
MANIFEST_OVERRIDE_RE = re.compile(r"^\[\s*(?:patch|replace)\b")
SOURCE_TABLE_RE = re.compile(r"^\[\s*source\s*\.\s*[^\]]+\](?:\s*#.*)?$")
SOURCE_REPLACE_WITH_RE = re.compile(r"^replace-with\s*=")
CARGO_CONFIG_FILENAMES: tuple[str, ...] = ("config.toml", "config")

DEFAULT_MANIFEST_PATH: Path = Path(__file__).resolve().parent.parent / "avicull_gui" / "Cargo.toml"


@dataclass(frozen=True)
class Dependency:
    """One declared dependency entry reported by ``cargo metadata``."""

    name: str
    kind: str
    path: str | None
    source: str | None


def _parse_dependency(raw: object) -> Dependency | None:
    if not isinstance(raw, dict):
        return None
    name = raw.get("name")
    if not isinstance(name, str):
        return None
    kind_value = raw.get("kind")
    kind = "normal" if kind_value is None else str(kind_value)
    path = raw.get("path")
    source = raw.get("source")
    return Dependency(
        name=name,
        kind=kind,
        path=path if isinstance(path, str) else None,
        source=source if isinstance(source, str) else None,
    )


def declared_dependencies(
    metadata: dict[str, object], manifest_path: Path
) -> tuple[Dependency, ...]:
    """Return the declared dependencies of the package for ``manifest_path``."""
    packages = metadata.get("packages")
    if not isinstance(packages, list):
        raise TypeError("cargo metadata has no packages list")
    target = manifest_path.resolve()
    for package in packages:
        if not isinstance(package, dict):
            continue
        package_manifest = package.get("manifest_path")
        if not isinstance(package_manifest, str):
            continue
        if Path(package_manifest).resolve() != target:
            continue
        dependencies = package.get("dependencies")
        if not isinstance(dependencies, list):
            raise TypeError("target package has no dependencies list")
        parsed: list[Dependency] = []
        for raw in dependencies:
            dependency = _parse_dependency(raw)
            if dependency is not None:
                parsed.append(dependency)
        return tuple(parsed)
    raise ValueError(f"cargo metadata has no package for manifest {target}")


def dependency_violations(manifest_path: Path, dependencies: tuple[Dependency, ...]) -> list[str]:
    """Return every pure-UI boundary violation for the declared dependencies."""
    violations: list[str] = []
    expected_avicull_dir = manifest_path.resolve().parent.parent
    for dependency in dependencies:
        if dependency.kind not in KNOWN_DEPENDENCY_KINDS:
            violations.append(f"{dependency.name} ({dependency.kind}): unknown dependency kind")
            continue
        if dependency.name in FORBIDDEN_FUNCTIONAL_DEPS:
            violations.append(f"{dependency.name} ({dependency.kind}): forbidden functional crate")
            continue
        allowed = ALLOWED_GUI_DEV_DEPS if dependency.kind == "dev" else ALLOWED_GUI_DEPS
        if dependency.name not in allowed:
            violations.append(
                f"{dependency.name} ({dependency.kind}): dependency not in "
                f"{dependency.kind} allowlist"
            )
            continue
        if dependency.name == "avicull":
            if (
                dependency.source is not None
                or dependency.path is None
                or Path(dependency.path).resolve() != expected_avicull_dir
            ):
                violations.append(
                    f"{dependency.name} ({dependency.kind}): must be a path dependency on "
                    f"{expected_avicull_dir}"
                )
            continue
        if dependency.path is not None:
            violations.append(
                f"{dependency.name} ({dependency.kind}): path dependencies are not allowed"
            )
        elif dependency.source not in CRATES_IO_SOURCES:
            violations.append(
                f"{dependency.name} ({dependency.kind}): must come from crates.io registry "
                f"(got source {dependency.source!r})"
            )
    return violations


def manifest_override_violations(manifest_path: Path) -> list[str]:
    """Return violations for ``[patch]``/``[replace]`` dependency overrides."""
    violations: list[str] = []
    for raw_line in manifest_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if MANIFEST_OVERRIDE_RE.match(line):
            violations.append(
                f"{manifest_path}: manifest override {line} is not allowed "
                "(crates.io replacements must not point at path/git sources)"
            )
    return violations


def cargo_config_violations(config_path: Path) -> list[str]:
    """Return violations for Cargo config overrides that can bypass the manifest."""
    violations: list[str] = []
    in_source_table = False
    for raw_line in config_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if MANIFEST_OVERRIDE_RE.match(line):
            violations.append(
                f"{config_path}: manifest override {line} is not allowed "
                "(crates.io replacements must not point at path/git sources)"
            )
            in_source_table = False
            continue
        if SOURCE_TABLE_RE.match(line):
            in_source_table = True
            continue
        if line.startswith("["):
            in_source_table = False
            continue
        if in_source_table and SOURCE_REPLACE_WITH_RE.match(line):
            violations.append(
                f"{config_path}: source override {line} is not allowed "
                "(replace-with can redirect crates.io to non-registry sources)"
            )
    return violations


def cargo_config_override_violations(manifest_path: Path) -> list[str]:
    """Scan Cargo config files adjacent to ``manifest_path`` for dependency overrides."""
    violations: list[str] = []
    config_dir = manifest_path.parent / ".cargo"
    for config_name in CARGO_CONFIG_FILENAMES:
        config_path = config_dir / config_name
        if config_path.is_file():
            violations.extend(cargo_config_violations(config_path))
    return violations


def _parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Verify avicull_gui declares only allowed pure-UI dependencies."
    )
    parser.add_argument(
        "--manifest-path",
        type=Path,
        default=DEFAULT_MANIFEST_PATH,
        help="Path to the GUI crate Cargo.toml (default: avicull_gui/Cargo.toml).",
    )
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    """Compare declared GUI dependencies against the pure-UI allowlists."""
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
    dependencies = declared_dependencies(metadata, manifest_path)
    violations = dependency_violations(manifest_path, dependencies)
    violations.extend(manifest_override_violations(manifest_path))
    violations.extend(cargo_config_override_violations(manifest_path))
    if violations:
        for violation in violations:
            print(violation, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
