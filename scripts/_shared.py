"""Pure shared utilities and canonical domain contracts for avicull Python pipelines.

This module intentionally has zero ML runtime imports (no torch, open_clip,
ultralytics, PIL, numpy, or safetensors) so both lightweight data-prep scripts
and the embedded inference runtime can import it without heavy dependencies.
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

    BIRDS = "Birds"
    MAMMALIA = "Mammalia"
    REPTILIA = "Reptilia"
    AMPHIBIA = "Amphibia"
    HUMAN = "Human"
    DOMESTIC = "Domestic"
    SCENERY = "Scenery"
    BLUR = "Blur"
    NO_SUBJECT_DETECTED = "NoSubjectDetected"


CANONICAL_CATEGORIES: tuple[str, ...] = tuple(c.value for c in AssetCategory)

CATEGORY_MAPPING: MappingProxyType[str, AssetCategory] = MappingProxyType(
    {
        "birds": AssetCategory.BIRDS,
        "bird": AssetCategory.BIRDS,
        "aves": AssetCategory.BIRDS,
        "mammalia": AssetCategory.MAMMALIA,
        "mammal": AssetCategory.MAMMALIA,
        "mammals": AssetCategory.MAMMALIA,
        "reptilia": AssetCategory.REPTILIA,
        "reptile": AssetCategory.REPTILIA,
        "reptiles": AssetCategory.REPTILIA,
        "amphibia": AssetCategory.AMPHIBIA,
        "amphibian": AssetCategory.AMPHIBIA,
        "amphibians": AssetCategory.AMPHIBIA,
        "herpetofauna": AssetCategory.REPTILIA,
        "human": AssetCategory.HUMAN,
        "humans": AssetCategory.HUMAN,
        "person": AssetCategory.HUMAN,
        "domestic": AssetCategory.DOMESTIC,
        "scenery": AssetCategory.SCENERY,
        "landscape": AssetCategory.SCENERY,
        "blur": AssetCategory.BLUR,
        "blurry": AssetCategory.BLUR,
        "nosubjectdetected": AssetCategory.NO_SUBJECT_DETECTED,
        "no_subject_detected": AssetCategory.NO_SUBJECT_DETECTED,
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

    Args:
        name: Human-readable species common name.

    Returns:
        Filesystem-safe slug with non-alphanumeric runs collapsed to underscores.
    """
    cleaned = re.sub(r"[^A-Za-z0-9]+", "_", name.strip())
    return cleaned.strip("_") or "Unknown"


def compute_sha256(path: Path) -> str:
    """Compute the hexadecimal SHA-256 digest of a file.

    Args:
        path: Path to the file to hash.

    Returns:
        Lowercase hexadecimal SHA-256 digest string.
    """
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def build_artifact_manifest(directory: Path) -> dict[str, dict[str, Any]]:
    """Build a deterministic SHA-256 + byte-size manifest for artifacts in ``directory``.

    Args:
        directory: Directory containing model/data artifacts.

    Returns:
        Mapping from relative filename to ``{"sha256": str, "bytes": int}``.
    """
    manifest: dict[str, dict[str, Any]] = {}
    for entry in sorted(directory.iterdir(), key=lambda p: p.name):
        if entry.is_file() and entry.name != "manifest.json":
            manifest[entry.name] = {
                "sha256": compute_sha256(entry),
                "bytes": entry.stat().st_size,
            }
    return manifest
