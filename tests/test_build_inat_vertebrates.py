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


def test_parse_inat_dwca_missing_taxa_csv_raises(tmp_path: Path) -> None:
    """parse_inat_dwca raises FileNotFoundError when taxa.csv is absent."""
    import pytest

    dwca_path = tmp_path / "empty.dwca.zip"
    with zipfile.ZipFile(dwca_path, "w") as zf:
        zf.writestr("other.txt", "hello")
    with pytest.raises(FileNotFoundError, match=r"taxa\.csv"):
        parse_inat_dwca(dwca_path)


def test_download_file_atomic_with_user_agent(tmp_path: Path) -> None:
    """download_file sends User-Agent and writes atomically."""
    import io
    from unittest.mock import patch

    from scripts.build_inat_vertebrates import download_file

    dest = tmp_path / "sub" / "archive.zip"
    captured_headers: dict[str, str] = {}

    def fake_urlopen(req: object, timeout: float = 0.0) -> io.BytesIO:
        captured_headers.update(getattr(req, "headers", {}))
        assert timeout == 12.0
        return io.BytesIO(b"zipbytes")

    with patch("urllib.request.urlopen", side_effect=fake_urlopen):
        download_file("https://example.com/test.zip", dest, timeout=12.0)

    assert dest.read_bytes() == b"zipbytes"
    assert any(k.lower() == "user-agent" for k in captured_headers)


def test_main_writes_gzipped_json(tmp_path: Path) -> None:
    """main() parses --dwca and writes gzipped JSON to --output."""
    import gzip
    import json
    import sys
    from unittest.mock import patch

    from scripts.build_inat_vertebrates import main

    dwca_path = tmp_path / "inat.dwca.zip"
    out_path = tmp_path / "out.json.gz"
    taxa_csv = (
        "id,class,taxonRank,taxonomicStatus,scientificName,vernacularName\n"
        "1,Reptilia,species,accepted,Chelonia mydas,Green Sea Turtle\n"
        ",Reptilia,species,accepted,Missing Id,NoId\n"
    )
    with zipfile.ZipFile(dwca_path, "w") as zf:
        zf.writestr("taxa.csv", taxa_csv)

    with patch.object(sys, "argv", ["prog", "--dwca", str(dwca_path), "--output", str(out_path)]):
        main()

    assert out_path.is_file()
    with gzip.open(out_path, "rb") as gz:
        data = json.loads(gz.read().decode("utf-8"))
    assert len(data) == 1
    assert data[0]["taxon_id"] == "inat_1"
