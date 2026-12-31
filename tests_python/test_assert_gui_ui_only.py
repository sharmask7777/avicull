"""Tests for ``scripts/assert_gui_ui_only.py``."""

from __future__ import annotations

import json
import subprocess
import sys
from collections.abc import Callable, Iterable
from pathlib import Path

import pytest

SCRIPT_PATH = Path(__file__).resolve().parent.parent / "scripts" / "assert_gui_ui_only.py"


def _dep(name: str, kind: object) -> dict[str, object]:
    return {"name": name, "kind": kind}


def _metadata(
    normal: Iterable[str] = (),
    *,
    dev: Iterable[str] = (),
    build: Iterable[str] = (),
    kind: object = "normal",
    include_other_package: bool = False,
) -> dict[str, object]:
    deps: list[object] = [_dep(name, kind) for name in normal]
    deps.extend(_dep(name, "dev") for name in dev)
    deps.extend(_dep(name, "build") for name in build)
    packages: list[object] = [{"name": "avicull_gui", "source": None, "dependencies": deps}]
    if include_other_package:
        packages.append(
            {
                "name": "avicull",
                "source": "registry+https://github.com/rust-lang/crates.io-index",
                "dependencies": [_dep("rusqlite", "normal")],
            }
        )
    return {"packages": packages}


def _install_fake_metadata(
    monkeypatch: pytest.MonkeyPatch,
    metadata: dict[str, object],
    recorded_args: list[list[str]] | None = None,
) -> None:
    import scripts.assert_gui_ui_only as module

    def fake_run(args: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        del kwargs
        if recorded_args is not None:
            recorded_args.append(args)
        return subprocess.CompletedProcess(args=args, returncode=0, stdout=json.dumps(metadata))

    run_attr: Callable[..., subprocess.CompletedProcess[str]] = fake_run
    monkeypatch.setattr(module.subprocess, "run", run_attr)


def test_allowed_ui_deps_pass(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = tmp_path / "Cargo.toml"
    manifest.write_text("[package]\nname = 'avicull_gui'\n", encoding="utf-8")
    recorded: list[list[str]] = []
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            ["gpui", "avicull", "anyhow", "serde", "serde_json", "image"],
            dev=["tempfile"],
            build=["cc"],
            include_other_package=True,
        ),
        recorded,
    )

    assert main(["--manifest-path", str(manifest)]) == 0
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err == ""
    assert recorded == [
        [
            "cargo",
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
            str(manifest),
        ]
    ]


def test_allowed_ui_deps_with_gpui_platform_passes(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = tmp_path / "Cargo.toml"
    manifest.write_text("[package]\nname = 'avicull_gui'\n", encoding="utf-8")
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            ["gpui", "gpui_platform", "avicull", "anyhow", "serde", "serde_json", "image"],
            kind=None,
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 0
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err == ""


@pytest.mark.parametrize("forbidden", ["rusqlite", "walkdir", "rayon", "clap"])
def test_forbidden_functional_dep_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    forbidden: str,
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = tmp_path / "Cargo.toml"
    manifest.write_text("[package]\nname = 'avicull_gui'\n", encoding="utf-8")
    _install_fake_metadata(
        monkeypatch,
        _metadata(["gpui", "avicull", "anyhow", forbidden]),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert forbidden in captured.err


def test_missing_manifest_exits_2(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    missing = tmp_path / "does_not_exist" / "Cargo.toml"
    assert main(["--manifest-path", str(missing)]) == 2
    assert str(missing) in capsys.readouterr().err

    completed = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "--manifest-path", str(missing)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert completed.returncode == 2
    assert str(missing) in completed.stderr


def test_metadata_validation_errors() -> None:
    from scripts.assert_gui_ui_only import normal_dependency_names

    with pytest.raises(TypeError, match="packages list"):
        normal_dependency_names({})

    with pytest.raises(TypeError, match="dependencies list"):
        normal_dependency_names({"packages": [{"name": "avicull_gui", "source": None}]})

    with pytest.raises(ValueError, match="root package"):
        normal_dependency_names({"packages": [{"name": "ext", "source": "registry+foo"}]})

    non_dict_pkg = {
        "packages": [
            {
                "name": "avicull_gui",
                "source": None,
                "dependencies": ["skip", _dep("gpui", "normal")],
            }
        ]
    }
    assert normal_dependency_names(non_dict_pkg) == frozenset({"gpui"})


def test_default_manifest_path_used(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from scripts.assert_gui_ui_only import DEFAULT_MANIFEST_PATH, main

    recorded: list[list[str]] = []
    _install_fake_metadata(monkeypatch, _metadata(["gpui", "avicull"]), recorded)
    assert main([]) == 0
    assert recorded[0][-1] == str(DEFAULT_MANIFEST_PATH)
