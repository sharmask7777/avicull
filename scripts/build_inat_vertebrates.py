#!/usr/bin/env python3
"""Build a local vertebrate species lookup from the iNaturalist DwC-A taxonomy.

Downloads (or reads locally) the official CC0 iNaturalist DarwinCore Archive
(`inaturalist-taxonomy.dwca.zip`) and extracts accepted species-level taxa for
Mammalia, Reptilia, and Amphibia (Aves is already covered by eBird).

Outputs a deterministic, gzip-compressed JSON array at `data/inat_vertebrates.json.gz`
for offline UI autocomplete and category resolution without bloating BioCLIP embeddings.
"""

from __future__ import annotations

import argparse
import csv
import gzip
import io
import json
import logging
import tempfile
import urllib.request
import zipfile
from pathlib import Path

INAT_DWCA_URL = "https://www.inaturalist.org/taxa/inaturalist-taxonomy.dwca.zip"
TARGET_CLASSES = frozenset({"Mammalia", "Reptilia", "Amphibia"})
DEFAULT_OUTPUT = Path("data/inat_vertebrates.json.gz")


def parse_inat_dwca(dwca_path: Path) -> list[dict[str, object]]:
    """Extract accepted species-level Mammalia, Reptilia, and Amphibia from DwC-A."""
    english_names: dict[str, str] = {}
    records: list[dict[str, object]] = []

    with zipfile.ZipFile(dwca_path, "r") as zf:
        names_in_zip = set(zf.namelist())
        if "VernacularNames-english.csv" in names_in_zip:
            with zf.open("VernacularNames-english.csv") as vf:
                reader = csv.DictReader(io.TextIOWrapper(vf, encoding="utf-8", errors="replace"))
                for row in reader:
                    tid = (row.get("id") or row.get("taxonID") or "").strip()
                    vname = (row.get("vernacularName") or "").strip()
                    if tid and vname and tid not in english_names:
                        english_names[tid] = vname

        taxa_file = (
            "taxa.csv"
            if "taxa.csv" in names_in_zip
            else next((n for n in names_in_zip if n.endswith("taxa.csv")), "")
        )
        if not taxa_file:
            raise FileNotFoundError("taxa.csv not found in iNaturalist DwC-A archive")

        with zf.open(taxa_file) as tf:
            reader = csv.DictReader(io.TextIOWrapper(tf, encoding="utf-8", errors="replace"))
            for row in reader:
                cls_name = (row.get("class") or row.get("className") or "").strip()
                if cls_name not in TARGET_CLASSES:
                    continue
                rank = (row.get("taxonRank") or "").strip().lower()
                if rank != "species":
                    continue
                status = (row.get("taxonomicStatus") or "accepted").strip().lower()
                if status and status != "accepted":
                    continue

                raw_id = (row.get("id") or row.get("taxonID") or "").strip()
                sci_name = (row.get("scientificName") or "").strip()
                if not raw_id or not sci_name:
                    continue

                common = (
                    english_names.get(raw_id)
                    or (row.get("vernacularName") or "").strip()
                    or sci_name
                )
                records.append(
                    {
                        "taxon_id": f"inat_{raw_id}",
                        "category": cls_name,
                        "common_name": common,
                        "scientific_name": sci_name,
                        "aliases": [],
                    }
                )

    records.sort(key=lambda r: (str(r["category"]), str(r["common_name"]), str(r["taxon_id"])))
    return records


def download_file(url: str, dest: Path, timeout: float = 30.0) -> None:
    """Download ``url`` atomically to ``dest`` with a timeout and User-Agent header."""
    import os
    import shutil

    dest.parent.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(url, headers={"User-Agent": "avicull/1.0"})
    with (
        urllib.request.urlopen(req, timeout=timeout) as resp,
        tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as tmp,
    ):
        tmp_path = Path(tmp.name)
        shutil.copyfileobj(resp, tmp)
    os.replace(tmp_path, dest)


def main() -> None:
    parser = argparse.ArgumentParser(description="Build iNaturalist vertebrate taxonomy JSON.")
    parser.add_argument(
        "--dwca", type=Path, help="Optional local path to inaturalist-taxonomy.dwca.zip"
    )
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT, help="Output .json.gz path")
    args = parser.parse_args()

    logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")

    dwca_path = args.dwca
    if dwca_path is None:
        dwca_path = Path(tempfile.gettempdir()) / "inaturalist-taxonomy.dwca.zip"
        if not dwca_path.exists():
            logging.info("Downloading %s...", INAT_DWCA_URL)
            download_file(INAT_DWCA_URL, dwca_path)

    logging.info("Parsing %s...", dwca_path)
    records = parse_inat_dwca(dwca_path)
    logging.info("Extracted %d vertebrate species.", len(records))

    args.output.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(records, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    with gzip.open(args.output, "wb", compresslevel=9) as gz:
        gz.write(payload)
    logging.info("Wrote %s (%.1f KB).", args.output, args.output.stat().st_size / 1024)


if __name__ == "__main__":
    main()
