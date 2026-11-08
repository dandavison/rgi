"""Tests for global replace: the rg-replace CLI and rgi's ctrl-r binding."""

from __future__ import annotations

import os
import shutil
import subprocess
import time
from pathlib import Path

RG_REPLACE = Path(__file__).parent.parent / "src" / "rgi" / "scripts" / "rg-replace"


def rg_replace(cwd: Path, *args: str, stdin: str | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(RG_REPLACE), *args],
        cwd=cwd,
        input=stdin,
        capture_output=True,
        text=True,
        timeout=30,
        env={**os.environ, "RIPGREP_CONFIG_PATH": ""},
    )


def rg_json(cwd: Path, *args: str) -> str:
    return subprocess.run(
        ["rg", "--json", *args],
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=10,
        env={**os.environ, "RIPGREP_CONFIG_PATH": ""},
    ).stdout


def write(path: Path, content: bytes) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content)
    return path


def test_simple_replace_across_files(tmp_path):
    a = write(tmp_path / "a.txt", b"foo\n")
    b = write(tmp_path / "sub" / "b.txt", b"x foo y\n")
    result = rg_replace(tmp_path, "foo", "bar")
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"bar\n"
    assert b.read_bytes() == b"x bar y\n"


def test_file_without_matches_is_not_rewritten(tmp_path):
    write(tmp_path / "a.txt", b"foo\n")
    untouched = write(tmp_path / "b.txt", b"nothing\n")
    os.utime(untouched, (0, 0))
    result = rg_replace(tmp_path, "foo", "bar")
    assert result.returncode == 0, result.stderr
    assert untouched.stat().st_mtime == 0


def test_several_matches_on_one_line_with_longer_replacement(tmp_path):
    a = write(tmp_path / "a.txt", b"foo x foo y foo\n")
    result = rg_replace(tmp_path, "foo", "longer")
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"longer x longer y longer\n"


def test_several_matches_on_one_line_with_shorter_replacement(tmp_path):
    a = write(tmp_path / "a.txt", b"foo x foo y foo\n")
    result = rg_replace(tmp_path, "foo", "f")
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"f x f y f\n"


def test_non_ascii_text(tmp_path):
    a = write(tmp_path / "a.txt", "é foo ü foo\n".encode())
    result = rg_replace(tmp_path, "foo", "bär")
    assert result.returncode == 0, result.stderr
    assert a.read_text() == "é bär ü bär\n"


def test_missing_final_newline_is_preserved(tmp_path):
    a = write(tmp_path / "a.txt", b"x\nfoo")
    result = rg_replace(tmp_path, "foo", "bar")
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"x\nbar"


def test_crlf_line_endings_are_preserved(tmp_path):
    a = write(tmp_path / "a.txt", b"foo\r\nx foo\r\n")
    result = rg_replace(tmp_path, "foo", "bar")
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"bar\r\nx bar\r\n"


def test_replacement_is_literal_text(tmp_path):
    a = write(tmp_path / "a.txt", b"foo\n")
    result = rg_replace(tmp_path, "foo", "$1 $0")
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"$1 $0\n"


def test_extra_args_are_passed_to_rg(tmp_path):
    py = write(tmp_path / "a.py", b"foo\n")
    txt = write(tmp_path / "a.txt", b"foo\n")
    result = rg_replace(tmp_path, "foo", "bar", "-g", "*.py")
    assert result.returncode == 0, result.stderr
    assert py.read_bytes() == b"bar\n"
    assert txt.read_bytes() == b"foo\n"


def test_path_args_restrict_the_search(tmp_path):
    inside = write(tmp_path / "in" / "a.txt", b"foo\n")
    outside = write(tmp_path / "out" / "a.txt", b"foo\n")
    result = rg_replace(tmp_path, "foo", "bar", "in")
    assert result.returncode == 0, result.stderr
    assert inside.read_bytes() == b"bar\n"
    assert outside.read_bytes() == b"foo\n"


def test_stdin_json_with_capture_groups(tmp_path):
    a = write(tmp_path / "a.txt", b"get_foo get_bar\n")
    json = rg_json(tmp_path, "-r", "fetch_$1", r"get_(\w+)")
    result = rg_replace(tmp_path, stdin=json)
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"fetch_foo fetch_bar\n"


def test_stdin_json_multiline_match(tmp_path):
    a = write(tmp_path / "a.txt", b"start\nfoo\nbar\nend\n")
    json = rg_json(tmp_path, "-U", "-r", "baz", r"foo\nbar")
    result = rg_replace(tmp_path, stdin=json)
    assert result.returncode == 0, result.stderr
    assert a.read_bytes() == b"start\nbaz\nend\n"


def test_stdin_json_without_replacement_is_an_error(tmp_path):
    a = write(tmp_path / "a.txt", b"foo\n")
    json = rg_json(tmp_path, "foo")
    result = rg_replace(tmp_path, stdin=json)
    assert result.returncode != 0
    assert "-r" in result.stderr
    assert a.read_bytes() == b"foo\n"


def test_stale_json_is_an_error(tmp_path):
    a = write(tmp_path / "a.txt", b"foo\n")
    json = rg_json(tmp_path, "-r", "bar", "foo")
    a.write_bytes(b"xyz\n")
    result = rg_replace(tmp_path, stdin=json)
    assert result.returncode != 0
    assert a.read_bytes() == b"xyz\n"


def run_rgi_keys(cwd: Path, rgi_args: str, keys: list[list[str]]) -> str:
    """Start rgi in a tmux session, send each group of keys, and return the final screen."""
    rgi_path = shutil.which("rgi")
    assert rgi_path, "rgi not found on PATH; is the package installed?"
    session = f"test-replace-{os.getpid()}"
    socket = f"test-socket-{session}"
    sleep = 2.0 if os.environ.get("CI") == "true" else 1.0

    def tmux(*args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["tmux", "-L", socket, *args], capture_output=True, text=True, timeout=5
        )

    try:
        tmux("new-session", "-d", "-s", session, "-c", str(cwd))
        tmux("send-keys", "-t", session, f"RIPGREP_CONFIG_PATH= {rgi_path} {rgi_args}", "Enter")
        time.sleep(sleep)
        for group in keys:
            tmux("send-keys", "-t", session, *group)
            time.sleep(sleep)
        return tmux("capture-pane", "-t", session, "-p").stdout
    finally:
        tmux("kill-session", "-t", session)
        tmux("kill-server")


def test_rgi_ctrl_r_replaces_all_matches(tmp_path):
    a = write(tmp_path / "a.txt", b"foo x foo\n")
    b = write(tmp_path / "sub" / "b.txt", b"foo\n")
    excluded = write(tmp_path / "c.md", b"foo\n")
    screen = run_rgi_keys(tmp_path, "-g '!*.md' foo .", [["C-r"], ["-l", "bar"], ["Enter"]])
    assert a.read_bytes() == b"bar x bar\n", screen
    assert b.read_bytes() == b"bar\n", screen
    assert excluded.read_bytes() == b"foo\n", screen


def test_rgi_ctrl_r_empty_replacement_cancels(tmp_path):
    a = write(tmp_path / "a.txt", b"foo\n")
    screen = run_rgi_keys(tmp_path, "foo .", [["C-r"], ["Enter"]])
    assert a.read_bytes() == b"foo\n", screen
