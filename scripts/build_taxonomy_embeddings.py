#!/usr/bin/env python3
"""Downloads Cornell eBird global bird taxonomy (11,167 species) and multi-taxa categories
(Mammalia, Insecta, Scenery), and computes precomputed normalized text embeddings
using BioCLIP (imageomics/bioclip) on Apple Silicon MPS/GPU.

Saves:
- models/taxonomy.json
- models/species_embeddings.safetensors
- models/manifest.json
"""

from __future__ import annotations

import hashlib
import json
import logging
import os
import re
import sys
import urllib.request
import warnings
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, TypeVar

# Suppress noisy Hugging Face Hub unauthenticated warnings
warnings.filterwarnings("ignore")
os.environ["HF_HUB_DISABLE_SYMLINKS_WARNING"] = "1"
os.environ["HF_HUB_VERBOSITY"] = "error"
os.environ["TRANSFORMERS_VERBOSITY"] = "error"

if TYPE_CHECKING:
    import torch

T = TypeVar("T")

try:
    from scripts._shared import CANONICAL_CATEGORIES as _shared_cats
    from scripts._shared import CATEGORY_MAPPING as _shared_mapping
    from scripts._shared import normalize_category as _shared_normalize
except ImportError:  # standalone script execution (scripts/ on sys.path)
    import importlib as _importlib

    _shared_module = _importlib.import_module("_shared")
    _shared_cats = _shared_module.CANONICAL_CATEGORIES
    _shared_mapping = _shared_module.CATEGORY_MAPPING
    _shared_normalize = _shared_module.normalize_category

# Single source of truth: scripts/_shared.py (mirrors Rust AssetCategory).
# Local names retained for backwards-compatible imports.
CANONICAL_CATEGORIES: tuple[str, ...] = _shared_cats
CATEGORY_MAPPING: dict[str, str] = {key: member.value for key, member in _shared_mapping.items()}

CATEGORY_PROMPT_NOUNS: dict[str, str] = {
    "Bird": "bird",
    "Mammalia": "mammal",
    "Insecta": "insect",
    "Reptilia": "reptile",
    "Amphibia": "amphibian",
    "Scenery": "scenery",
    "Architecture": "building",
    "Portrait": "portrait",
    "Abstract": "abstract texture",
}


def normalize_category(category: str) -> str:
    """Normalize a category string to canonical singular form.

    Delegates to ``scripts._shared.normalize_category``; unrecognized inputs
    normalize to ``No_Subject_Detected`` there, and the taxonomy loader maps
    that sentinel to the entry default category (see ``load_curated_entries``).
    """
    cleaned = category.strip()
    if cleaned in CANONICAL_CATEGORIES:
        return cleaned
    normalized = _shared_normalize(cleaned)
    return normalized if normalized in CANONICAL_CATEGORIES else cleaned


@dataclass(frozen=True)
class TaxonomyEntry:
    """Immutable representation of a taxonomy record across biological and photographic domains.

    Attributes:
        species_code: Unique alphanumeric taxon identifier (e.g. 'brakit1', 'mamm_mal_sq1').
        scientific_name: Binomial scientific nomenclature (e.g. 'Ratufa indica').
        common_name: English common vernacular name (e.g. 'Malabar Giant Squirrel').
        category: Singular taxonomic/genre category ('Bird', 'Mammalia', 'Insecta', 'Scenery').
        aliases: Alternative common vernacular or subspecies names.
    """

    species_code: str
    scientific_name: str
    common_name: str
    category: str = "Bird"
    aliases: tuple[str, ...] = ()

    @property
    def folder_slug(self) -> str:
        """Sanitized folder-friendly name slug derived from the common name."""
        return sanitize_species_slug(self.common_name)

    def to_dict(self) -> dict[str, Any]:
        """Convert entry into serializable dictionary format for taxonomy.json."""
        record: dict[str, Any] = {
            "taxon_id": self.species_code,
            "category": self.category,
            "common_name": self.common_name,
            "folder_slug": self.folder_slug,
            "scientific_name": self.scientific_name,
        }
        if self.aliases:
            record["aliases"] = list(self.aliases)
        return record


def generate_taxonomy_prompt(entry: TaxonomyEntry) -> str:
    """Generate category-specific BioCLIP visual text prompt for a taxonomy record.

    Examples:
        - Bird: 'a photo of a Brahminy Kite (Haliastur indus), a type of bird.'
        - Mammalia: 'a photo of a Malabar Giant Squirrel (Ratufa indica), a type of mammal.'
        - Insecta: 'a photo of a Malabar Banded Peacock (Papilio buddha), a type of insect.'
        - Scenery: 'a photo of a Mountain Landscape, a type of scenery.'
        - Architecture: 'a photo of a Modern Urban Skyscraper, a type of building.'
    """
    category_noun = CATEGORY_PROMPT_NOUNS.get(entry.category, entry.category.lower())
    if entry.scientific_name:
        return (
            f"a photo of a {entry.common_name} ({entry.scientific_name}), "
            f"a type of {category_noun}."
        )
    return f"a photo of a {entry.common_name}, a type of {category_noun}."


def generate_prompt(entry: TaxonomyEntry) -> str:
    """Backward-compatible alias for generate_taxonomy_prompt."""
    return generate_taxonomy_prompt(entry)


def format_prompt(entry: TaxonomyEntry) -> str:
    """Backward-compatible alias for generate_taxonomy_prompt."""
    return generate_taxonomy_prompt(entry)


def sanitize_species_slug(name: str) -> str:
    """Sanitize a common name for directory naming.

    Taxonomy-specific semantics (intentionally distinct from
    ``scripts._shared.sanitize_species_slug``): preserves existing
    underscores/word characters and may return ``""`` for punctuation-only
    names, matching the historical folder slugs in ``taxonomy.json``.
    New code should prefer the shared helper.
    """
    cleaned = re.sub(r"[^\w\s-]", "", name)
    cleaned = re.sub(r"[\s-]+", "_", cleaned)
    return cleaned.strip("_")


def sanitize_slug(name: str) -> str:
    """Backward-compatible alias for sanitize_species_slug."""
    return sanitize_species_slug(name)


def parse_taxonomy_records(
    raw_records: Sequence[dict[str, Any]],
    default_category: str = "Bird",
) -> tuple[TaxonomyEntry, ...]:
    """Parse and validate raw taxonomy API dictionaries into immutable TaxonomyEntry records.

    Supports Cornell eBird API responses, IUCN/iNaturalist multi-taxa entries, and curated
    photographic categories (Bird, Mammalia, Insecta, Scenery).
    """
    entries: list[TaxonomyEntry] = []
    seen_codes: set[str] = set()
    skip_ebird_categories = {"slash", "spuh", "hybrid", "issf", "domestic", "form"}

    for item in raw_records:
        raw_cat = item.get("category")
        if isinstance(raw_cat, str) and raw_cat in skip_ebird_categories:
            continue

        sp_code = item.get("speciesCode") or item.get("taxon_id") or item.get("species_code")
        com_name = item.get("comName") or item.get("common_name")
        sci_name = item.get("sciName") or item.get("scientific_name") or ""

        if not sp_code or not isinstance(sp_code, str):
            continue
        if not com_name or not isinstance(com_name, str):
            continue

        clean_code = sp_code.strip()
        if not clean_code or clean_code in seen_codes:
            continue

        seen_codes.add(clean_code)

        if raw_cat == "species" or raw_cat is None:
            resolved_category = default_category
        elif isinstance(raw_cat, str):
            norm_cat = normalize_category(raw_cat)
            # normalize_category delegates to _shared, whose sentinel for
            # unrecognized eBird buckets (species/intergrade/slash-adjacent)
            # is No_Subject_Detected; the taxonomy default (Bird) applies.
            if norm_cat == "No_Subject_Detected" or norm_cat not in CANONICAL_CATEGORIES:
                resolved_category = default_category
            else:
                resolved_category = norm_cat
        else:
            resolved_category = default_category

        aliases = tuple(item.get("aliases", ()))
        entries.append(
            TaxonomyEntry(
                species_code=clean_code,
                scientific_name=sci_name.strip() if isinstance(sci_name, str) else "",
                common_name=com_name.strip(),
                category=resolved_category,
                aliases=aliases,
            )
        )

    return tuple(entries)


# Curated representative multi-taxa records for open-set classification
def load_curated_multi_taxa() -> list[dict[str, Any]]:
    """Load curated multi-taxa records from data/curated_multi_taxa.json or script directory."""
    from pathlib import Path

    script_dir = Path(__file__).resolve().parent
    candidates = (
        script_dir.parent / "data" / "curated_multi_taxa.json",
        script_dir / "curated_multi_taxa.json",
    )
    for curated_path in candidates:
        if curated_path.is_file():
            with curated_path.open(encoding="utf-8") as handle:
                data: list[dict[str, Any]] = json.load(handle)
            return data
    checked = ", ".join(str(path) for path in candidates)
    raise FileNotFoundError(f"curated_multi_taxa.json not found; checked: {checked}")


def load_curated_non_avian_taxa() -> tuple[TaxonomyEntry, ...]:
    """Return curated representative non-avian records (Mammalia, Insecta, Scenery)."""
    return parse_taxonomy_records(load_curated_multi_taxa())


def chunk_sequence(seq: Sequence[T], chunk_size: int) -> tuple[tuple[T, ...], ...]:
    """Partition a sequence into contiguous immutable chunk tuples of maximum size chunk_size."""
    if chunk_size <= 0:
        raise ValueError(f"chunk_size must be positive, got {chunk_size}")
    if not seq:
        return ()
    return tuple(tuple(seq[i : i + chunk_size]) for i in range(0, len(seq), chunk_size))


def compute_taxonomy_checksum(entries: Sequence[TaxonomyEntry]) -> str:
    """Compute a deterministic SHA256 checksum across sorted taxonomy entries."""
    h = hashlib.sha256()
    for entry in entries:
        token = (
            f"{entry.species_code}|{entry.category}|{entry.scientific_name}|{entry.common_name}\n"
        )
        h.update(token.encode("utf-8"))
    return h.hexdigest()


def compute_sha256(filepath: str) -> str:
    """Compute hex-encoded SHA-256 digest of a local file on disk."""
    h = hashlib.sha256()
    with open(filepath, "rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
    return h.hexdigest()


def fetch_ebird_taxonomy() -> tuple[TaxonomyEntry, ...]:
    """Fetch global eBird taxonomy via Cornell API and parse into TaxonomyEntry records."""
    url = "https://api.ebird.org/v2/ref/taxonomy/ebird?fmt=json"
    logging.info(f"Fetching global eBird taxonomy from {url}...")
    req = urllib.request.Request(url, headers={"User-Agent": "avicull/1.0"})
    with urllib.request.urlopen(req, timeout=30) as resp:
        data = json.load(resp)

    entries = parse_taxonomy_records(data)
    logging.info(f"Loaded {len(entries)} valid avian species.")
    return entries


def fetch_multi_taxa_taxonomy(
    fetch_ebird_fn: Callable[[], Sequence[TaxonomyEntry]] = fetch_ebird_taxonomy,
    include_curated: bool = True,
) -> tuple[TaxonomyEntry, ...]:
    """Fetch global eBird taxonomy and merge with non-avian taxa (Mammalia, Insecta, Scenery)."""
    avian_entries = fetch_ebird_fn()
    if not include_curated:
        return tuple(avian_entries)

    non_avian_entries = load_curated_non_avian_taxa()
    seen_codes = {e.species_code for e in avian_entries}
    merged: list[TaxonomyEntry] = list(avian_entries)
    for entry in non_avian_entries:
        if entry.species_code not in seen_codes:
            seen_codes.add(entry.species_code)
            merged.append(entry)
    return tuple(merged)


def compute_species_embeddings(
    entries: Sequence[TaxonomyEntry],
    model: Any,
    tokenizer: Any,
    device: str,
    batch_size: int = 256,
) -> torch.Tensor:
    """Compute normalized visual text embeddings using BioCLIP for taxonomy entries."""
    import torch

    prompts = [generate_taxonomy_prompt(entry) for entry in entries]

    all_embeddings: list[torch.Tensor] = []
    chunks = chunk_sequence(prompts, batch_size)

    with torch.no_grad():
        for i, batch in enumerate(chunks):
            tokens = tokenizer(list(batch)).to(device)
            emb = model.encode_text(tokens)
            emb /= emb.norm(dim=-1, keepdim=True)
            all_embeddings.append(emb.cpu())
            processed_count = min((i + 1) * batch_size, len(prompts))
            pct = (processed_count * 100) // len(prompts) if len(prompts) > 0 else 100
            msg = (
                f"[models] BioCLIP embedding progress: {processed_count}/{len(prompts)} ({pct}%)..."
            )
            print(msg, file=sys.stderr, flush=True)

    if not all_embeddings:
        return torch.empty((0, 512), dtype=torch.float32)

    return torch.cat(all_embeddings, dim=0).float()


def build_manifest(models_dir: str) -> dict[str, dict[str, Any]]:
    """Build sha256 checksum and file size manifest dictionary for a models directory."""
    manifest = {}
    for fname in sorted(os.listdir(models_dir)):
        p = os.path.join(models_dir, fname)
        if os.path.isfile(p) and fname != "manifest.json":
            manifest[fname] = {
                "size_bytes": os.path.getsize(p),
                "sha256": compute_sha256(p),
            }
    return manifest


def build_taxonomy_pipeline(
    models_dir: str,
    fetch_taxonomy_fn: Any = fetch_multi_taxa_taxonomy,
    compute_embeddings_fn: Any = None,
    copy_yolo_fn: Any = None,
) -> dict[str, Any]:
    """Execute complete taxonomy and embedding pipeline, writing artifacts into models_dir."""
    from safetensors.torch import save_file

    os.makedirs(models_dir, exist_ok=True)
    print(
        "[models] Fetching global bird taxonomy & multi-taxa categories...",
        file=sys.stderr,
        flush=True,
    )
    entries = fetch_taxonomy_fn()
    print(f"[models] Loaded {len(entries)} taxa records.", file=sys.stderr, flush=True)

    taxonomy_dicts = [entry.to_dict() for entry in entries]
    taxonomy_path = os.path.join(models_dir, "taxonomy.json")
    with open(taxonomy_path, "w", encoding="utf-8") as f:
        json.dump(taxonomy_dicts, f, indent=2)

    safetensors_path = os.path.join(models_dir, "species_embeddings.safetensors")
    if compute_embeddings_fn is not None:
        embeddings_tensor = compute_embeddings_fn(entries)
    else:
        import open_clip
        import torch

        device = "mps" if torch.backends.mps.is_available() else "cpu"
        print(f"[models] Initializing BioCLIP on {device.upper()}...", file=sys.stderr, flush=True)
        model, _, _ = open_clip.create_model_and_transforms("hf-hub:imageomics/bioclip")
        tokenizer = open_clip.get_tokenizer("hf-hub:imageomics/bioclip")
        model.to(device).eval()
        embeddings_tensor = compute_species_embeddings(
            entries=entries,
            model=model,
            tokenizer=tokenizer,
            device=device,
            batch_size=256,
        )

    print(f"[models] Saving embeddings to '{safetensors_path}'...", file=sys.stderr, flush=True)
    save_file({"embeddings": embeddings_tensor}, safetensors_path)

    if copy_yolo_fn is not None:
        copy_yolo_fn(models_dir)
    else:
        from ultralytics import YOLO

        yolo_target = os.path.abspath(os.path.join(models_dir, "yolo11n.pt"))
        if not os.path.exists(yolo_target):
            print("[models] Initializing YOLO11 detector weights...", file=sys.stderr, flush=True)
            YOLO(yolo_target)

    manifest = build_manifest(models_dir)
    manifest_path = os.path.join(models_dir, "manifest.json")
    with open(manifest_path, "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=2)

    print(
        f"[models] Verified {len(manifest)} model artifacts in '{models_dir}'.",
        file=sys.stderr,
        flush=True,
    )

    return manifest


def main() -> None:
    models_dir = sys.argv[1] if len(sys.argv) > 1 else "models"
    build_taxonomy_pipeline(models_dir)
    print("Done!")


if __name__ == "__main__":
    main()
