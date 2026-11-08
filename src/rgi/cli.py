"""
rgi - Interactive ripgrep with fzf.

This is the main entry point for rgi. It operates in "command mode" where
the fzf query line IS the ripgrep command being constructed.

Architecture:
- Framework layer (rgi.fzfui): Generic fzf UI framework (mirrors standalone fzfui)
- Shell scripts layer (rgi.shell_scripts): Bash script templates
- Application layer (this module): rgi-specific logic and configuration
"""

from __future__ import annotations

import atexit
import os
import shlex
import subprocess
import sys
from pathlib import Path

from rgi.fzfui import App, Config, default_bindings
from rgi.shell_scripts import (
    CURSOR_POSITION,
    build_reload_transform,
    build_replace,
    build_start_reload_inline,
    build_start_reload_pinned,
    build_tab_complete,
)

# =============================================================================
# Constants
# =============================================================================

HISTORY_DIR = Path.home() / ".rgi_history.d"
IMPLICIT_OPTS = "--json"
DELTA_CMD = "delta --grep-output-type classic"


def history_file_for_cwd() -> Path:
    """Return the per-directory fzf history file for the current working directory."""
    history_file = HISTORY_DIR / Path.cwd().resolve().relative_to("/") / "history"
    history_file.parent.mkdir(parents=True, exist_ok=True)
    return history_file


# =============================================================================
# Argument Parsing (Application Layer)
# =============================================================================


def parse_arguments(argv: list[str]) -> tuple[str, list[str], str]:
    """Parse command-line arguments into pattern, paths, and rg options.

    The argument format is: rgi [rg-options] [pattern] [paths...]

    Args:
        argv: Command-line arguments (excluding the program name)

    Returns:
        Tuple of (pattern, paths, rg_opts_string)
    """
    pattern = ""
    paths = []
    rg_opts = ""

    i = 0
    while i < len(argv):
        if argv[i].startswith("-"):
            opt = argv[i]
            rg_opts += f" {opt}"
            i += 1
            # Handle options that take a value argument
            if opt in ["-g", "--glob", "-t", "--type", "-e", "--regexp"] and i < len(argv):
                rg_opts += f" '{argv[i]}'"
                i += 1
        else:
            break

    if i < len(argv):
        pattern = argv[i]
        i += 1
    while i < len(argv):
        paths.append(argv[i])
        i += 1

    return pattern, paths, rg_opts.strip()


def parse_ripgrep_config(config_path: str) -> tuple[str, str]:
    """Parse ripgrep config file into type definitions and filters.

    Type definitions are vocabulary rather than filters: they are always in
    effect, and there is nothing to gain from showing them in the footer or
    letting the user toggle them inline.

    Args:
        config_path: Path to the ripgrep config file

    Returns:
        Tuple of (type_args, filter_args), each a space-separated string
    """
    if not config_path or not os.path.isfile(config_path):
        return "", ""

    type_args: list[str] = []
    filter_args: list[str] = []
    expecting_type_value = False

    with open(config_path, "r") as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            arg = line if line.startswith("-") else f"'{line}'"
            if expecting_type_value:
                type_args.append(arg)
                expecting_type_value = False
            elif line == "--type-add":
                type_args.append(arg)
                expecting_type_value = True
            elif line.startswith("--type-add="):
                type_args.append(arg)
            else:
                filter_args.append(arg)

    return " ".join(type_args), " ".join(filter_args)


def find_rgi_config() -> str:
    """Return default pinned options from the nearest .rgi file at or above cwd.

    Unlike RIPGREP_CONFIG_PATH, which ripgrep only reads from a single global
    location, this gives a repository its own default filters.

    Returns:
        Space-separated string of options, empty if no .rgi file is found
    """
    for directory in [Path.cwd(), *Path.cwd().parents]:
        rgi_config = directory / ".rgi"
        if rgi_config.is_file():
            lines = rgi_config.read_text().splitlines()
            return " ".join(
                line.strip() for line in lines if line.strip() and not line.strip().startswith("#")
            )
    return ""


# =============================================================================
# fzf Configuration (Application Layer)
# =============================================================================


def build_initial_query(pattern: str, paths: list[str], rg_opts: str) -> str:
    """Build the initial query string for fzf.

    Args:
        pattern: Search pattern
        paths: List of paths to search
        rg_opts: Ripgrep options string

    Returns:
        The initial query to display in fzf
    """
    paths_str = " ".join(paths) if paths else "."
    quoted_pattern = shlex.quote(pattern) if pattern else ""
    full_command = " ".join(f"rg {rg_opts} {quoted_pattern} {paths_str}".split())

    # When no args, start with just "rg " - we'll add default path later
    if not pattern and not paths and not rg_opts:
        full_command = "rg "

    return full_command


def create_state_file(initial_mode: str, config_args: str) -> Path:
    """Create the state file for mode toggling.

    State tracks: mode (pinned/inline) and pinned options.
    Format: mode|pinned_options

    Args:
        initial_mode: Either "pinned" or "inline"
        config_args: The config arguments to store

    Returns:
        Path to the state file
    """
    state_file = Path(f"/tmp/rgi-pinned-{os.getpid()}.state")
    state_file.write_text(f"{initial_mode}|{config_args}")
    os.environ["RGI_STATE_FILE"] = str(state_file)

    # Clean up on exit
    atexit.register(lambda: state_file.unlink(missing_ok=True))

    return state_file


def build_rgi_fzf_command(
    pattern: str,
    paths: list[str],
    rg_opts: str,
    config_args: str,
    type_args: str = "",
) -> list[str]:
    """Build the complete fzf command for rgi.

    This is where the application layer configures the framework layer.

    Args:
        pattern: Search pattern
        paths: List of paths to search
        rg_opts: Ripgrep options string
        config_args: Pinned options, shown in the footer and toggleable
        type_args: Type definitions, always applied and never displayed

    Returns:
        List of fzf command arguments
    """
    initial_query = build_initial_query(pattern, paths, rg_opts)
    initial_footer = config_args if config_args else ""

    # Build shell scripts
    reload_transform = build_reload_transform(type_args, IMPLICIT_OPTS, DELTA_CMD)

    if config_args:
        start_reload = build_start_reload_pinned(config_args, type_args, IMPLICIT_OPTS, DELTA_CMD)
    else:
        start_reload = build_start_reload_inline(type_args, IMPLICIT_OPTS, DELTA_CMD)

    tab_complete = build_tab_complete()
    replace = build_replace(type_args, IMPLICIT_OPTS)

    # History-aware enter action
    history_file = str(history_file_for_cwd())
    save_history = (
        f'[[ "$(tail -1 {history_file} 2>/dev/null)" != {{q}} ]] && echo {{q}} >> {history_file};'
    )
    enter_execute = f"{save_history} open-in-editor {{1}} {{2}}"
    alt_editor = os.environ.get("RGI_ALT_EDITOR", "wormhole")
    alt_enter_execute = f"{save_history} open-in-editor {{1}} {{2}} {alt_editor}"
    copy_command = f"{save_history} rgi-copy-command {{q}}"

    # VSCode integration: when RGI_VSCODE_PORT is set (by the vscode-etc
    # extension), the editor above the terminal acts as the preview, so fzf's
    # own preview window is disabled and the selected hit is pushed to the
    # extension's localhost RPC server on every cursor move and on RET.
    vscode_port = os.environ.get("RGI_VSCODE_PORT", "")

    # Configure fzf using the framework
    config = Config(
        disabled=True,
        delimiter=":",
        initial_query=initial_query,
        preview_command=None if vscode_port else "[[ -n {1} ]] && rgi-preview {1} {2}",
        preview_window="up,70%,~3,noinfo,+{2}-10",
        history_file=history_file,
        footer=initial_footer,
        bindings=default_bindings(),
    )

    # Build command with App (mirrors fzfui.App)
    app = App(config)

    # Add rgi-specific actions
    app.action("start", f"reload:{start_reload}", "Initial load")

    # Cursor positioning on startup (only when no pattern given)
    if not pattern and not paths and not rg_opts:
        app.action("result", f"transform:{CURSOR_POSITION}", "Position cursor")
    else:
        app.action("result", "ignore", "Skip cursor positioning")

    app.action("change", f"transform:{reload_transform}", "Reload on change")
    if vscode_port:
        app.action(
            "focus",
            "execute-silent([[ -n {1} ]] && rgi-vscode-open {1} {2} 0)",
            "Preview hit in vscode",
        )
        app.action(
            "enter",
            f"execute-silent({save_history} rgi-vscode-open {{1}} {{2}} 1)",
            "Focus hit in vscode",
        )
    else:
        app.action("enter", f"execute:{enter_execute}", "Open in editor")
    app.action("alt-enter", f"execute:{alt_enter_execute}", f"Open in {alt_editor}")
    app.action("ctrl-c", f"execute({copy_command})+abort", "Copy rg command and exit")
    app.action("ctrl-\\", "transform:rgi-toggle-pinned", "Toggle inline/pinned")
    app.action(
        "ctrl-r",
        f"execute({save_history} {replace})+transform:{reload_transform}",
        "Replace all matches",
    )
    app.action("tab", f"transform-query:{tab_complete}", "Tab completion")

    return app.build_args()


# =============================================================================
# Main Entry Point
# =============================================================================


def main() -> None:
    """Main entry point for rgi."""
    script_dir = str(Path(__file__).resolve().parent / "scripts")
    os.environ["PATH"] = f"{script_dir}:{os.environ.get('PATH', '')}"

    # Parse arguments
    pattern, paths, rg_opts = parse_arguments(sys.argv[1:])

    # Parse ripgrep config, then layer this directory's .rgi defaults on top
    ripgrep_config_path = os.environ.get("RIPGREP_CONFIG_PATH", "")
    type_args, config_args = parse_ripgrep_config(ripgrep_config_path)
    config_args = " ".join(filter(None, [config_args, find_rgi_config()]))

    # Create state file for toggle feature
    initial_mode = "pinned" if config_args else "inline"
    create_state_file(initial_mode, config_args)

    # Build and run fzf command
    fzf_args = build_rgi_fzf_command(pattern, paths, rg_opts, config_args, type_args)
    fzf_cmd_str = " ".join(shlex.quote(arg) for arg in fzf_args)

    # Run fzf with empty input (command mode doesn't use item list)
    sys.exit(subprocess.call(f'echo "" | {fzf_cmd_str}', shell=True, executable="/bin/bash"))


if __name__ == "__main__":
    main()
