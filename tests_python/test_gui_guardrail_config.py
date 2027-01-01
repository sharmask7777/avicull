"""Static guardrail tests for the pure-UI GPUI workspace configuration."""

from __future__ import annotations

import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
GUI_DIR = REPO_ROOT / "avicull_gui"

REQUIRED_DISALLOWED_METHODS = frozenset(
    {
        "std::fs::rename",
        "std::fs::hard_link",
        "std::fs::remove_file",
        "std::fs::remove_dir",
        "std::fs::remove_dir_all",
        "std::fs::copy",
        "std::fs::write",
        "std::fs::create_dir",
        "std::fs::create_dir_all",
        "std::fs::set_permissions",
        "std::fs::OpenOptions::open",
        "std::fs::File::create",
        "std::os::unix::fs::symlink",
        "std::os::unix::fs::hard_link",
        "std::process::Command::new",
    }
)


def _clippy_entries(section: str) -> set[str]:
    text = (GUI_DIR / "clippy.toml").read_text(encoding="utf-8")
    match = re.search(rf"{re.escape(section)}\s*=\s*\[(.*?)\]", text, re.S)
    assert match is not None, f"missing {section} in avicull_gui/clippy.toml"
    return set(re.findall(r'path\s*=\s*"([^"]+)"', match.group(1)))


def test_clippy_disallowed_methods_cover_filesystem_and_process_mutations() -> None:
    entries = _clippy_entries("disallowed-methods")
    missing = REQUIRED_DISALLOWED_METHODS - entries
    assert not missing, f"clippy.toml missing disallowed methods: {sorted(missing)}"


def test_clippy_disallowed_types_cover_sqlite() -> None:
    entries = _clippy_entries("disallowed-types")
    assert "rusqlite::Connection" in entries


def test_gui_cargo_lints_enforce_safety_floor() -> None:
    cargo_toml = (GUI_DIR / "Cargo.toml").read_text(encoding="utf-8")
    assert re.search(r'\[lints\.rust\][^\[]*unsafe_code\s*=\s*"deny"', cargo_toml, re.S)
    clippy_block = re.search(r"\[lints\.clippy\](.*?)(?:\n\[|\Z)", cargo_toml, re.S)
    assert clippy_block is not None
    lints = clippy_block.group(1)
    for lint in (
        "disallowed_methods",
        "disallowed_types",
        "unwrap_used",
        "expect_used",
        "panic",
        "todo",
    ):
        assert re.search(rf'{lint}\s*=\s*"deny"', lints), f"missing {lint} deny"


def test_nested_gui_lockfile_tracks_root_version() -> None:
    root_cargo = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    version_match = re.search(r'^version\s*=\s*"([^"]+)"', root_cargo, re.M)
    assert version_match is not None
    expected = version_match.group(1)

    lock = (GUI_DIR / "Cargo.lock").read_text(encoding="utf-8")
    block = re.search(r'\[\[package\]\]\nname = "avicull"\nversion = "([^"]+)"', lock)
    assert block is not None, "avicull package missing from avicull_gui/Cargo.lock"
    assert block.group(1) == expected


def test_gui_docs_and_cli_descriptor_count_match() -> None:
    descriptors = (REPO_ROOT / "src" / "cli_descriptors.rs").read_text(encoding="utf-8")
    descriptor_ids = set(re.findall(r"id:\s*CommandId::(\w+)", descriptors))
    assert len(descriptor_ids) == 15, sorted(descriptor_ids)

    readme = (REPO_ROOT / "README.md").read_text(encoding="utf-8")
    assert "all 14 active" not in readme
    assert "all 15 active" in readme
