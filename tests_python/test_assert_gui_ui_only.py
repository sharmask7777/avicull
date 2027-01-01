"""Tests for ``scripts/assert_gui_ui_only.py``."""

from __future__ import annotations

import json
import subprocess
import sys
from collections.abc import Callable, Iterable
from pathlib import Path

import pytest

SCRIPT_PATH = Path(__file__).resolve().parent.parent / "scripts" / "assert_gui_ui_only.py"
CRATES_IO_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"


def _dep(
    name: str,
    kind: object,
    *,
    path: str | None = None,
    source: str | None = CRATES_IO_SOURCE,
    **extra: object,
) -> dict[str, object]:
    dep: dict[str, object] = {"name": name, "kind": kind, "path": path, "source": source}
    dep.update(extra)
    return dep


def _make_manifest(tmp_path: Path, extra: str = "") -> Path:
    gui_dir = tmp_path / "repo" / "avicull_gui"
    gui_dir.mkdir(parents=True, exist_ok=True)
    manifest = gui_dir / "Cargo.toml"
    manifest.write_text(
        "[package]\nname = 'avicull_gui'\n" + extra,
        encoding="utf-8",
    )
    return manifest


def _metadata(
    manifest: Path,
    normal: Iterable[str] | None = None,
    *,
    dev: Iterable[str] = (),
    build: Iterable[str] = (),
    dep_overrides: dict[str, dict[str, object]] | None = None,
    include_other_package: bool = False,
) -> dict[str, object]:
    overrides = dep_overrides or {}
    normal_names = ["gpui", "avicull"] if normal is None else list(normal)
    deps: list[object] = []
    for name in normal_names:
        if name in overrides:
            deps.append(overrides[name])
        elif name == "avicull":
            deps.append(
                _dep(
                    "avicull",
                    None,
                    path=str(manifest.parent.parent),
                    source=None,
                )
            )
        else:
            deps.append(_dep(name, None))
    deps.extend(overrides.get(name, _dep(name, "dev")) for name in dev)
    deps.extend(overrides.get(name, _dep(name, "build")) for name in build)
    packages: list[object] = [
        {
            "name": "avicull_gui",
            "source": None,
            "manifest_path": str(manifest),
            "dependencies": deps,
        }
    ]
    if include_other_package:
        packages.insert(
            0,
            {
                "name": "avicull",
                "source": None,
                "manifest_path": str(manifest.parent.parent / "Cargo.toml"),
                "dependencies": [_dep("rusqlite", "normal")],
            },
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

    manifest = _make_manifest(tmp_path)
    recorded: list[list[str]] = []
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull", "anyhow", "serde", "serde_json", "image"],
            dev=["tempfile", "gpui"],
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


def test_allowed_ui_deps_with_gpui_platform_and_sparse_source_passes(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    sparse = "sparse+https://index.crates.io/"
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "gpui_platform", "avicull", "anyhow", "serde", "serde_json", "image"],
            dep_overrides={"gpui_platform": _dep("gpui_platform", "normal", source=sparse)},
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 0
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err == ""


@pytest.mark.parametrize("forbidden", ["rusqlite", "walkdir", "rayon", "clap"])
@pytest.mark.parametrize("kind", ["normal", "dev", "build"])
def test_forbidden_functional_dep_fails_in_every_kind(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    forbidden: str,
    kind: str,
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    normal = ["gpui", "avicull"]
    kwargs: dict[str, object] = {}
    if kind == "normal":
        normal.append(forbidden)
    elif kind == "dev":
        kwargs["dev"] = [forbidden]
    else:
        kwargs["build"] = [forbidden]
    _install_fake_metadata(monkeypatch, _metadata(manifest, normal, **kwargs))

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert forbidden in captured.err
    assert "forbidden functional crate" in captured.err


def test_unlisted_dev_dependency_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(monkeypatch, _metadata(manifest, dev=["rand"]))

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert "rand (dev): dependency not in dev allowlist" in captured.err


def test_build_dependency_must_be_allowed_normal_dep(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(monkeypatch, _metadata(manifest, build=["cc"]))

    assert main(["--manifest-path", str(manifest)]) == 1
    capture = capsys.readouterr()
    assert "cc (build): dependency not in build allowlist" in capture.err


def test_path_dependency_aliased_to_allowed_name_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    evil = tmp_path / "evil-gpui"
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull"],
            dep_overrides={"gpui": _dep("gpui", "normal", path=str(evil), source=None)},
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert "gpui (normal): path dependencies are not allowed" in captured.err


def test_dev_path_dependency_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            dev=["tempfile"],
            dep_overrides={
                "tempfile": _dep(
                    "tempfile", "dev", path=str(tmp_path / "evil-tempfile"), source=None
                )
            },
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert "tempfile (dev): path dependencies are not allowed" in captured.err


def test_forbidden_dep_renamed_to_allowed_alias_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull"],
            dep_overrides={
                "gpui": _dep("rusqlite", "normal", rename="gpui"),
            },
        ),
    )
    # The overridden entry replaces the allowed `gpui`; no functional crate can
    # hide behind an allowed alias because cargo metadata reports the real name.
    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert "rusqlite (normal): forbidden functional crate" in captured.err


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("git+https://github.com/example/gpui?rev=deadbeef", "must come from crates.io registry"),
        (None, "must come from crates.io registry"),
    ],
)
def test_non_crates_io_source_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    source: str | None,
    expected: str,
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull"],
            dep_overrides={"gpui": _dep("gpui", "normal", source=source)},
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    assert expected in capsys.readouterr().err


def test_avicull_path_dependency_must_point_to_repo_root(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull"],
            dep_overrides={"avicull": _dep("avicull", "normal", path=str(tmp_path / "evil"))},
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert "avicull (normal): must be a path dependency on" in captured.err


def test_avicull_registry_dependency_without_path_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull"],
            dep_overrides={"avicull": _dep("avicull", "normal", path=None, source=None)},
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert "avicull (normal): must be a path dependency on" in captured.err


@pytest.mark.parametrize(
    "override",
    ["[patch.crates-io]", "[replace]", "[ patch.crates-io ]", "[ replace ]"],
)
def test_patch_or_replace_override_in_manifest_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    override: str,
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path, f"\n{override}\ngpui = {{ path = '../evil' }}\n")
    _install_fake_metadata(monkeypatch, _metadata(manifest))

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert override in captured.err
    assert "not allowed" in captured.err


def test_unknown_dependency_kind_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    _install_fake_metadata(
        monkeypatch,
        _metadata(
            manifest,
            ["gpui", "avicull"],
            dep_overrides={"gpui": _dep("gpui", "weird")},
        ),
    )

    assert main(["--manifest-path", str(manifest)]) == 1
    assert "gpui (weird): unknown dependency kind" in capsys.readouterr().err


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


def test_manifest_selection_works_from_nested_cwd(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts import assert_gui_ui_only as module

    manifest = _make_manifest(tmp_path)
    metadata = _metadata(manifest, ["gpui", "avicull"])
    # A second source-less package appears first in metadata; selection must
    # use the requested manifest path rather than grabbing the first package.
    metadata["packages"].insert(
        0,
        {
            "name": "unrelated",
            "source": None,
            "manifest_path": str(tmp_path / "unrelated" / "Cargo.toml"),
            "dependencies": [_dep("rusqlite", "normal")],
        },
    )
    metadata["packages"].insert(0, "skip-non-dict-package")
    metadata["packages"].insert(1, {"name": "no_manifest", "source": None})
    nested = manifest.parent / "nested"
    nested.mkdir(parents=True)
    monkeypatch.chdir(nested)
    _install_fake_metadata(monkeypatch, metadata)

    assert module.main(["--manifest-path", "../Cargo.toml"]) == 0
    assert capsys.readouterr().err == ""


def test_metadata_validation_errors(tmp_path: Path) -> None:
    from scripts.assert_gui_ui_only import declared_dependencies

    manifest = _make_manifest(tmp_path)
    with pytest.raises(TypeError, match="packages list"):
        declared_dependencies({}, manifest)

    with pytest.raises(TypeError, match="dependencies list"):
        declared_dependencies(
            {
                "packages": [
                    {
                        "name": "avicull_gui",
                        "source": None,
                        "manifest_path": str(manifest),
                    }
                ]
            },
            manifest,
        )

    with pytest.raises(ValueError, match="no package for manifest"):
        declared_dependencies(
            {"packages": [{"name": "ext", "source": None, "manifest_path": "/elsewhere"}]},
            manifest,
        )


def test_non_dict_deps_and_malformed_names_are_skipped(tmp_path: Path) -> None:
    from scripts.assert_gui_ui_only import declared_dependencies

    manifest = _make_manifest(tmp_path)
    metadata = {
        "packages": [
            {
                "name": "avicull_gui",
                "source": None,
                "manifest_path": str(manifest),
                "dependencies": [
                    "skip",
                    {"name": 123},
                    _dep("gpui", "normal"),
                ],
            }
        ]
    }
    deps = declared_dependencies(metadata, manifest)
    assert [(dep.name, dep.kind) for dep in deps] == [("gpui", "normal")]


def test_default_manifest_path_used(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from scripts.assert_gui_ui_only import DEFAULT_MANIFEST_PATH, main

    recorded: list[list[str]] = []
    metadata = _metadata(DEFAULT_MANIFEST_PATH, ["gpui", "avicull"])
    _install_fake_metadata(monkeypatch, metadata, recorded)
    assert DEFAULT_MANIFEST_PATH.is_file()
    assert main([]) == 0
    assert recorded[0][-1] == str(DEFAULT_MANIFEST_PATH)


@pytest.mark.parametrize(
    ("config_name", "override"),
    [
        ("config.toml", "[patch.crates-io]"),
        ("config", "[replace]"),
        ("config.toml", "[ patch.crates-io ]"),
    ],
)
def test_patch_or_replace_override_in_cargo_config_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    config_name: str,
    override: str,
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    config_path = manifest.parent / ".cargo" / config_name
    config_path.parent.mkdir(parents=True)
    config_path.write_text(
        f"{override}\ngpui = {{ path = '../evil-gpui' }}\n",
        encoding="utf-8",
    )
    _install_fake_metadata(monkeypatch, _metadata(manifest))

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert str(config_path) in captured.err
    assert override in captured.err
    assert "not allowed" in captured.err


@pytest.mark.parametrize("config_name", ["config.toml", "config"])
def test_source_replace_with_in_cargo_config_fails(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    config_name: str,
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    config_path = manifest.parent / ".cargo" / config_name
    config_path.parent.mkdir(parents=True)
    config_path.write_text(
        '[source.crates-io]\nreplace-with = "vendored-sources"\n\n'
        '[source.vendored-sources]\ndirectory = "vendor"\n',
        encoding="utf-8",
    )
    _install_fake_metadata(monkeypatch, _metadata(manifest))

    assert main(["--manifest-path", str(manifest)]) == 1
    captured = capsys.readouterr()
    assert str(config_path) in captured.err
    assert "replace-with" in captured.err
    assert "not allowed" in captured.err


def test_cargo_config_without_overrides_passes(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    from scripts.assert_gui_ui_only import main

    manifest = _make_manifest(tmp_path)
    config_dir = manifest.parent / ".cargo"
    config_dir.mkdir(parents=True)
    (config_dir / "config.toml").write_text(
        '# replace-with = "ignored-comment"\n'
        "[build]\n"
        'rustflags = ["-C", "split-debuginfo=unpacked"]\n'
        "[source.vendored-sources]\n"
        'directory = "vendor"\n',
        encoding="utf-8",
    )
    _install_fake_metadata(monkeypatch, _metadata(manifest))

    assert main(["--manifest-path", str(manifest)]) == 0
    captured = capsys.readouterr()
    assert captured.out == ""
    assert captured.err == ""
