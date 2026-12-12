"""Pure shared utilities and canonical domain contracts for avicull Python pipelines.

This module intentionally has zero ML runtime imports (no torch, open_clip,
ultralytics, PIL, numpy, or safetensors) so both lightweight data-prep scripts
and the embedded inference runtime can import it without heavy dependencies.

Category values mirror the Rust ``AssetCategory`` enum (``src/types.rs``)
exactly: ``Bird`` (singular), ``No_Subject_Detected``, plus the extensible
genre categories. ``Herpetofauna``/``Unknown`` map onto ``Reptilia`` /
``No_Subject_Detected`` respectively, matching the Rust ``from_slug`` rules.
"""

from __future__ import annotations

import hashlib
import re
from enum import Enum
from pathlib import Path
from types import MappingProxyType
from typing import Any


class AssetCategory(str, Enum):
    """Canonical asset categories aligned with Rust ``AssetCategory``."""

    BIRD = "Bird"
    MAMMALIA = "Mammalia"
    INSECTA = "Insecta"
    REPTILIA = "Reptilia"
    AMPHIBIA = "Amphibia"
    SCENERY = "Scenery"
    ARCHITECTURE = "Architecture"
    PORTRAIT = "Portrait"
    ABSTRACT = "Abstract"
    NO_SUBJECT_DETECTED = "No_Subject_Detected"


CANONICAL_CATEGORIES: tuple[str, ...] = tuple(c.value for c in AssetCategory)

CATEGORY_MAPPING: MappingProxyType[str, AssetCategory] = MappingProxyType(
    {
        "bird": AssetCategory.BIRD,
        "birds": AssetCategory.BIRD,
        "aves": AssetCategory.BIRD,
        "mammalia": AssetCategory.MAMMALIA,
        "mammal": AssetCategory.MAMMALIA,
        "mammals": AssetCategory.MAMMALIA,
        "insecta": AssetCategory.INSECTA,
        "insect": AssetCategory.INSECTA,
        "insects": AssetCategory.INSECTA,
        "reptilia": AssetCategory.REPTILIA,
        "reptile": AssetCategory.REPTILIA,
        "reptiles": AssetCategory.REPTILIA,
        "herpetofauna": AssetCategory.REPTILIA,
        "amphibia": AssetCategory.AMPHIBIA,
        "amphibian": AssetCategory.AMPHIBIA,
        "amphibians": AssetCategory.AMPHIBIA,
        "scenery": AssetCategory.SCENERY,
        "landscape": AssetCategory.SCENERY,
        "architecture": AssetCategory.ARCHITECTURE,
        "building": AssetCategory.ARCHITECTURE,
        "buildings": AssetCategory.ARCHITECTURE,
        "portrait": AssetCategory.PORTRAIT,
        "portraits": AssetCategory.PORTRAIT,
        "person": AssetCategory.PORTRAIT,
        "humans": AssetCategory.PORTRAIT,
        "human": AssetCategory.PORTRAIT,
        "abstract": AssetCategory.ABSTRACT,
        "blur": AssetCategory.ABSTRACT,
        "blurry": AssetCategory.ABSTRACT,
        "no_subject_detected": AssetCategory.NO_SUBJECT_DETECTED,
        "nosubjectdetected": AssetCategory.NO_SUBJECT_DETECTED,
        "no_bird_detected": AssetCategory.NO_SUBJECT_DETECTED,
        "nobirddetected": AssetCategory.NO_SUBJECT_DETECTED,
        "unknown": AssetCategory.NO_SUBJECT_DETECTED,
    }
)


def normalize_category(raw: str) -> str:
    """Normalize a raw category string to a canonical ``AssetCategory`` value.

    Args:
        raw: Raw category string (case-insensitive, may contain underscores/spaces).

    Returns:
        Canonical ``AssetCategory`` string value, defaulting to
        ``AssetCategory.NO_SUBJECT_DETECTED.value`` for unrecognized inputs.
    """
    key = raw.strip().lower().replace("-", "_").replace(" ", "_")
    mapped = CATEGORY_MAPPING.get(key)
    if mapped is not None:
        return mapped.value
    compact = key.replace("_", "")
    mapped_compact = CATEGORY_MAPPING.get(compact)
    if mapped_compact is not None:
        return mapped_compact.value
    return AssetCategory.NO_SUBJECT_DETECTED.value


def sanitize_species_slug(name: str) -> str:
    """Sanitize a species common name into a filesystem-safe folder slug.

    The slug rules mirror the Rust folder-slug sanitizer: non-alphanumeric
    runs collapse to ``_`` and edge underscores are stripped. Unlike
    ``build_taxonomy_embeddings.sanitize_species_slug`` (which preserves
    existing underscores and may return ``""``), the shared helper falls
    back to ``"Unknown"`` for empty results.

    Args:
        name: Human-readable species common name.

    Returns:
        Filesystem-safe slug with non-alphanumeric runs collapsed to underscores.
    """
    cleaned = re.sub(r"[^A-Za-z0-9]+", "_", name.strip())
    return cleaned.strip("_") or "Unknown"


def compute_sha256(path: Path | str) -> str:
    """Compute the hexadecimal SHA-256 digest of a file.

    Args:
        path: Path (or path-like string) to the file to hash.

    Returns:
        Lowercase hexadecimal SHA-256 digest string.
    """
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def build_artifact_manifest(directory: Path) -> dict[str, dict[str, Any]]:
    """Build a deterministic artifact manifest for a models directory.

    Args:
        directory: Directory whose regular files are hashed.

    Returns:
        Mapping of filename to ``{"sha256": ..., "bytes": ...}`` sorted by name,
        excluding ``manifest.json`` itself.
    """
    manifest: dict[str, dict[str, Any]] = {}
    for entry in sorted(directory.iterdir(), key=lambda p: p.name):
        if not entry.is_file() or entry.name == "manifest.json":
            continue
        manifest[entry.name] = {
            "sha256": compute_sha256(entry),
            "bytes": entry.stat().st_size,
        }
    return manifest
