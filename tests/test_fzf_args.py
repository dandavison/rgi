"""The fzf command rgi builds, recorded, so that a change to how it is built cannot change it."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from rgi import cli

GOLDEN = Path(__file__).parent / "fixtures" / "fzf-args.json"

CASES = {
    "bare": {"pattern": "", "paths": [], "rg_opts": "", "config_args": ""},
    "pinned": {
        "pattern": "TODO",
        "paths": ["src"],
        "rg_opts": "-i",
        "config_args": "-TT",
        "type_args": "--type-add=T:*_test.go",
    },
}


def built(monkeypatch: pytest.MonkeyPatch, tmp_path: Path, case: dict) -> list[str]:
    monkeypatch.delenv("RGI_VSCODE_PORT", raising=False)
    monkeypatch.delenv("RGI_ALT_EDITOR", raising=False)
    monkeypatch.setattr(cli, "HISTORY_DIR", tmp_path)
    monkeypatch.chdir(tmp_path)
    history = str(cli.history_file_for_cwd())
    return [arg.replace(history, "<history>") for arg in cli.build_rgi_fzf_command(**case)]


@pytest.mark.parametrize("name", sorted(CASES))
def test_fzf_args_are_unchanged(monkeypatch: pytest.MonkeyPatch, tmp_path: Path, name: str) -> None:
    assert built(monkeypatch, tmp_path, CASES[name]) == json.loads(GOLDEN.read_text())[name]
