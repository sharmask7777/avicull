"""Tests for scripts/build_inat_vertebrates.py."""

from __future__ import annotations

import zipfile
from pathlib import Path

from scripts.build_inat_vertebrates import parse_inat_dwca


def test_parse_inat_dwca_filters_and_resolves_english_names(tmp_path: Path) -> None:
    dwca_path = tmp_path / "inat.dwca.zip"
    taxa_csv = (
        "id,class,taxonRank,taxonomicStatus,scientificName,vernacularName\n"
        "1,Reptilia,species,accepted,Chelonia mydas,\n"
        "2,Mammalia,species,accepted,Panthera tigris,Tiger\n"
        "3,Amphibia,genus,accepted,Hoplobatrachus,Bullfrog\n"
        "4,Aves,species,accepted,Pavo cristatus,Indian Peafowl\n"
        "5,Reptilia,species,synonym,Testudo graeca,Spur-thighed Tortoise\n"
    )
    vernacular_csv = "id,vernacularName\n1,Green Sea Turtle\n"

    with zipfile.ZipFile(dwca_path, "w") as zf:
        zf.writestr("taxa.csv", taxa_csv)
        zf.writestr("VernacularNames-english.csv", vernacular_csv)

    records = parse_inat_dwca(dwca_path)
    assert len(records) == 2
    assert records[0]["taxon_id"] == "inat_2"
    assert records[0]["category"] == "Mammalia"
    assert records[0]["common_name"] == "Tiger"
    assert records[1]["taxon_id"] == "inat_1"
    assert records[1]["category"] == "Reptilia"
    assert records[1]["common_name"] == "Green Sea Turtle"
