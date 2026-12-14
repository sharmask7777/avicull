"""Tests for ``scripts/assert_crate_module_edges.py``."""

from __future__ import annotations

import json
import subprocess
from collections.abc import Callable, Iterable

import pytest

import scripts.assert_crate_module_edges as module
from scripts.assert_crate_module_edges import FROZEN, main, normal_dependency_names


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
    packages: list[object] = [{"name": "avicull", "source": None, "dependencies": deps}]
    if include_other_package:
        packages.append(
            {
                "name": "registry-crate",
                "source": "registry+https://github.com/rust-lang/crates.io-index",
                "dependencies": [_dep("should-not-count", "normal")],
            }
        )
    return {"packages": packages}


def _install_fake_metadata(monkeypatch: pytest.MonkeyPatch, metadata: dict[str, object]) -> None:
    def fake_run(args: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
        del kwargs
        return subprocess.CompletedProcess(args=args, returncode=0, stdout=json.dumps(metadata))

    run_attr: Callable[..., subprocess.CompletedProcess[str]] = fake_run
    monkeypatch.setattr(module.subprocess, "run", run_attr)


def test_exact_match_passes(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _install_fake_metadata(monkeypatch, _metadata(FROZEN))
    assert main([]) == 0
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err == ""


def test_reports_added_dependency(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _install_fake_metadata(monkeypatch, _metadata([*sorted(FROZEN), "added-crate"]))
    assert main([]) == 1
    assert "added-crate" in capsys.readouterr().err


def test_reports_removed_dependency(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _install_fake_metadata(monkeypatch, _metadata(sorted(FROZEN - {"tokio"})))
    assert main([]) == 1
    assert "tokio" in capsys.readouterr().err


def test_dev_and_build_dependencies_are_ignored(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    _install_fake_metadata(
        monkeypatch,
        _metadata(FROZEN, dev=["proptest"], build=["cc"], include_other_package=True),
    )
    assert main([]) == 0


def test_null_kind_is_treated_as_normal(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    _install_fake_metadata(monkeypatch, _metadata(FROZEN, kind=None))
    assert main([]) == 0
    _install_fake_metadata(monkeypatch, _metadata(sorted(FROZEN - {"serde"}), kind=None))
    assert main([]) == 1
    assert "serde" in capsys.readouterr().err


def test_missing_packages_list_raises() -> None:
    with pytest.raises(TypeError, match="packages"):
        normal_dependency_names({})


def test_missing_root_package_raises() -> None:
    with pytest.raises(ValueError, match="root package"):
        normal_dependency_names(
            {"packages": [{"name": "other", "source": "registry+example", "dependencies": []}]}
        )


def test_non_list_dependencies_raises() -> None:
    with pytest.raises(TypeError, match="dependencies"):
        normal_dependency_names(
            {"packages": [{"name": "avicull", "source": None, "dependencies": "nope"}]}
        )


def test_malformed_dependency_entries_are_ignored() -> None:
    metadata: dict[str, object] = {
        "packages": [
            {
                "name": "avicull",
                "source": None,
                "dependencies": [
                    "junk",
                    {"kind": "normal"},
                    {"name": 123, "kind": "normal"},
                    {"name": "serde", "kind": "normal"},
                    {"name": "tokio", "kind": None},
                ],
            },
            "junk-package",
        ]
    }
    assert normal_dependency_names(metadata) == frozenset({"serde", "tokio"})
