"""Tests for ``scripts/validate_archive_parity.py``.

The harness is the durable form of the ad-hoc shadow-validation tally used
during PR #103 (Ranthambore 2026): compare a rendered catalog and an optional
reclassification shadow against the archive manifest, per bundle, and separate
machine drift from expected human overrides.
"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

from scripts.validate_archive_parity import (
    BundleRow,
    Finding,
    compare_catalog,
    compare_shadow,
    load_catalog_payload,
    load_manifest,
    main,
    normalize_species,
)

BUNDLE_COLUMNS = (
    "bundle_id, original_stem, assigned_species_slug, category, routing_tier, "
    "review_state, final_conf, is_user_override"
)


def _archive_paths(root: Path) -> tuple[Path, Path]:
    return root / "avicull_catalog_files" / "manifest.sqlite", root / "catalog.html"


def _write_manifest(path: Path, rows: list[tuple[object, ...]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(path)
    try:
        conn.execute(
            "CREATE TABLE bundles ("
            "bundle_id TEXT PRIMARY KEY, original_stem TEXT NOT NULL, "
            "assigned_species_slug TEXT NOT NULL, category TEXT NOT NULL, "
            "routing_tier TEXT NOT NULL, review_state TEXT NOT NULL, "
            "final_conf REAL NOT NULL, is_user_override INTEGER NOT NULL)"
        )
        conn.executemany(
            f"INSERT INTO bundles ({BUNDLE_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            rows,
        )
        conn.commit()
    finally:
        conn.close()


def _write_catalog(path: Path, items: list[dict[str, object]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps({"items": items})
    script = f'<script id="catalog-data" type="application/json">{payload}</script>'
    path.write_text(f"<html><body>{script}</body></html>", encoding="utf-8")


def _row(
    bundle_id: str, stem: str, species: str, category: str, tier: str, **extra: object
) -> tuple[object, ...]:
    return (
        bundle_id,
        stem,
        species,
        category,
        tier,
        str(extra.get("review", "none")),
        float(extra.get("conf", 0.9)),  # type: ignore[arg-type]
        int(extra.get("override", 0)),  # type: ignore[arg-type]
    )


def _item(bundle_id: str, species: str, category: str, tier: str, conf: float) -> dict[str, object]:
    return {
        "id": bundle_id,
        "assigned_species": species,
        "category": category,
        "routing_tier": tier,
        "confidence": conf,
    }


def test_normalize_species_unifies_slug_and_display_forms() -> None:
    assert normalize_species("Black-winged_Stilt") == normalize_species("Black winged Stilt")
    assert normalize_species("Brown_Fish_Owl") == normalize_species("Brown Fish-Owl")
    # Taxonomy canonicalization drops apostrophes and collapses punctuation;
    # both forms occur in real manifests (folder_slug vs common_name).
    assert normalize_species("Stellers_Eider") == normalize_species("Steller's Eider")
    assert normalize_species("Rüppells_Bustard") == normalize_species("Rüppell's Bustard")
    assert normalize_species(None) == ""


def test_normalize_species_matches_taxonomy_folder_slugs() -> None:
    taxonomy_path = Path(__file__).resolve().parent.parent / "data" / "taxonomy.json"
    taxonomy = json.loads(taxonomy_path.read_text(encoding="utf-8"))
    checked = 0
    for entry in taxonomy:
        if not isinstance(entry, dict):
            continue
        common = entry.get("common_name")
        slug = entry.get("folder_slug")
        if common and slug:
            assert normalize_species(str(common)) == normalize_species(str(slug)), (
                f"taxonomy canonicalization drift: {common!r} vs {slug!r}"
            )
            checked += 1
    assert checked > 10_000, f"expected the full taxonomy sweep, checked {checked}"


def test_clean_catalog_passes(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(
        db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.97)]
    )
    _write_catalog(html, [_item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.97)])

    rows = load_manifest(db)
    items = load_catalog_payload(html)
    assert compare_catalog(rows, items) == []
    assert main(["--input", str(tmp_path)]) == 0


def test_catalog_mismatch_is_a_parity_failure(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(
        db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.97)]
    )
    _write_catalog(html, [_item("b1", "House Sparrow", "Mammalia", "ConfirmedSpecies", 0.5)])

    findings = compare_catalog(load_manifest(db), load_catalog_payload(html))
    assert {(f.dimension, f.expected, f.actual) for f in findings} == {
        ("category", "Bird", "Mammalia"),
        ("confidence", "0.970000", "0.500000"),
    }
    assert main(["--input", str(tmp_path)]) == 2
    assert "PARITY FAILED" in capsys.readouterr().out


@pytest.mark.parametrize("sentinel", ["_No_Bird_Detected", "_No_Subject_Detected"])
def test_catalog_tolerates_no_bird_sentinel_projection(tmp_path: Path, sentinel: str) -> None:
    db, html = _archive_paths(tmp_path)
    # DB keeps the model top-1 slug for provenance; the renderer projects the
    # NoBirdDetected tier onto one of the two documented sentinel labels.
    _write_manifest(
        db,
        [_row("b1", "IMG_1", "Spotted_Owlet", "No_Subject_Detected", "NoBirdDetected", conf=0.999)],
    )
    _write_catalog(html, [_item("b1", sentinel, "No_Subject_Detected", "NoBirdDetected", 0.999)])
    assert compare_catalog(load_manifest(db), load_catalog_payload(html)) == []


def test_catalog_tolerates_display_hyphenation(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "Brown_Fish_Owl", "Bird", "ConfirmedSpecies")])
    _write_catalog(html, [_item("b1", "Brown Fish-Owl", "Bird", "ConfirmedSpecies", 0.9)])
    assert compare_catalog(load_manifest(db), load_catalog_payload(html)) == []


def test_catalog_flags_missing_and_extra_items(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    _write_catalog(html, [_item("b2", "House Sparrow", "Bird", "ConfirmedSpecies", 0.9)])
    dims = {f.dimension for f in compare_catalog(load_manifest(db), load_catalog_payload(html))}
    assert dims == {"id_missing", "id_extra"}


def test_shadow_machine_drift_fails(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    shadow = tmp_path / "shadow.sqlite"
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    _write_manifest(shadow, [_row("b1", "IMG_1", "House_Crow", "Bird", "ConfirmedSpecies")])
    _write_catalog(html, [_item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.9)])
    assert main(["--input", str(tmp_path), "--shadow-db", str(shadow)]) == 2


def test_shadow_human_override_divergence_is_tolerated() -> None:
    base = {
        "b1": _structured_row(
            "b1",
            "IMG_1",
            "Spotted_Owlet",
            "Bird",
            "ConfirmedSpecies",
            review="human_corrected",
            override=1,
        )
    }
    shadow = {"b1": _structured_row("b1", "IMG_1", "Indian_Peafowl", "Bird", "NeedsReview")}
    assert compare_shadow(base, shadow) == []


def test_shadow_confidence_tolerance() -> None:
    base = {
        "b1": _structured_row(
            "b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.999
        )
    }
    within = {
        "b1": _structured_row(
            "b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.985
        )
    }
    beyond = {
        "b1": _structured_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.95)
    }
    assert compare_shadow(base, within) == []
    findings = compare_shadow(base, beyond)
    assert [f.dimension for f in findings] == ["confidence"]


def test_shadow_reports_human_vs_machine_summary(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    shadow = tmp_path / "shadow.sqlite"
    base_rows = [
        _row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.97),
        _row(
            "b2",
            "IMG_2",
            "Spotted_Owlet",
            "Bird",
            "ConfirmedSpecies",
            review="human_corrected",
            override=1,
        ),
    ]
    shadow_rows = [
        _row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.96),
        _row("b2", "IMG_2", "Indian_Peafowl", "Bird", "NeedsReview"),
    ]
    _write_manifest(db, base_rows)
    _write_manifest(shadow, shadow_rows)
    _write_catalog(
        html,
        [
            _item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.97),
            _item("b2", "Spotted Owlet", "Bird", "ConfirmedSpecies", 0.9),
        ],
    )
    assert main(["--input", str(tmp_path), "--shadow-db", str(shadow), "--json"]) == 0


def test_missing_inputs_exit_one(tmp_path: Path) -> None:
    assert main(["--input", str(tmp_path)]) == 1
    assert main(["--input", "/nonexistent/archive"]) == 1


def test_non_list_payload_exits_one_without_traceback(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    html.write_text(
        '<script id="catalog-data" type="application/json">{"items": {}}</script>',
        encoding="utf-8",
    )
    assert main(["--input", str(tmp_path)]) == 1
    assert "ERROR:" in capsys.readouterr().err


def test_missing_catalog_html_exits_one(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    db, _ = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    assert main(["--input", str(tmp_path)]) == 1
    assert "catalog not found" in capsys.readouterr().err


def test_catalog_payload_missing_script_tag_errors(tmp_path: Path) -> None:
    html = tmp_path / "catalog.html"
    html.write_text("<html></html>", encoding="utf-8")
    with pytest.raises(ValueError, match="catalog-data"):
        load_catalog_payload(html)


def _structured_row(
    bundle_id: str,
    stem: str,
    species: str,
    category: str,
    tier: str,
    **extra: object,
) -> BundleRow:
    return BundleRow(
        bundle_id=bundle_id,
        original_stem=stem,
        species=species,
        category=category,
        routing_tier=tier,
        review_state=str(extra.get("review", "none")),
        final_conf=float(extra.get("conf", 0.9)),  # type: ignore[arg-type]
        is_user_override=bool(extra.get("override", 0)),
    )


def test_finding_dataclass_is_hashable() -> None:
    finding = Finding("catalog", "b1", "IMG_1", "category", "Bird", "Mammalia")
    assert finding in {finding}


def test_empty_manifest_and_non_list_payload_raise(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [])
    with pytest.raises(ValueError, match="no bundles"):
        load_manifest(db)
    html.write_text(
        '<script id="catalog-data" type="application/json">{"items": {}}</script>',
        encoding="utf-8",
    )
    with pytest.raises(TypeError, match="items list"):
        load_catalog_payload(html)


def test_catalog_flags_tier_and_species_mismatches(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    _write_catalog(html, [_item("b1", "House Crow", "Bird", "NeedsReview", 0.9)])
    dims = {f.dimension for f in compare_catalog(load_manifest(db), load_catalog_payload(html))}
    assert dims == {"tier", "species"}


def test_shadow_flags_missing_and_extra_ids() -> None:
    base = {"b1": _structured_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")}
    shadow = {"b2": _structured_row("b2", "IMG_2", "House_Sparrow", "Bird", "ConfirmedSpecies")}
    dims = {f.dimension for f in compare_shadow(base, shadow)}
    assert dims == {"id_missing", "id_extra"}


def test_text_output_lists_findings_and_shadow_summary(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db, html = _archive_paths(tmp_path)
    shadow = tmp_path / "shadow.sqlite"
    _write_manifest(
        db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.97)]
    )
    _write_manifest(
        shadow, [_row("b1", "IMG_1", "House_Crow", "Bird", "ConfirmedSpecies", conf=0.5)]
    )
    _write_catalog(html, [_item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.9)])
    assert main(["--input", str(tmp_path), "--shadow-db", str(shadow)]) == 2
    out = capsys.readouterr().out
    assert "Catalog findings: 1" in out and "Shadow machine findings: 2" in out
    assert "PARITY FAILED" in out


def test_legacy_and_explicit_catalog_paths(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db = tmp_path / ".avicull" / "manifest.sqlite"
    html = tmp_path / "custom.html"
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    _write_catalog(html, [_item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.9)])
    assert main(["--input", str(tmp_path), "--catalog-html", str(html)]) == 0
    assert "PARITY OK" in capsys.readouterr().out


def test_parse_confidence_is_strict() -> None:
    from scripts.validate_archive_parity import parse_confidence

    assert parse_confidence(0.5) == 0.5
    assert parse_confidence(1) == 1.0
    assert parse_confidence(True) is None
    assert parse_confidence("0.5") is None
    assert parse_confidence(None) is None


def test_catalog_flags_missing_or_mistyped_confidence(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(
        db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies", conf=0.0)]
    )
    _write_catalog(
        html,
        [
            {
                "id": "b1",
                "assigned_species": "House Sparrow",
                "category": "Bird",
                "routing_tier": "ConfirmedSpecies",
            }
        ],
    )
    findings = compare_catalog(load_manifest(db), load_catalog_payload(html))
    assert [(f.dimension, f.actual) for f in findings] == [("confidence", "missing")]


def test_catalog_flags_duplicate_ids(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    item = _item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.9)
    _write_catalog(html, [item, dict(item)])
    dims = {f.dimension for f in compare_catalog(load_manifest(db), load_catalog_payload(html))}
    assert "id_duplicate" in dims


def test_shadow_species_uses_taxonomy_normalization() -> None:
    base = {"b1": _structured_row("b1", "IMG_1", "Stellers_Eider", "Bird", "ConfirmedSpecies")}
    shadow = {"b1": _structured_row("b1", "IMG_1", "Steller's Eider", "Bird", "ConfirmedSpecies")}
    assert compare_shadow(base, shadow) == []


def test_missing_shadow_db_exits_one(tmp_path: Path) -> None:
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "House_Sparrow", "Bird", "ConfirmedSpecies")])
    _write_catalog(html, [_item("b1", "House Sparrow", "Bird", "ConfirmedSpecies", 0.9)])
    assert main(["--input", str(tmp_path), "--shadow-db", str(tmp_path / "nope.sqlite")]) == 1


def test_stale_pre_migration_category_is_compared_tier_authoritatively(tmp_path: Path) -> None:
    # Archives rendered before the tier-aware reconciliation may still store
    # category='Bird' for a NoBirdDetected row; the tier is authoritative.
    db, html = _archive_paths(tmp_path)
    _write_manifest(db, [_row("b1", "IMG_1", "Spotted_Owlet", "Bird", "NoBirdDetected")])
    _write_catalog(
        html, [_item("b1", "_No_Bird_Detected", "No_Subject_Detected", "NoBirdDetected", 0.9)]
    )
    assert compare_catalog(load_manifest(db), load_catalog_payload(html)) == []

    _write_catalog(html, [_item("b1", "_No_Bird_Detected", "Bird", "NoBirdDetected", 0.9)])
    dims = {f.dimension for f in compare_catalog(load_manifest(db), load_catalog_payload(html))}
    assert dims == {"category"}


def test_shadow_compares_category_tier_authoritatively() -> None:
    base = {"b1": _structured_row("b1", "IMG_1", "Spotted_Owlet", "Bird", "NoBirdDetected")}
    shadow = {
        "b1": _structured_row(
            "b1", "IMG_1", "Spotted_Owlet", "No_Subject_Detected", "NoBirdDetected"
        )
    }
    assert compare_shadow(base, shadow) == []
