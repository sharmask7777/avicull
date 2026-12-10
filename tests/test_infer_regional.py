import json
import os
import sys

# Ensure repository root is on sys.path
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import pytest
import torch
from safetensors.torch import save_file

from scripts.infer import AvianInferenceEngine


@pytest.fixture
def mock_models_dir(tmp_path):
    """Create a temporary models directory with synthetic taxonomy, embeddings, and checklists."""
    models_dir = tmp_path / "models"
    models_dir.mkdir(parents=True, exist_ok=True)

    taxonomy = [
        {"taxon_id": "brakit1", "common_name": "Brahminy Kite", "folder_slug": "Brahminy_Kite"},
        {"taxon_id": "baleag", "common_name": "Bald Eagle", "folder_slug": "Bald_Eagle"},
        {"taxon_id": "blared1", "common_name": "Black Redstart", "folder_slug": "Black_Redstart"},
    ]
    with open(models_dir / "taxonomy.json", "w", encoding="utf-8") as f:
        json.dump(taxonomy, f)

    # Save synthetic 3-species embeddings
    synthetic_embeddings = torch.randn(len(taxonomy), 512, dtype=torch.float32)
    synthetic_embeddings /= synthetic_embeddings.norm(dim=-1, keepdim=True)
    safetensors_path = str(models_dir / "species_embeddings.safetensors")
    save_file({"embeddings": synthetic_embeddings}, safetensors_path)

    # Also save synthetic regional_checklists in models_dir as candidate
    checklists = {
        "IN-KA": ["brakit1"],
        "IN-LA": ["blared1"],
        "US-FL": ["baleag"],
    }
    with open(models_dir / "regional_checklists.json", "w", encoding="utf-8") as f:
        json.dump(checklists, f)

    return str(models_dir)


def test_regional_checklist_loading_and_tensor(mock_models_dir, monkeypatch):
    # Mock open_clip and YOLO to avoid heavy weights download in unit test
    class MockModel:
        visual = torch.nn.Identity()

    monkeypatch.setattr(
        "open_clip.create_model_and_transforms", lambda *a, **kw: (MockModel(), None, lambda x: x)
    )
    monkeypatch.setattr("scripts.infer.YOLO", lambda *a, **kw: None)

    engine = AvianInferenceEngine(models_dir=mock_models_dir)
    assert not hasattr(engine, "ladakh_prior"), "Ad-hoc ladakh_prior must be purged"
    assert not hasattr(engine, "build_regional_priors"), "build_regional_priors must be purged"
    assert "IN-KA" in engine.regional_checklists
    assert "IN-LA" in engine.regional_checklists
    assert "US-FL" in engine.regional_checklists

    # Test regional prior tensor generation
    ka_tensor = engine.get_regional_prior_tensor("IN-KA")
    assert ka_tensor is not None
    assert ka_tensor.shape[0] == len(engine.taxonomy)

    # Brahminy Kite (brakit1) should have multiplier 1.0
    brakit1_idx = next(i for i, sp in enumerate(engine.taxonomy) if sp["taxon_id"] == "brakit1")
    assert float(ka_tensor[brakit1_idx].item()) == pytest.approx(1.0)

    # Bald Eagle (baleag) should have multiplier 0.05 (soft bounded out-of-region penalty)
    baleag_idx = next(i for i, sp in enumerate(engine.taxonomy) if sp["taxon_id"] == "baleag")
    assert float(ka_tensor[baleag_idx].item()) == pytest.approx(0.05)

    # Non-existent region code
    none_tensor = engine.get_regional_prior_tensor("UNKNOWN-REGION")
    assert none_tensor is None

    # Empty region code
    empty_tensor = engine.get_regional_prior_tensor("")
    assert empty_tensor is None


@pytest.fixture
def mammal_models_dir(tmp_path):
    """Synthetic models dir whose IN-RJ checklist lacks Chinkara but includes Impala."""
    models_dir = tmp_path / "models"
    models_dir.mkdir(parents=True, exist_ok=True)
    taxonomy = [
        {
            "taxon_id": "mamm_chinkara1",
            "common_name": "Chinkara",
            "scientific_name": "Gazella bennettii",
            "category": "Mammalia",
            "folder_slug": "Chinkara",
        },
        {
            "taxon_id": "mamm_impala1",
            "common_name": "Impala",
            "scientific_name": "Aepyceros melampus",
            "category": "Mammalia",
            "folder_slug": "Impala",
        },
        {
            "taxon_id": "grown1",
            "common_name": "Scenery",
            "category": "Scenery",
            "folder_slug": "Scenery",
        },
    ]
    with open(models_dir / "taxonomy.json", "w", encoding="utf-8") as f:
        json.dump(taxonomy, f)
    embs = torch.randn(len(taxonomy), 512, dtype=torch.float32)
    embs /= embs.norm(dim=-1, keepdim=True)
    save_file({"embeddings": embs}, str(models_dir / "species_embeddings.safetensors"))
    with open(models_dir / "regional_checklists.json", "w", encoding="utf-8") as f:
        json.dump({"IN-RJ": ["mamm_impala1"]}, f)
    return str(models_dir)


def _patch_heavy(monkeypatch):
    class MockModel:
        visual = torch.nn.Identity()

    monkeypatch.setattr(
        "open_clip.create_model_and_transforms", lambda *a, **kw: (MockModel(), None, lambda x: x)
    )
    monkeypatch.setattr("scripts.infer.YOLO", lambda *a, **kw: None)


def test_region_cache_overlay_unions_mammals(mammal_models_dir, tmp_path, monkeypatch):
    """Dynamic cache dir must union into the static checklist and invalidate prior tensors."""

    _patch_heavy(monkeypatch)
    engine = AvianInferenceEngine(models_dir=mammal_models_dir)

    # Warm the tensor from the static checklist alone.
    static_tensor = engine.get_regional_prior_tensor("IN-RJ")
    chinkara_idx = next(
        i for i, sp in enumerate(engine.taxonomy) if sp["taxon_id"] == "mamm_chinkara1"
    )
    assert float(static_tensor[chinkara_idx].item()) == pytest.approx(0.05)

    cache_dir = tmp_path / "region_cache"
    cache_dir.mkdir()
    with open(cache_dir / "IN-RJ.json", "w", encoding="utf-8") as f:
        json.dump(
            {
                "region_code": "IN-RJ",
                "taxon_ids": ["mamm_chinkara1"],
                "source": "inat",
                "fetched_at_unix_secs": 1_700_000_000,
            },
            f,
        )
    with open(cache_dir / "ignored.txt", "w", encoding="utf-8") as f:
        f.write("not json")
    monkeypatch.setenv("AVICULL_REGION_CACHE_DIR", str(cache_dir))

    engine.load_regional_checklists()

    # Static IN-RJ has birds only; the overlay must contribute the mammal.
    assert "paisto1" in engine.regional_checklists["IN-RJ"]
    assert "mamm_chinkara1" in engine.regional_checklists["IN-RJ"]
    assert engine.regional_prior_tensors == {}

    tensor = engine.get_regional_prior_tensor("IN-RJ")
    impala_idx = next(i for i, sp in enumerate(engine.taxonomy) if sp["taxon_id"] == "mamm_impala1")
    assert float(tensor[chinkara_idx].item()) == pytest.approx(1.0)
    assert float(tensor[impala_idx].item()) == pytest.approx(0.05)


def test_region_cache_overlay_missing_dir_is_noop(mammal_models_dir, tmp_path, monkeypatch):
    _patch_heavy(monkeypatch)
    monkeypatch.setenv("AVICULL_REGION_CACHE_DIR", str(tmp_path / "absent"))
    engine = AvianInferenceEngine(models_dir=mammal_models_dir)
    assert "paisto1" in engine.regional_checklists["IN-RJ"]


def test_rank_category_predictions_applies_prior_to_mammals(mammal_models_dir, monkeypatch):
    """The prior gate must cover every biological category, including Mammalia."""
    from scripts.infer import AssetCategory

    _patch_heavy(monkeypatch)
    engine = AvianInferenceEngine(models_dir=mammal_models_dir)
    monkeypatch.setattr(
        engine,
        "get_regional_prior_tensor",
        lambda region: torch.tensor([1.0, 0.05, 1.0], dtype=torch.float32),
    )

    def tagged(category_arg):
        called = []

        def fake_prior(region):
            called.append(region)
            return torch.tensor([1.0, 0.05, 1.0], dtype=torch.float32, device=engine.device)

        engine.get_regional_prior_tensor = fake_prior
        emb = torch.zeros(1, 512, dtype=torch.float32, device=engine.device)
        engine._rank_category_predictions(emb, category_arg, 1.0, "IN-RJ")
        return bool(called)

    assert tagged(AssetCategory.MAMMALIA)
    assert tagged("Mammalia")
    assert not tagged(AssetCategory.SCENERY)
    assert not tagged(AssetCategory.NO_SUBJECT_DETECTED)
