import json
import os
import sys
from typing import Any

# Ensure repository root is on sys.path
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import pytest
import torch
from PIL import Image
from safetensors.torch import save_file

from scripts.infer import (
    AssetCategory,
    AvianInferenceEngine,
)


def test_guardrail_us_wa_checklist_contains_pileated_woodpecker():
    """Guardrail invariant: US-WA checklist MUST contain native Pileated Woodpecker (pilwoo)

    and other common Pacific Northwest avifauna.
    """
    checklists_path = os.path.join(
        os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
        "data",
        "regional_checklists.json",
    )
    with open(checklists_path, encoding="utf-8") as f:
        checklists = json.load(f)

    assert "US-WA" in checklists, "US-WA must be in regional_checklists.json"
    wa_species = set(checklists["US-WA"])

    # Pileated Woodpecker (pilwoo) is a permanent breeding resident of WA state
    assert "pilwoo" in wa_species, (
        "Pileated Woodpecker (pilwoo) must be in US-WA checklist! "
        "Missing native species causes severe 1000x penalty distortions."
    )
    # Varied Thrush (varthr) is a native Pacific Northwest thrush
    assert "varthr" in wa_species, "Varied Thrush (varthr) must be in US-WA checklist"
    # American Robin (amerob)
    assert "amerob" in wa_species, "American Robin (amerob) must be in US-WA checklist"
    # Great Blue Heron (grbher3)
    assert "grbher3" in wa_species, "Great Blue Heron (grbher3) must be in US-WA checklist"


def test_guardrail_prior_bounded_penalty_ratio(tmp_path, monkeypatch):
    """Guardrail invariant: Regional prior penalty must be bounded.

    An out-of-region species (e.g. captive zoo Toucan or rare vagrant) with strong visual
    evidence (prob >= 0.20) must NOT be suppressed by a 1000x penalty in favor of a
    0.001 noise candidate.
    """
    models_dir = tmp_path / "models"
    models_dir.mkdir(parents=True, exist_ok=True)

    taxonomy = [
        {
            "taxon_id": "brnpel",
            "common_name": "Brown Pelican",
            "folder_slug": "Brown_Pelican",
            "category": "Bird",
        },
        {
            "taxon_id": "toctou1",
            "common_name": "Toco Toucan",
            "folder_slug": "Toco_Toucan",
            "category": "Bird",
        },
    ]
    with open(models_dir / "taxonomy.json", "w", encoding="utf-8") as f:
        json.dump(taxonomy, f)

    # 2 synthetic embeddings
    embs = torch.randn(len(taxonomy), 512, dtype=torch.float32)
    embs /= embs.norm(dim=-1, keepdim=True)
    save_file({"embeddings": embs}, str(models_dir / "species_embeddings.safetensors"))

    # US-WA checklist has Brown Pelican (brnpel), but NOT Toucan (toctou1)
    checklists = {"US-WA": ["brnpel"]}
    with open(models_dir / "regional_checklists.json", "w", encoding="utf-8") as f:
        json.dump(checklists, f)

    class MockModel:
        visual = torch.nn.Identity()

    monkeypatch.setattr(
        "open_clip.create_model_and_transforms", lambda *a, **kw: (MockModel(), None, lambda x: x)
    )
    monkeypatch.setattr("scripts.infer.YOLO", lambda *a, **kw: None)

    engine = AvianInferenceEngine(models_dir=str(models_dir))

    # Check prior tensor: Out-of-region penalty must NOT be as harsh as 0.001 (1000x)
    wa_prior = engine.get_regional_prior_tensor("US-WA")
    assert wa_prior is not None
    pelican_prior = float(wa_prior[0].item())
    toucan_prior = float(wa_prior[1].item())

    assert pelican_prior == pytest.approx(1.0)
    # The penalty ratio should be soft (e.g. >= 0.05 or 0.10, NOT 0.001)
    assert toucan_prior >= 0.02, (
        f"Out-of-region prior penalty too harsh ({toucan_prior}); "
        "must be >= 0.02 to avoid crushing captive/vagrant birds"
    )


def test_guardrail_visual_relevance_floor_rejects_noise_crops(tmp_path, monkeypatch):
    """Guardrail invariant: When a crop's peak cosine similarity against all species

    is below the visual relevance floor (< 0.29), it must NOT be classified as a confirmed bird!
    It must be rejected to No_Subject_Detected or natural scenery genres.
    """
    models_dir = tmp_path / "models"
    models_dir.mkdir(parents=True, exist_ok=True)

    taxonomy = [
        {
            "taxon_id": "goleag",
            "common_name": "Golden Eagle",
            "folder_slug": "Golden_Eagle",
            "category": "Bird",
        },
    ]
    with open(models_dir / "taxonomy.json", "w", encoding="utf-8") as f:
        json.dump(taxonomy, f)

    # 1 synthetic embedding
    embs = torch.randn(len(taxonomy), 512, dtype=torch.float32)
    embs /= embs.norm(dim=-1, keepdim=True)
    save_file({"embeddings": embs}, str(models_dir / "species_embeddings.safetensors"))

    checklists = {"US-WA": ["goleag"]}
    with open(models_dir / "regional_checklists.json", "w", encoding="utf-8") as f:
        json.dump(checklists, f)

    class MockVisual(torch.nn.Module):
        def forward(self, x):
            # Return an embedding that is orthogonal to the species embedding (sim ~ 0.0)
            # This simulates a background noise crop (statue, waterfall, foliage)
            out = torch.randn(x.shape[0], 512, device=x.device)
            # Make orthogonal
            out = out - (out @ embs.to(x.device).T) * embs.to(x.device)
            return out / out.norm(dim=-1, keepdim=True)

    class MockModel:
        visual = MockVisual()

    monkeypatch.setattr(
        "open_clip.create_model_and_transforms",
        lambda *a, **kw: (MockModel(), None, lambda img: torch.zeros(3, 224, 224)),
    )

    class MockBox:
        def __init__(self):
            self.cls = torch.tensor([14.0])  # bird
            self.conf = torch.tensor([0.27])  # weak false positive
            self.xyxy = torch.tensor([[10.0, 10.0, 100.0, 100.0]])

    class MockResult:
        def __init__(self):
            self.boxes = [MockBox()]

    class MockYOLO:
        def __call__(self, img, **kw):
            return [MockResult()]

    monkeypatch.setattr("scripts.infer.YOLO", lambda *a, **kw: MockYOLO())

    engine = AvianInferenceEngine(models_dir=str(models_dir))

    from PIL import Image as _PilImage  # keep line below exact

    img_path = tmp_path / "statue.jpg"
    _PilImage.new("RGB", (200, 200), color=(128, 128, 128)).save(img_path)

    res = engine.process_image(str(img_path), min_detect=0.25, region_code="US-WA")

    # Guardrail Invariant: A noise crop with near-zero similarity to any species
    # must be rejected and NEVER classified as a confirmed bird!
    valid_rejections = (
        AssetCategory.NO_SUBJECT_DETECTED.value,
        AssetCategory.UNKNOWN.value,
        "No_Subject_Detected",
    )
    assert res["category"] in valid_rejections, (
        f"Expected rejection, but got category '{res['category']}' "
        f"and slug '{res['assigned_species_slug']}'"
    )
    assert res["assigned_species_slug"] in ("_No_Subject_Detected", "Unknown")


def _build_dominance_engine(tmp_path, monkeypatch, *, checklist, visual):
    """Shared synthetic engine for the dominance pair below.

    Index 0 Brown Pelican (in US-WA), index 1 Toco Toucan (out of US-WA),
    indices 2-4 filler species. ``visual`` is the MockVisual embedding row.
    """
    models_dir = tmp_path / "models"
    models_dir.mkdir(parents=True, exist_ok=True)

    taxonomy = [
        {
            "taxon_id": "brnpel",
            "common_name": "Brown Pelican",
            "folder_slug": "Brown_Pelican",
            "category": "Bird",
        },
        {
            "taxon_id": "toctou1",
            "common_name": "Toco_Toucan",
            "folder_slug": "Toco_Toucan",
            "category": "Bird",
        },
        {
            "taxon_id": "sp3",
            "common_name": "Species 3",
            "folder_slug": "Species_3",
            "category": "Bird",
        },
        {
            "taxon_id": "sp4",
            "common_name": "Species 4",
            "folder_slug": "Species_4",
            "category": "Bird",
        },
        {
            "taxon_id": "sp5",
            "common_name": "Species 5",
            "folder_slug": "Species_5",
            "category": "Bird",
        },
    ]
    with open(models_dir / "taxonomy.json", "w", encoding="utf-8") as f:
        json.dump(taxonomy, f)

    embs = torch.zeros(5, 512, dtype=torch.float32)
    for i in range(5):
        embs[i, i] = 1.0
    save_file({"embeddings": embs}, str(models_dir / "species_embeddings.safetensors"))

    with open(models_dir / "regional_checklists.json", "w", encoding="utf-8") as f:
        json.dump({"US-WA": checklist}, f)

    class MockVisual(torch.nn.Module):
        def forward(self, x):
            v = torch.zeros(x.shape[0], 512, device=x.device)
            for idx, val in enumerate(visual):
                v[:, idx] = val
            return v / v.norm(dim=-1, keepdim=True)

    class MockModel:
        visual = MockVisual()

    monkeypatch.setattr(
        "open_clip.create_model_and_transforms",
        lambda *a, **kw: (MockModel(), None, lambda img: torch.zeros(3, 224, 224)),
    )

    class MockBox:
        def __init__(self):
            self.cls = torch.tensor([14.0])
            self.conf = torch.tensor([0.85])
            self.xyxy = torch.tensor([[10.0, 10.0, 100.0, 100.0]])

    class MockResult:
        def __init__(self):
            self.boxes = [MockBox()]

    class MockYOLO:
        def __call__(self, img, **kw):
            return [MockResult()]

    monkeypatch.setattr("scripts.infer.YOLO", lambda *a, **kw: MockYOLO())

    engine = AvianInferenceEngine(models_dir=str(models_dir))
    # The engine prefers the repo's bundled data/regional_checklists.json over
    # models_dir; pin the synthetic checklist + invalidate cached tensors so
    # the dominance fixture is hermetic regardless of cwd/order.
    engine.regional_checklists["US-WA"] = set(checklist)
    engine.regional_prior_tensors.pop("US-WA", None)

    from PIL import Image

    img_path = tmp_path / "bird.jpg"
    Image.new("RGB", (200, 200), color=(100, 100, 100)).save(img_path)
    return engine, img_path


# Visual dominance fixture: Toucan (idx1) sim 0.350 vs Pelican/others 0.336.
# After L2 normalisation in _evaluate_detected_crop the softmax gives Toucan
# ~0.50 and Pelican ~0.124. With the soft 0.05 prior Toucan scores 0.025 and
# Pelican 0.124, i.e. Pelican wins 5x unless dominance rescues Toucan — but
# dominance may only boost a taxon already proven locally present.
_OUT_VISUAL = [0.336, 0.350, 0.336, 0.336, 0.336]


def test_guardrail_visual_dominance_does_not_resurrect_absent_taxon(tmp_path, monkeypatch):
    """Out-of-region top-1 (Toucan, vis ~0.50) must NOT win over the in-region
    Pelican via the dominance override: the override is restricted to taxa
    already proven locally present (prior >= 0.99). The 0.74-vis Western
    Capercaillie over IN-RJ is the motivating regression (spec §Goals).
    """
    engine, img_path = _build_dominance_engine(
        tmp_path, monkeypatch, checklist=["brnpel"], visual=_OUT_VISUAL
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="US-WA")
    assert res["category"] == "Bird"
    assert res["assigned_species_slug"] == "Brown_Pelican", (
        "Absent taxon must not be resurrected by visual dominance; "
        f"got '{res['assigned_species_slug']}'"
    )
    top = res["top_predictions"][0]
    assert top["taxon_id"] == "brnpel"
    assert top["geo_prior"] == pytest.approx(1.0)
    toucan = next(p for p in res["top_predictions"] if p["taxon_id"] == "toctou1")
    assert toucan["geo_prior"] == pytest.approx(0.05)


def test_guardrail_visual_dominance_boosts_in_region_top1(tmp_path, monkeypatch):
    """Same visual evidence, but Toucan is now in the US-WA checklist: dominance
    (prior already 1.0) leaves the in-region top-1 winning — the only case the
    override may act on.
    """
    engine, img_path = _build_dominance_engine(
        tmp_path, monkeypatch, checklist=["brnpel", "toctou1"], visual=_OUT_VISUAL
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="US-WA")
    assert res["category"] == "Bird"
    assert res["assigned_species_slug"] == "Toco_Toucan", (
        f"Expected Toco_Toucan, but got '{res['assigned_species_slug']}'!"
    )


def _setup_guardrail_engine(
    tmp_path: Any,
    monkeypatch: Any,
    spec: dict[str, Any],
) -> tuple[AvianInferenceEngine, Any]:
    taxonomy = spec["taxonomy"]
    embs = spec.get("embs")
    if embs is None:
        embs = torch.zeros(len(taxonomy), 512, dtype=torch.float32)
        for i in range(len(taxonomy)):
            embs[i, i] = 1.0

    models_dir = tmp_path / "models"
    models_dir.mkdir(parents=True, exist_ok=True)
    with open(models_dir / "taxonomy.json", "w", encoding="utf-8") as f:
        json.dump(taxonomy, f)
    save_file({"embeddings": embs}, str(models_dir / "species_embeddings.safetensors"))
    with open(models_dir / "regional_checklists.json", "w", encoding="utf-8") as f:
        json.dump(spec["checklists"], f)

    normed_query = (spec["query"] / spec["query"].norm()).clone()

    class MockVisual(torch.nn.Module):
        def forward(self, x):
            return normed_query.unsqueeze(0).expand(x.shape[0], -1).to(x.device)

    class MockModel:
        visual = MockVisual()

    monkeypatch.setattr(
        "open_clip.create_model_and_transforms",
        lambda *a, **kw: (MockModel(), None, lambda img: torch.zeros(3, 224, 224)),
    )

    class MockBox:
        def __init__(self):
            self.cls = torch.tensor([float(spec["yolo_cls_id"])])
            self.conf = torch.tensor([float(spec["yolo_conf"])])
            self.xyxy = torch.tensor([[10.0, 10.0, 100.0, 100.0]])

    class MockResult:
        def __init__(self):
            self.boxes = [MockBox()]

    class MockYOLO:
        def __call__(self, img, **kw):
            return [MockResult()]

    monkeypatch.setattr("scripts.infer.YOLO", lambda *a, **kw: MockYOLO())
    img_path = tmp_path / spec.get("filename", "sample.jpg")
    Image.new("RGB", (200, 200), color=spec.get("color", (90, 90, 90))).save(img_path)
    return AvianInferenceEngine(models_dir=str(models_dir)), img_path


def test_guardrail_coco_mammal_detection_allows_reptilia_when_visual_evidence_leads(
    tmp_path, monkeypatch
):
    """COCO lacks reptile classes; YOLO mammal boxes on crocodiles must route to Reptilia."""
    taxonomy = [
        {
            "taxon_id": "mamm_hippo1",
            "common_name": "Hippopotamus",
            "folder_slug": "Hippopotamus",
            "scientific_name": "Hippopotamus amphibius",
            "category": "Mammalia",
        },
        {
            "taxon_id": "mamm_eur_otter1",
            "common_name": "Eurasian Otter",
            "folder_slug": "Eurasian_Otter",
            "scientific_name": "Lutra lutra",
            "category": "Mammalia",
        },
        {
            "taxon_id": "rept_mugger_croc",
            "common_name": "Mugger Crocodile",
            "folder_slug": "Mugger_Crocodile",
            "scientific_name": "Crocodylus palustris",
            "category": "Reptilia",
        },
    ]
    query = torch.zeros(512, dtype=torch.float32)
    query[2] = 0.30  # Mugger Crocodile leads
    query[0] = 0.26  # Hippopotamus trails
    query[1] = 0.22
    query[3] = 0.89

    engine, img_path = _setup_guardrail_engine(
        tmp_path,
        monkeypatch,
        {
            "taxonomy": taxonomy,
            "checklists": {"IN-RJ": ["rept_mugger_croc"]},
            "query": query,
            "yolo_cls_id": 21,
            "yolo_conf": 0.68,
            "filename": "croc.jpg",
        },
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="IN-RJ")
    assert res["category"] == "Reptilia"
    assert res["assigned_species_slug"] == "Mugger_Crocodile"


def test_guardrail_coco_mammal_detection_allows_in_region_reptilia_over_out_of_region_mammal(
    tmp_path, monkeypatch
):
    """Weak COCO mammal box where out-of-region Hippo slightly edges native Mugger Crocodile."""
    taxonomy = [
        {
            "taxon_id": "mamm_hippo1",
            "common_name": "Hippopotamus",
            "folder_slug": "Hippopotamus",
            "scientific_name": "Hippopotamus amphibius",
            "category": "Mammalia",
        },
        {
            "taxon_id": "mamm_chital1",
            "common_name": "Chital",
            "folder_slug": "Chital",
            "scientific_name": "Axis axis",
            "category": "Mammalia",
        },
        {
            "taxon_id": "rept_mugger_croc",
            "common_name": "Mugger Crocodile",
            "folder_slug": "Mugger_Crocodile",
            "scientific_name": "Crocodylus palustris",
            "category": "Reptilia",
        },
    ]
    query = torch.zeros(512, dtype=torch.float32)
    query[0] = 0.271  # Hippopotamus (out of region)
    query[2] = 0.265  # Mugger Crocodile (in region)
    query[1] = 0.245  # Chital (best in-region mammal, trails croc by 0.020)
    query[3] = 0.89

    engine, img_path = _setup_guardrail_engine(
        tmp_path,
        monkeypatch,
        {
            "taxonomy": taxonomy,
            "checklists": {"IN-RJ": ["mamm_chital1", "rept_mugger_croc"]},
            "query": query,
            "yolo_cls_id": 17,
            "yolo_conf": 0.28,
            "filename": "croc_water.jpg",
        },
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="IN-RJ")
    assert res["category"] == "Reptilia"
    assert res["assigned_species_slug"] == "Mugger_Crocodile"


def test_guardrail_coco_mammal_regional_reptilia_does_not_hijack_captive_mammal(
    tmp_path, monkeypatch
):
    """Out-of-region zoo mammal with strong visual score must not yield to weak local reptile."""
    taxonomy = [
        {
            "taxon_id": "mamm_hippo1",
            "common_name": "Hippopotamus",
            "folder_slug": "Hippopotamus",
            "scientific_name": "Hippopotamus amphibius",
            "category": "Mammalia",
        },
        {
            "taxon_id": "mamm_chital1",
            "common_name": "Chital",
            "folder_slug": "Chital",
            "scientific_name": "Axis axis",
            "category": "Mammalia",
        },
        {
            "taxon_id": "rept_mugger_croc",
            "common_name": "Mugger Crocodile",
            "folder_slug": "Mugger_Crocodile",
            "scientific_name": "Crocodylus palustris",
            "category": "Reptilia",
        },
    ]
    query = torch.zeros(512, dtype=torch.float32)
    query[0] = 0.38  # Strong zoo Hippopotamus
    query[2] = 0.22  # Weak local Mugger Crocodile (0.16 behind)
    query[1] = 0.20  # Chital
    query[3] = 0.87

    engine, img_path = _setup_guardrail_engine(
        tmp_path,
        monkeypatch,
        {
            "taxonomy": taxonomy,
            "checklists": {"IN-RJ": ["mamm_chital1", "rept_mugger_croc"]},
            "query": query,
            "yolo_cls_id": 21,
            "yolo_conf": 0.85,
            "filename": "zoo_hippo.jpg",
        },
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="IN-RJ")
    assert res["category"] == "Mammalia"
    assert res["assigned_species_slug"] == "Hippopotamus"


def test_guardrail_congener_in_region_beats_lookalike_sister_species(tmp_path, monkeypatch):
    """Out-of-region sister species (African Sacred Ibis) must not override native congener."""
    taxonomy = [
        {
            "taxon_id": "blhibi1",
            "common_name": "Black-headed Ibis",
            "folder_slug": "Black_headed_Ibis",
            "scientific_name": "Threskiornis melanocephalus",
            "category": "Bird",
        },
        {
            "taxon_id": "sacibi2",
            "common_name": "African Sacred Ibis",
            "folder_slug": "African_Sacred_Ibis",
            "scientific_name": "Threskiornis aethiopicus",
            "category": "Bird",
        },
        {
            "taxon_id": "sacibi3",
            "common_name": "Malagasy Sacred Ibis",
            "folder_slug": "Malagasy_Sacred_Ibis",
            "scientific_name": "Threskiornis bernieri",
            "category": "Bird",
        },
        {
            "taxon_id": "whiibi",
            "common_name": "White Ibis",
            "folder_slug": "White_Ibis",
            "scientific_name": "Eudocimus albus",
            "category": "Bird",
        },
    ]
    # Reproduce exact real-embedding cosine margins (d_cos ~ 0.032 => ~25x visual ratio)
    query = torch.zeros(512, dtype=torch.float32)
    query[1] = 0.3010  # African Sacred Ibis (~0.48 visual_prob)
    query[2] = 0.2969  # Malagasy Sacred Ibis (~0.32 visual_prob)
    query[3] = 0.2813  # White Ibis
    query[0] = 0.2688  # Black-headed Ibis (~0.019 visual_prob, in IN-RJ)
    query[4] = 0.810

    engine, img_path = _setup_guardrail_engine(
        tmp_path,
        monkeypatch,
        {
            "taxonomy": taxonomy,
            "checklists": {"IN-RJ": ["blhibi1"]},
            "query": query,
            "yolo_cls_id": 14,
            "yolo_conf": 0.94,
            "filename": "ibis.jpg",
            "color": (220, 220, 220),
        },
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="IN-RJ")
    assert res["category"] == "Bird"
    assert res["assigned_species_slug"] == "Black_headed_Ibis"


def test_guardrail_regional_prior_filters_out_of_region_mammalia_when_region_has_mammals(
    tmp_path, monkeypatch
):
    """Regions listing native Mammalia must apply checklists to Mammalia predictions too."""
    taxonomy = [
        {
            "taxon_id": "mamm_am_black_bear1",
            "common_name": "American Black Bear",
            "folder_slug": "American_Black_Bear",
            "scientific_name": "Ursus americanus",
            "category": "Mammalia",
        },
        {
            "taxon_id": "mamm_sloth_bear1",
            "common_name": "Sloth Bear",
            "folder_slug": "Sloth_Bear",
            "scientific_name": "Melursus ursinus",
            "category": "Mammalia",
        },
    ]
    query = torch.zeros(512, dtype=torch.float32)
    query[0] = 0.308  # American Black Bear slightly higher raw similarity
    query[1] = 0.296  # Native Sloth Bear
    query[2] = 0.903

    engine, img_path = _setup_guardrail_engine(
        tmp_path,
        monkeypatch,
        {
            "taxonomy": taxonomy,
            "checklists": {"IN-RJ": ["mamm_sloth_bear1"]},
            "query": query,
            "yolo_cls_id": 21,
            "yolo_conf": 0.75,
            "filename": "sloth_bear.jpg",
            "color": (40, 40, 40),
        },
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="IN-RJ")
    assert res["category"] == "Mammalia"
    assert res["assigned_species_slug"] == "Sloth_Bear"


def test_guardrail_visual_dominance_overrides_prior_for_captive_or_vagrant(tmp_path, monkeypatch):
    """Superseded expectation (spec correction, not a silent weakening):

    The original guardrail asserted an out-of-region Toucan in US-WA must win via
    visual dominance. The dynamic-region-cache spec restricts dominance to taxa
    proven locally present (prior >= 0.99), because the unguarded override
    resurrects absent taxa (Western Capercaillie vis 0.74 over IN-RJ). This test
    now pins the spec behaviour: the in-region Pelican wins and the Toucan keeps
    the soft 0.05 penalty; the in-region rescue case is covered by
    ``test_guardrail_visual_dominance_boosts_in_region_top1`` above.
    """
    engine, img_path = _build_dominance_engine(
        tmp_path, monkeypatch, checklist=["brnpel"], visual=_OUT_VISUAL
    )
    res = engine.process_image(str(img_path), min_detect=0.25, region_code="US-WA")
    assert res["category"] == "Bird"
    assert res["assigned_species_slug"] == "Brown_Pelican"
    toucan = next(p for p in res["top_predictions"] if p["taxon_id"] == "toctou1")
    assert toucan["geo_prior"] == pytest.approx(0.05)
    assert toucan["visual_prob"] > 0.4


def test_refine_multi_detection_crop_prefers_higher_relevance_box():
    """When YOLO returns a large stump/background box and a smaller bird box,
    _refine_multi_detection_crop must pick the crop with higher BioCLIP peak similarity.
    """
    from PIL import Image

    from scripts.infer import AvianInferenceEngine

    engine = AvianInferenceEngine.__new__(AvianInferenceEngine)
    img = Image.new("RGB", (1000, 1000), color=(120, 120, 120))
    stump_crop = Image.new("RGB", (400, 400), color=(100, 80, 60))

    detections = [
        {"class_id": 14, "confidence": 0.85, "bbox_xyxy": [100.0, 100.0, 700.0, 700.0]},
        {"class_id": 14, "confidence": 0.76, "bbox_xyxy": [50.0, 50.0, 150.0, 150.0]},
    ]

    def fake_eval(cand_crop, _cand_conf):
        if cand_crop.size[0] < 200:
            sims = torch.tensor([[0.10, 0.45]])
            return cand_crop, torch.zeros((1, 512)), sims
        sims = torch.tensor([[0.28, 0.12]])
        return cand_crop, torch.zeros((1, 512)), sims

    engine._evaluate_detected_crop = fake_eval

    # Case 1: primary crop passed relevance floor, but smaller box has much higher peak_sim
    chosen_crop, chosen_conf, _, chosen_sims = engine._refine_multi_detection_crop(
        img,
        (stump_crop, 0.85, torch.zeros((1, 512)), torch.tensor([[0.28, 0.12]])),
        detections,
        min_detect=0.25,
    )
    assert chosen_conf == pytest.approx(0.76)
    assert float(chosen_sims.max().item()) == pytest.approx(0.45)
    assert chosen_crop.size[0] < 200

    # Case 2: primary crop failed relevance floor (None), smaller box rescues it
    rescued_crop, rescued_conf, _, rescued_sims = engine._refine_multi_detection_crop(
        img,
        (None, 0.85, None, None),
        detections,
        min_detect=0.25,
    )
    assert rescued_crop is not None
    assert rescued_conf == pytest.approx(0.76)
    assert float(rescued_sims.max().item()) == pytest.approx(0.45)


def test_zero_norm_embeddings_and_invalid_geo_prior_raise_or_guard() -> None:
    """Zero-norm vision embeddings never produce NaN; invalid geo_prior_weight raises ValueError."""
    import math
    from unittest.mock import MagicMock

    import torch

    from scripts.infer import AvianInferenceEngine, InferencePrediction, sanitize_species_slug

    # geo_prior_weight < 0 or NaN must raise ValueError
    with pytest.raises(ValueError, match="geo_prior_weight"):
        AvianInferenceEngine(models_dir="/tmp/nonexistent", geo_prior_weight=-0.1)
    with pytest.raises(ValueError, match="geo_prior_weight"):
        AvianInferenceEngine(models_dir="/tmp/nonexistent", geo_prior_weight=float("nan"))

    # Zero-norm vision embedding in _evaluate_detected_crop must not produce NaN
    engine = AvianInferenceEngine.__new__(AvianInferenceEngine)
    engine.device = "cpu"
    engine.preprocess = MagicMock(return_value=torch.zeros(3, 224, 224))
    engine.vision_model = MagicMock(return_value=torch.zeros(1, 512))
    engine.species_embeddings = torch.ones(2, 512) / math.sqrt(512)
    engine.taxonomy = [
        {"id": "sp1", "common": "Sp 1", "scientific": "Sp one", "category": "Birds"},
        {"id": "sp2", "common": "Sp 2", "scientific": "Sp two", "category": "Birds"},
    ]
    engine.non_animal_embeddings = torch.ones(1, 512) / math.sqrt(512)
    engine.geo_prior_weight = 0.0
    engine.regional_checklists = {}

    crop = Image.new("RGB", (64, 64), color=(128, 128, 128))
    _, _, sims = engine._evaluate_detected_crop(crop, 0.9)
    assert sims is None or not torch.isnan(sims).any()

    # InferencePrediction.to_dict()["folder_slug"] must use sanitize_species_slug
    pred = InferencePrediction(
        species_code="sp1",
        common_name="Northern Cardinal / Red-bird",
        scientific_name="Cardinalis cardinalis",
        confidence=0.95,
        category="Birds",
    )
    assert pred.to_dict()["folder_slug"] == sanitize_species_slug("Northern Cardinal / Red-bird")


def test_shared_module_helpers(tmp_path: object) -> None:
    """scripts._shared helpers normalize categories and build deterministic manifests."""
    from pathlib import Path

    from scripts._shared import (
        AssetCategory,
        build_artifact_manifest,
        compute_sha256,
        normalize_category,
    )

    assert normalize_category("aves") == AssetCategory.BIRDS.value
    assert normalize_category("No Subject Detected") == AssetCategory.NO_SUBJECT_DETECTED.value
    assert normalize_category("unrecognized_xyz") == AssetCategory.NO_SUBJECT_DETECTED.value

    d = Path(str(tmp_path))
    f = d / "weights.bin"
    f.write_bytes(b"abc")
    (d / "manifest.json").write_text("{}", encoding="utf-8")
    manifest = build_artifact_manifest(d)
    assert list(manifest.keys()) == ["weights.bin"]
    assert manifest["weights.bin"]["sha256"] == compute_sha256(f)
    assert manifest["weights.bin"]["bytes"] == 3
