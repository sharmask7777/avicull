#!/usr/bin/env python3
"""Validate a rendered catalog (and an optional reclassification shadow) against SQLite.

This is the reusable form of the manual shadow-classification tally used to
validate PR #103 on a real archive:

1. **Catalog parity** (always): every bundle in ``manifest.sqlite`` must appear
   in the rendered ``catalog-data`` payload with the same category, routing
   tier, and confidence. Species are compared after taxonomy canonicalization
   (apostrophes/punctuation), and
   ``NoBirdDetected`` bundles may render the sentinel label while the database
   keeps the model's top-1 slug for provenance.
2. **Shadow parity** (``--shadow-db``): machine-derived rows must reproduce
   species/category/tier/review and confidence within ``--conf-tolerance``.
   Human-reviewed rows are reported separately and never counted as drift.

Read-only: the archive, catalog, and shadow database are opened read-only.

Exit codes: 0 pass, 1 input/parse error, 2 parity failure.

Examples:
    python scripts/validate_archive_parity.py --input /path/to/archive
    python scripts/validate_archive_parity.py \
        --input /path/to/archive --shadow-db /tmp/shadow.sqlite --json
"""

from __future__ import annotations

import argparse
import json
import re
import sqlite3
import sys
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from statistics import median

CATALOG_DIR = "avicull_catalog_files"
LEGACY_CATALOG_DIR = ".avicull"
MANIFEST_NAME = "manifest.sqlite"
CATALOG_NAME = "catalog.html"
NO_BIRD_TIER = "NoBirdDetected"
NO_SUBJECT_LABELS = frozenset({"_No_Bird_Detected", "_No_Subject_Detected"})
BUNDLE_QUERY = (
    "SELECT bundle_id, original_stem, assigned_species_slug, category, "
    "routing_tier, review_state, final_conf, is_user_override FROM bundles"
)


@dataclass(frozen=True)
class BundleRow:
    """One archive manifest row, limited to the parity-relevant columns."""

    bundle_id: str
    original_stem: str
    species: str
    category: str
    routing_tier: str
    review_state: str
    final_conf: float
    is_user_override: bool


@dataclass(frozen=True)
class Finding:
    """A single parity difference (machine rows only for shadow comparisons)."""

    scope: str
    bundle_id: str
    stem: str
    dimension: str
    expected: str
    actual: str


def normalize_species(value: str | None) -> str:
    """Normalize slug and display spellings to a comparable form.

    Mirrors the taxonomy's folder-slug canonicalization: lowercase, drop
    apostrophes (ASCII/curly), and collapse every non-alphanumeric run to a
    space. Unicode letters are preserved, so ``Rüppells_Bustard`` equals
    ``Rüppell's Bustard``. Verified against all 11,463 taxonomy rows.
    """
    text = (value or "").lower().replace("'", "").replace("\u2019", "")
    chars: list[str] = []
    for char in text:
        if char.isalnum():
            chars.append(char)
        elif not chars or chars[-1] != " ":
            chars.append(" ")
    return "".join(chars).strip()


def _resolve_manifest(archive: Path) -> Path:
    for dirname in (CATALOG_DIR, LEGACY_CATALOG_DIR):
        candidate = archive / dirname / MANIFEST_NAME
        if candidate.is_file():
            return candidate
    raise FileNotFoundError(f"manifest not found: expected {archive / CATALOG_DIR / MANIFEST_NAME}")


def load_manifest(db_path: Path) -> dict[str, BundleRow]:
    """Load parity-relevant bundle rows keyed by ``bundle_id``."""
    conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    try:
        rows: dict[str, BundleRow] = {}
        for raw in conn.execute(BUNDLE_QUERY):
            row = BundleRow(
                bundle_id=str(raw[0]),
                original_stem=str(raw[1]),
                species=str(raw[2]),
                category=str(raw[3]),
                routing_tier=str(raw[4]),
                review_state=str(raw[5]),
                final_conf=float(raw[6] or 0.0),
                is_user_override=bool(raw[7]),
            )
            rows[row.bundle_id] = row
        if not rows:
            raise ValueError(f"no bundles found in {db_path}")
        return rows
    finally:
        conn.close()


def load_catalog_payload(html_path: Path) -> list[dict[str, object]]:
    """Extract the embedded ``catalog-data`` JSON items from the rendered HTML."""
    raw = html_path.read_text(encoding="utf-8")
    match = re.search(r'<script id="catalog-data"[^>]*>(.*?)</script>', raw, re.S)
    if not match:
        raise ValueError(f"catalog-data script block not found in {html_path}")
    payload = json.loads(match.group(1))
    items = payload.get("items")
    if not isinstance(items, list):
        raise TypeError(f"catalog payload in {html_path} has no items list")
    return items


def category_for_parity(row: BundleRow) -> str:
    """Return the tier-authoritative category for parity comparisons.

    ``resolve_category_for_decision`` makes ``NoBirdDetected`` dominate the
    stored category, and pre-migration archives may still hold the model's
    top-1 category (e.g. ``Bird``) for those rows until the manifest is next
    opened writable. Comparing the derived value avoids false alarms while
    still failing when the rendered payload uses the stale category.
    """
    return "No_Subject_Detected" if row.routing_tier == NO_BIRD_TIER else row.category


def parse_confidence(value: object) -> float | None:
    """Return a numeric confidence, or ``None`` when absent/mistyped."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value)


def _fmt_conf(value: float) -> str:
    return f"{value:.6f}"


def _catalog_findings(rows: dict[str, BundleRow], items: list[dict[str, object]]) -> list[Finding]:
    by_id = {str(item.get("id")): item for item in items}
    findings: list[Finding] = []
    for bundle_id, count in Counter(str(item.get("id")) for item in items).items():
        if count > 1:
            findings.append(
                Finding("catalog", bundle_id, bundle_id, "id_duplicate", "1", str(count))
            )
    for missing in sorted(set(rows) - set(by_id)):
        findings.append(
            Finding(
                "catalog", missing, rows[missing].original_stem, "id_missing", missing, "missing"
            )
        )
    for extra in sorted(set(by_id) - set(rows)):
        findings.append(
            Finding(
                "catalog",
                extra,
                str(by_id[extra].get("original_stem", "")),
                "id_extra",
                "missing",
                extra,
            )
        )
    for bundle_id in sorted(set(rows) & set(by_id)):
        findings.extend(_catalog_item_findings(rows[bundle_id], by_id[bundle_id]))
    return findings


def _catalog_item_findings(row: BundleRow, item: dict[str, object]) -> list[Finding]:
    findings: list[Finding] = []
    expected_category = category_for_parity(row)
    if str(item.get("category")) != expected_category:
        findings.append(
            Finding(
                "catalog",
                row.bundle_id,
                row.original_stem,
                "category",
                expected_category,
                str(item.get("category")),
            )
        )
    if str(item.get("routing_tier")) != row.routing_tier:
        findings.append(
            Finding(
                "catalog",
                row.bundle_id,
                row.original_stem,
                "tier",
                row.routing_tier,
                str(item.get("routing_tier")),
            )
        )
    conf = parse_confidence(item.get("confidence"))
    if conf is None:
        findings.append(
            Finding(
                "catalog",
                row.bundle_id,
                row.original_stem,
                "confidence",
                _fmt_conf(row.final_conf),
                "missing",
            )
        )
    elif abs(conf - row.final_conf) > 1e-6:
        findings.append(
            Finding(
                "catalog",
                row.bundle_id,
                row.original_stem,
                "confidence",
                _fmt_conf(row.final_conf),
                _fmt_conf(conf),
            )
        )
    if not _species_matches(row, str(item.get("assigned_species") or "")):
        findings.append(
            Finding(
                "catalog",
                row.bundle_id,
                row.original_stem,
                "species",
                row.species,
                str(item.get("assigned_species")),
            )
        )
    return findings


def _species_matches(row: BundleRow, rendered: str) -> bool:
    if normalize_species(rendered) == normalize_species(row.species):
        return True
    # The renderer projects NoBirdDetected onto the sentinel label regardless of
    # the stored model slug; both spellings are expected.
    return row.routing_tier == NO_BIRD_TIER and rendered in NO_SUBJECT_LABELS


def compare_catalog(rows: dict[str, BundleRow], items: list[dict[str, object]]) -> list[Finding]:
    """Return all catalog-vs-manifest parity findings."""
    return _catalog_findings(rows, items)


def _machine_differs(base: BundleRow, shadow: BundleRow, tolerance: float) -> bool:
    return (
        normalize_species(base.species) != normalize_species(shadow.species)
        or category_for_parity(base) != category_for_parity(shadow)
        or base.routing_tier != shadow.routing_tier
        or base.review_state != shadow.review_state
        or abs(base.final_conf - shadow.final_conf) > tolerance
    )


def _shadow_item_findings(base: BundleRow, shadow: BundleRow, tolerance: float) -> list[Finding]:
    findings: list[Finding] = []
    for dimension, expected, actual in (
        ("species", normalize_species(base.species), normalize_species(shadow.species)),
        ("category", category_for_parity(base), category_for_parity(shadow)),
        ("tier", base.routing_tier, shadow.routing_tier),
        ("review", base.review_state, shadow.review_state),
    ):
        if expected != actual:
            findings.append(
                Finding("shadow", base.bundle_id, base.original_stem, dimension, expected, actual)
            )
    if abs(base.final_conf - shadow.final_conf) > tolerance:
        findings.append(
            Finding(
                "shadow",
                base.bundle_id,
                base.original_stem,
                "confidence",
                _fmt_conf(base.final_conf),
                _fmt_conf(shadow.final_conf),
            )
        )
    return findings


def compare_shadow(
    rows: dict[str, BundleRow],
    shadow: dict[str, BundleRow],
    conf_tolerance: float = 0.02,
) -> list[Finding]:
    """Return machine-row drift between the archive and a shadow reclassification."""
    findings: list[Finding] = []
    for missing in sorted(set(rows) - set(shadow)):
        findings.append(
            Finding(
                "shadow", missing, rows[missing].original_stem, "id_missing", missing, "missing"
            )
        )
    for extra in sorted(set(shadow) - set(rows)):
        findings.append(
            Finding("shadow", extra, shadow[extra].original_stem, "id_extra", "missing", extra)
        )
    for bundle_id in sorted(set(rows) & set(shadow)):
        if rows[bundle_id].is_user_override:
            continue
        findings.extend(_shadow_item_findings(rows[bundle_id], shadow[bundle_id], conf_tolerance))
    return findings


def _human_difference_count(
    rows: dict[str, BundleRow], shadow: dict[str, BundleRow], tolerance: float
) -> int:
    return sum(
        1
        for bundle_id, row in rows.items()
        if row.is_user_override
        and bundle_id in shadow
        and _machine_differs(row, shadow[bundle_id], tolerance)
    )


def _confidence_deltas(rows: dict[str, BundleRow], shadow: dict[str, BundleRow]) -> list[float]:
    return sorted(
        abs(row.final_conf - shadow[bundle_id].final_conf)
        for bundle_id, row in rows.items()
        if bundle_id in shadow
    )


def _shadow_summary(
    rows: dict[str, BundleRow], shadow: dict[str, BundleRow], tolerance: float
) -> dict[str, object]:
    deltas = _confidence_deltas(rows, shadow)
    return {
        "rows": len(shadow),
        "machine_findings": [f.__dict__ for f in compare_shadow(rows, shadow, tolerance)],
        "human_overrides": sum(1 for r in rows.values() if r.is_user_override),
        "human_differences": _human_difference_count(rows, shadow, tolerance),
        "conf_max_delta": round(deltas[-1], 6) if deltas else 0.0,
        "conf_median_delta": round(median(deltas), 6) if deltas else 0.0,
        "conf_tolerance": tolerance,
    }


def build_report(
    rows: dict[str, BundleRow],
    items: list[dict[str, object]],
    shadow: dict[str, BundleRow] | None = None,
    conf_tolerance: float = 0.02,
) -> dict[str, object]:
    """Assemble the machine-readable parity report."""
    catalog_findings = compare_catalog(rows, items)
    report: dict[str, object] = {
        "archive": {
            "bundles": len(rows),
            "human_overrides": sum(1 for r in rows.values() if r.is_user_override),
        },
        "catalog": {
            "items": len(items),
            "findings": [f.__dict__ for f in catalog_findings],
            "ok": not catalog_findings,
        },
        "shadow": None,
        "ok": not catalog_findings,
    }
    if shadow is not None:
        summary = _shadow_summary(rows, shadow, conf_tolerance)
        report["shadow"] = summary
        report["ok"] = report["ok"] and not summary["machine_findings"]
    return report


def _print_text(report: dict[str, object]) -> None:
    archive = report["archive"]
    catalog = report["catalog"]
    assert isinstance(archive, dict) and isinstance(catalog, dict)
    print(f"Archive bundles: {archive['bundles']} (human overrides: {archive['human_overrides']})")
    print(f"Catalog items: {catalog['items']}")
    _print_findings("Catalog findings", catalog["findings"])
    shadow = report.get("shadow")
    if isinstance(shadow, dict):
        print(
            "Shadow rows: {rows}  machine findings: {machine}  "
            "human overrides: {overrides} (diverged: {differs})".format(
                rows=shadow["rows"],
                machine=len(shadow["machine_findings"]),
                overrides=shadow["human_overrides"],
                differs=shadow["human_differences"],
            )
        )
        print(
            f"Confidence deltas: max {shadow['conf_max_delta']}  "
            f"median {shadow['conf_median_delta']}  "
            f"tolerance {shadow['conf_tolerance']}"
        )
        _print_findings("Shadow machine findings", shadow["machine_findings"])
    print("PARITY OK" if report["ok"] else "PARITY FAILED")


def _print_findings(title: str, findings: object) -> None:
    assert isinstance(findings, list)
    print(f"{title}: {len(findings)}")
    for raw in findings:
        assert isinstance(raw, dict)
        print(
            "  {stem} [{dimension}] expected={expected!r} actual={actual!r}".format(
                stem=raw["stem"],
                dimension=raw["dimension"],
                expected=raw["expected"],
                actual=raw["actual"],
            )
        )


def _parse_args(argv: Sequence[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--input", default=".", help="archive directory (default: current directory)"
    )
    parser.add_argument(
        "--catalog-html", default=None, help="rendered catalog (default: <input>/catalog.html)"
    )
    parser.add_argument(
        "--shadow-db", default=None, help="optional reclassification shadow manifest"
    )
    parser.add_argument(
        "--conf-tolerance",
        type=float,
        default=0.02,
        help="allowed absolute confidence delta for machine rows (default: 0.02)",
    )
    parser.add_argument("--json", action="store_true", help="emit the machine-readable report")
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    """Run the parity validation; returns the process exit code."""
    args = _parse_args(argv)
    archive = Path(args.input)
    try:
        manifest = _resolve_manifest(archive)
        catalog_html = Path(args.catalog_html) if args.catalog_html else archive / CATALOG_NAME
        if not catalog_html.is_file():
            raise FileNotFoundError(f"catalog not found: {catalog_html}")
        shadow_path = Path(args.shadow_db) if args.shadow_db else None
        if shadow_path is not None and not shadow_path.is_file():
            raise FileNotFoundError(f"shadow manifest not found: {shadow_path}")
        rows = load_manifest(manifest)
        items = load_catalog_payload(catalog_html)
        shadow = load_manifest(shadow_path) if shadow_path is not None else None
    except (FileNotFoundError, ValueError, sqlite3.Error, json.JSONDecodeError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    report = build_report(rows, items, shadow, args.conf_tolerance)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text(report)
    return 0 if report["ok"] else 2


if __name__ == "__main__":
    sys.exit(main())
