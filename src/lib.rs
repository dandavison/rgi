//! `rgi` — interactive file search via ripgrep, fzf, and delta.

pub mod abbrev_home;
pub mod copy;
pub mod fzf;
pub mod open;
pub mod preview;
pub mod replace;
pub mod shell_scripts;
pub mod switch_mode;
pub mod toggle_pinned;
pub mod vscode;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fzf::{Config, Fzf};

const IMPLICIT_OPTS: &str = "--json";
const PREVIEW_WINDOW: &str = "up,70%,~3,noinfo,+{2}-10";

/// Configuration provided by the host binary (standalone `rgi` or embedded in `delta`).
#[derive(Debug, Clone)]
pub struct Host {
    /// Command prefix fzf invokes for internal callbacks:
    /// e.g. `[current_exe]` standalone, or `[delta_exe, "rg"]` when embedded in `delta`.
    pub callback_argv: Vec<OsString>,
    /// Path to the `delta` executable for file previews (`delta cat`) and grep formatting.
    pub delta_exe: PathBuf,
}

impl Host {
    /// Shell-quoted callback prefix for embedding in fzf action strings.
    pub fn callback_prefix_shell(&self) -> String {
        self.callback_argv
            .iter()
            .map(|a| shell_words::quote(&a.to_string_lossy()).into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Shell-quoted `delta` executable path.
    pub fn delta_exe_shell(&self) -> String {
        shell_words::quote(&self.delta_exe.to_string_lossy()).into_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Command,
    Pattern,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedArgs {
    pub mode: Mode,
    pub vscode_port: Option<String>,
    pub pattern: String,
    pub paths: Vec<String>,
    pub rg_opts: String,
}

/// Optional user-facing overrides supplied by a host (e.g. `delta`'s `[delta "rgi"]` gitconfig).
/// Any `None` field falls back to the corresponding `RGI_*` environment variable or built-in default.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Options {
    /// Overrides `fzf --preview-window` (default: `up,70%,~3,noinfo,+{2}-10`).
    /// Falls back to `RGI_PREVIEW_WINDOW`.
    pub preview_window: Option<String>,
    /// Overrides editor opened on `Enter` (falls back to `RGI_EDITOR` / `EDITOR`).
    pub editor: Option<String>,
    /// Overrides editor opened on `Alt+Enter` (falls back to `RGI_ALT_EDITOR` / `"wormhole"`).
    pub alt_editor: Option<String>,
    /// Extra `fzf` CLI arguments appended after `rgi`'s defaults (shell-split; falls back to `RGI_FZF_OPTS`).
    pub fzf_opts: Option<String>,
    /// If `Some(true)`, show raw syntax-highlighted markdown in previews (falls back to `RGI_PREVIEW_RAW`).
    pub preview_raw: Option<bool>,
    /// Extra delta feature to enable when formatting `rg` results (e.g. `"rgi"`).
    pub delta_feature: Option<String>,
}

/// Options used to build the `fzf` command line.
#[derive(Debug, Clone)]
pub struct FzfBuildParams<'a> {
    pub mode: Mode,
    pub pattern: &'a str,
    pub paths: &'a [String],
    pub rg_opts: &'a str,
    pub config_args: &'a str,
    pub type_args: &'a str,
    pub history_file: &'a str,
    pub vscode_port: Option<&'a str>,
    pub alt_editor: &'a str,
    pub host: &'a Host,
    /// Whether the terminal's background is light, so that fzf uses its light colors.
    pub light: bool,
}

/// fzf passes the second colon-delimited field to preview and open. For
/// unnumbered results such as `git grep`, this can be match text instead.
fn result_line(args: &[String]) -> &str {
    args.get(1)
        .map(String::as_str)
        .filter(|s| {
            s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<std::num::NonZeroUsize>().is_ok()
        })
        .unwrap_or("")
}

/// Whether `arg` is one of `rgi`'s hidden internal callback subcommands invoked by `fzf`.
pub fn is_internal_callback(arg: &str) -> bool {
    matches!(
        arg,
        "_preview"
            | "_switch-mode"
            | "_toggle-pinned"
            | "_open"
            | "_copy"
            | "_replace"
            | "_rg-replace"
            | "_vscode-open"
            | "_abbrev-home"
    )
}

/// Main entry point for `rgi`, usable both standalone and embedded in `delta`.
pub fn run(
    args: impl IntoIterator<Item = OsString>,
    host: Host,
) -> Result<i32, Box<dyn std::error::Error>> {
    run_with_options(args, host, Options::default())
}

/// Entry point for `rgi` with host-supplied configuration overrides (e.g. from `[delta "rgi"]`).
pub fn run_with_options(
    args: impl IntoIterator<Item = OsString>,
    host: Host,
    options: Options,
) -> Result<i32, Box<dyn std::error::Error>> {
    let args: Vec<String> = args
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    if let Some((first, rest)) = args.split_first() {
        match first.as_str() {
            "_preview" => return preview::run(rest, &host),
            "_switch-mode" => return switch_mode::run(rest, &host),
            "_toggle-pinned" => return toggle_pinned::run(),
            "_open" => return open::run(rest, &host),
            "_copy" => return copy::run(rest),
            "_replace" => return replace::run_interactive(rest),
            "_rg-replace" => return replace::run_rg_replace(rest),
            "_vscode-open" => return vscode::run(rest),
            "_abbrev-home" => return abbrev_home::run(),
            _ => {}
        }
    }

    if find_executable("fzf").is_none() {
        return Err("'fzf' not found on PATH; please install fzf".into());
    }
    if find_executable("rg").is_none() {
        return Err("'rg' not found on PATH; please install ripgrep".into());
    }

    let parsed = parse_arguments(&args);

    let ripgrep_config_path = std::env::var("RIPGREP_CONFIG_PATH").unwrap_or_default();
    let (type_args, rg_config_args) = parse_ripgrep_config(&ripgrep_config_path);
    let local_rgi_config = find_rgi_config();
    let config_args = [rg_config_args.as_str(), local_rgi_config.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    let initial_mode = if config_args.is_empty() {
        "inline"
    } else {
        "pinned"
    };
    let state_guard = StateFileGuard::create(initial_mode, &config_args)?;

    let history_file = history_file_for_cwd()?;
    let history_file_str = history_file.to_string_lossy().into_owned();

    let vscode_port = parsed.vscode_port.clone().or_else(|| {
        std::env::var("RGI_VSCODE_PORT")
            .ok()
            .filter(|s| !s.is_empty())
    });
    let alt_editor = options
        .alt_editor
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("RGI_ALT_EDITOR")
                .ok()
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "wormhole".to_string());

    let effective_options = Options {
        preview_window: options
            .preview_window
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("RGI_PREVIEW_WINDOW")
                    .ok()
                    .filter(|s| !s.is_empty())
            }),
        fzf_opts: options
            .fzf_opts
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("RGI_FZF_OPTS").ok().filter(|s| !s.is_empty())),
        ..options
    };

    let fzf_args = build_rgi_fzf_command_with_options(
        &FzfBuildParams {
            mode: parsed.mode,
            pattern: &parsed.pattern,
            paths: &parsed.paths,
            rg_opts: &parsed.rg_opts,
            config_args: &config_args,
            type_args: &type_args,
            history_file: &history_file_str,
            vscode_port: vscode_port.as_deref(),
            alt_editor: &alt_editor,
            host: &host,
            // delta, which renders rgi's results, sets this when it found the terminal's background.
            light: std::env::var("DELTA_TERMINAL_COLOR_MODE").is_ok_and(|mode| mode == "light"),
        },
        &effective_options,
    )?;

    let mut cmd = Command::new(&fzf_args[0]);
    cmd.args(&fzf_args[1..])
        .stdin(Stdio::null())
        .env("RGI_STATE_FILE", &state_guard.path);

    if let Some(ref port) = vscode_port {
        cmd.env("RGI_VSCODE_PORT", port);
    }
    if let Some(ref editor) = effective_options.editor {
        if !editor.is_empty() {
            cmd.env("RGI_EDITOR", editor);
        }
    }
    match effective_options.preview_raw {
        Some(true) => {
            cmd.env("RGI_PREVIEW_RAW", "1");
        }
        Some(false) => {
            cmd.env_remove("RGI_PREVIEW_RAW");
        }
        None => {}
    }

    let status = cmd.status()?;
    Ok(status.code().unwrap_or(1))
}

struct StateFileGuard {
    path: PathBuf,
}

impl StateFileGuard {
    fn create(initial_mode: &str, config_args: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("rgi-pinned-{}.state", std::process::id()));
        fs::write(&path, format!("{initial_mode}|{config_args}"))?;
        Ok(Self { path })
    }
}

impl Drop for StateFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Parse command-line arguments: `rgi [rgi-flags] [rg-options] [pattern] [paths...]`.
pub fn parse_arguments(argv: &[String]) -> ParsedArgs {
    let mut mode = Mode::Command;
    let mut vscode_port: Option<String> = None;
    let mut pattern = String::new();
    let mut paths = Vec::new();
    let mut rg_opts = String::new();

    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--rgi-pattern-mode" {
            mode = Mode::Pattern;
            i += 1;
            continue;
        }
        if arg == "--rgi-command-mode" {
            mode = Mode::Command;
            i += 1;
            continue;
        }
        if arg == "--vscode-port" {
            if i + 1 < argv.len() {
                vscode_port = Some(argv[i + 1].clone());
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(port) = arg.strip_prefix("--vscode-port=") {
            vscode_port = Some(port.to_string());
            i += 1;
            continue;
        }
        if arg.starts_with('-') {
            rg_opts.push(' ');
            rg_opts.push_str(arg);
            i += 1;
            if matches!(
                arg.as_str(),
                "-g" | "--glob" | "-t" | "--type" | "-e" | "--regexp"
            ) && i < argv.len()
            {
                rg_opts.push_str(&format!(" '{}'", argv[i]));
                i += 1;
            }
        } else {
            break;
        }
    }

    if i < argv.len() {
        pattern = argv[i].clone();
        i += 1;
    }
    while i < argv.len() {
        paths.push(argv[i].clone());
        i += 1;
    }

    ParsedArgs {
        mode,
        vscode_port,
        pattern,
        paths,
        rg_opts: rg_opts.trim().to_string(),
    }
}

/// Parse a ripgrep config file into `(type_args, filter_args)`.
pub fn parse_ripgrep_config(config_path: &str) -> (String, String) {
    if config_path.is_empty() || !Path::new(config_path).is_file() {
        return (String::new(), String::new());
    }
    let Ok(contents) = fs::read_to_string(config_path) else {
        return (String::new(), String::new());
    };

    let mut type_args = Vec::new();
    let mut filter_args = Vec::new();
    let mut expecting_type_value = false;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let arg = if line.starts_with('-') {
            line.to_string()
        } else {
            format!("'{line}'")
        };
        if expecting_type_value {
            type_args.push(arg);
            expecting_type_value = false;
        } else if line == "--type-add" {
            type_args.push(arg);
            expecting_type_value = true;
        } else if line.starts_with("--type-add=") {
            type_args.push(arg);
        } else {
            filter_args.push(arg);
        }
    }

    (type_args.join(" "), filter_args.join(" "))
}

/// Return default pinned options from the nearest `.rgi` file at or above cwd.
pub fn find_rgi_config() -> String {
    let Ok(cwd) = std::env::current_dir() else {
        return String::new();
    };
    find_rgi_config_in(&cwd)
}

pub fn find_rgi_config_in(start_dir: &Path) -> String {
    for dir in start_dir.ancestors() {
        let rgi_config = dir.join(".rgi");
        if rgi_config.is_file() {
            if let Ok(text) = fs::read_to_string(&rgi_config) {
                return text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .collect::<Vec<_>>()
                    .join(" ");
            }
        }
    }
    String::new()
}

/// Return the per-directory fzf history file for the current working directory.
pub fn history_file_for_cwd() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp"));
    let cwd = std::env::current_dir()?.canonicalize()?;
    history_file_for_dir(&home.join(".rgi_history.d"), &cwd)
}

pub fn history_file_for_dir(
    history_root: &Path,
    dir: &Path,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let rel = dir.strip_prefix("/").unwrap_or(dir);
    let history_file = history_root.join(rel).join("history");
    if let Some(parent) = history_file.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(history_file)
}

/// Build the initial query string for fzf in command mode.
pub fn build_initial_query(pattern: &str, paths: &[String], rg_opts: &str) -> String {
    if pattern.is_empty() && paths.is_empty() && rg_opts.is_empty() {
        return "rg ".to_string();
    }
    let paths_str = if paths.is_empty() {
        ".".to_string()
    } else {
        paths.join(" ")
    };
    let quoted_pattern = if pattern.is_empty() {
        String::new()
    } else {
        shell_words::quote(pattern).into_owned()
    };
    format!("rg {rg_opts} {quoted_pattern} {paths_str}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Build the complete `fzf` command argv for `rgi`.
pub fn build_rgi_fzf_command(params: &FzfBuildParams<'_>) -> Vec<String> {
    build_rgi_fzf_command_with_options(params, &Options::default())
        .expect("default options are always valid")
}

/// Build the complete `fzf` command argv for `rgi` with optional overrides.
pub fn build_rgi_fzf_command_with_options(
    params: &FzfBuildParams<'_>,
    options: &Options,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let cb = params.host.callback_prefix_shell();
    let base_delta_cmd = format!(
        "{} --grep-output-type classic",
        params.host.delta_exe_shell()
    );
    let delta_cmd = match options.delta_feature.as_deref().filter(|s| !s.is_empty()) {
        Some(feature) => {
            let existing = std::env::var("DELTA_FEATURES").unwrap_or_default();
            let merged = merge_delta_feature(&existing, feature);
            format!(
                "DELTA_FEATURES={} {base_delta_cmd}",
                shell_words::quote(&merged)
            )
        }
        None => base_delta_cmd,
    };
    let quoted_history = shell_words::quote(params.history_file);
    let save_history = format!(
        r#"[[ "$(tail -1 {quoted_history} 2>/dev/null)" != {{q}} ]] && echo {{q}} >> {quoted_history};"#
    );

    let initial_query = match params.mode {
        Mode::Command => build_initial_query(params.pattern, params.paths, params.rg_opts),
        Mode::Pattern => params.pattern.to_string(),
    };
    let initial_footer = params.config_args.to_string();
    let preview_window = options
        .preview_window
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(PREVIEW_WINDOW)
        .to_string();
    let extra_fzf_opts = match options.fzf_opts.as_deref().filter(|s| !s.is_empty()) {
        Some(raw) => {
            shell_words::split(raw).map_err(|e| format!("invalid rgi fzf options {raw:?}: {e}"))?
        }
        None => Vec::new(),
    };
    // Before the user's fzf options, so that a --color in them still applies.
    let fzf_options = params
        .light
        .then(|| "--color=light".to_string())
        .into_iter()
        .chain(extra_fzf_opts)
        .collect();

    let config = Config {
        disabled: true,
        delimiter: ":".to_string(),
        initial_query,
        preview_command: if params.vscode_port.is_some() {
            None
        } else {
            Some(format!("[[ -n {{1}} ]] && {cb} _preview {{1}} {{2}}"))
        },
        preview_window,
        history_file: Some(params.history_file.to_string()),
        footer: initial_footer,
        fzf_options,
        ..Config::default()
    };

    let mut app = Fzf::new(config);

    match params.mode {
        Mode::Command => {
            let reload_transform = shell_scripts::build_reload_transform(
                params.type_args,
                IMPLICIT_OPTS,
                &delta_cmd,
                &cb,
            );
            let start_reload = if params.config_args.is_empty() {
                shell_scripts::build_start_reload_inline(
                    params.type_args,
                    IMPLICIT_OPTS,
                    &delta_cmd,
                    &cb,
                )
            } else {
                shell_scripts::build_start_reload_pinned(
                    params.config_args,
                    params.type_args,
                    IMPLICIT_OPTS,
                    &delta_cmd,
                    &cb,
                )
            };
            let tab_complete = shell_scripts::build_tab_complete();
            let replace_script = shell_scripts::build_replace(params.type_args, IMPLICIT_OPTS, &cb);

            app.bind("start", format!("reload:{start_reload}"), "Initial load");

            if params.pattern.is_empty() && params.paths.is_empty() && params.rg_opts.is_empty() {
                app.bind(
                    "result",
                    format!("transform:{}", shell_scripts::CURSOR_POSITION),
                    "Position cursor",
                );
            } else {
                app.bind("result", "ignore", "Skip cursor positioning");
            }

            app.bind(
                "change",
                format!("transform:{reload_transform}"),
                "Reload on change",
            );

            bind_open_and_common(&mut app, params, &cb, &save_history);

            app.bind(
                "ctrl-\\",
                format!("transform:{cb} _toggle-pinned"),
                "Toggle inline/pinned",
            );
            app.bind(
                "ctrl-r",
                format!("execute({save_history} {replace_script})+transform:{reload_transform}"),
                "Replace all matches",
            );
            app.bind(
                "tab",
                format!("transform-query:{tab_complete}"),
                "Tab completion",
            );
        }
        Mode::Pattern => {
            let pattern_reload = shell_scripts::build_pattern_reload(
                params.type_args,
                params.config_args,
                params.rg_opts,
                params.paths,
                IMPLICIT_OPTS,
                &delta_cmd,
                &cb,
            );
            app.bind("start", format!("reload:{pattern_reload}"), "Initial load");
            app.bind(
                "change",
                format!("reload:{pattern_reload}"),
                "Reload on change",
            );

            bind_open_and_common(&mut app, params, &cb, &save_history);

            let mut switch_cmd = format!("{cb} _switch-mode command {{q}}");
            if !params.rg_opts.is_empty() {
                switch_cmd.push(' ');
                switch_cmd.push_str(params.rg_opts);
            }
            for p in params.paths {
                switch_cmd.push(' ');
                switch_cmd.push_str(&shell_words::quote(p));
            }
            app.bind(
                "tab",
                format!("execute:{switch_cmd}"),
                "Switch to command mode",
            );
        }
    }

    Ok(app.build_args())
}

fn merge_delta_feature(existing: &str, feature: &str) -> String {
    let trimmed = existing.trim();
    if trimmed.is_empty() {
        format!("+{feature}")
    } else if trimmed
        .trim_start_matches('+')
        .split_whitespace()
        .any(|f| f == feature)
    {
        trimmed.to_string()
    } else {
        format!("{trimmed} {feature}")
    }
}

fn bind_open_and_common(app: &mut Fzf, params: &FzfBuildParams<'_>, cb: &str, save_history: &str) {
    let enter_execute = format!("{save_history} {cb} _open {{1}} {{2}}");
    let alt_enter_execute = format!(
        "{save_history} {cb} _open {{1}} {{2}} {}",
        shell_words::quote(params.alt_editor)
    );
    let copy_command = format!("{save_history} {cb} _copy {{q}}");

    if params.vscode_port.is_some() {
        app.bind(
            "focus",
            format!("execute-silent([[ -n {{1}} ]] && {cb} _vscode-open {{1}} {{2}} 0)"),
            "Preview hit in vscode",
        );
        app.bind(
            "enter",
            format!("execute-silent({save_history} {cb} _vscode-open {{1}} {{2}} 1)"),
            "Focus hit in vscode",
        );
    } else {
        app.bind(
            "enter",
            format!("execute:{enter_execute}"),
            "Open in editor",
        );
    }

    app.bind(
        "alt-enter",
        format!("execute:{alt_enter_execute}"),
        format!("Open in {}", params.alt_editor),
    );
    app.bind(
        "ctrl-c",
        format!("execute({copy_command})+abort"),
        "Copy rg command and exit",
    );
}

/// Expand a leading `~/` to `$HOME/`.
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    path.to_string()
}

/// Resolve a relative path to an absolute path, falling back to `cwd.join(path)` if
/// the path does not yet exist on disk.
pub fn resolve_absolute_path(path: &str) -> String {
    let p = Path::new(path);
    if p.is_absolute() {
        return path.to_string();
    }
    if let Ok(canon) = fs::canonicalize(p) {
        return canon.to_string_lossy().into_owned();
    }
    if let Ok(cwd) = std::env::current_dir() {
        return cwd.join(p).to_string_lossy().into_owned();
    }
    path.to_string()
}

/// Search `PATH` for an executable with the given name.
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Return true if `path` is a regular executable file.
pub fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_host() -> Host {
        Host {
            callback_argv: vec![OsString::from("rgi")],
            delta_exe: PathBuf::from("delta"),
        }
    }

    fn embedded_host() -> Host {
        Host {
            callback_argv: vec![OsString::from("/opt/my tools/delta"), OsString::from("rg")],
            delta_exe: PathBuf::from("/opt/my tools/delta"),
        }
    }

    fn find_binding<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
        let prefix = format!("{key}:");
        args.windows(2).find_map(|w| {
            if w[0] == "--bind" && w[1].starts_with(&prefix) {
                Some(w[1].as_str())
            } else {
                None
            }
        })
    }

    #[test]
    fn parse_arguments_handles_rg_opts_pattern_paths_and_rgi_flags() {
        let argv: Vec<String> = vec![
            "--vscode-port",
            "9123",
            "-i",
            "-g",
            "*.rs",
            "TODO",
            "src",
            "tests",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let parsed = parse_arguments(&argv);
        assert_eq!(parsed.mode, Mode::Command);
        assert_eq!(parsed.vscode_port.as_deref(), Some("9123"));
        assert_eq!(parsed.rg_opts, "-i -g '*.rs'");
        assert_eq!(parsed.pattern, "TODO");
        assert_eq!(parsed.paths, vec!["src", "tests"]);
    }

    #[test]
    fn parse_arguments_supports_pattern_mode() {
        let argv: Vec<String> = vec!["--rgi-pattern-mode", "-i", "foo", "src"]
            .into_iter()
            .map(String::from)
            .collect();
        let parsed = parse_arguments(&argv);
        assert_eq!(parsed.mode, Mode::Pattern);
        assert_eq!(parsed.rg_opts, "-i");
        assert_eq!(parsed.pattern, "foo");
        assert_eq!(parsed.paths, vec!["src"]);
    }

    #[test]
    fn build_fzf_args_command_mode_bare() {
        let host = test_host();
        let args = build_rgi_fzf_command(&FzfBuildParams {
            mode: Mode::Command,
            pattern: "",
            paths: &[],
            rg_opts: "",
            config_args: "",
            type_args: "",
            history_file: "/tmp/hist",
            vscode_port: None,
            alt_editor: "wormhole",
            host: &host,
            light: false,
        });

        assert_eq!(args[0], "fzf");
        assert!(args.contains(&"--disabled".to_string()));
        assert!(args.contains(&"rg ".to_string()));
        assert!(args.contains(&"[[ -n {1} ]] && rgi _preview {1} {2}".to_string()));
        assert!(args.contains(&PREVIEW_WINDOW.to_string()));

        assert!(find_binding(&args, "result")
            .unwrap()
            .contains("change-query(rg  .)"));
        assert!(find_binding(&args, "enter")
            .unwrap()
            .contains("rgi _open {1} {2}"));
        assert!(find_binding(&args, "alt-enter")
            .unwrap()
            .contains("rgi _open {1} {2} wormhole"));
        let ctrl_c = find_binding(&args, "ctrl-c").unwrap();
        assert!(ctrl_c.contains("rgi _copy {q}"));
        assert!(ctrl_c.contains("+abort"));
        assert_eq!(
            find_binding(&args, "ctrl-\\").unwrap(),
            "ctrl-\\:transform:rgi _toggle-pinned"
        );
        assert!(find_binding(&args, "ctrl-r")
            .unwrap()
            .contains("rgi _replace"));
        assert!(find_binding(&args, "start")
            .unwrap()
            .contains("rgi _abbrev-home"));
        assert!(find_binding(&args, "tab")
            .unwrap()
            .starts_with("tab:transform-query:"));
    }

    #[test]
    fn build_fzf_args_command_mode_pinned_and_embedded_host() {
        let host = embedded_host();
        let paths = vec!["src".to_string()];
        let args = build_rgi_fzf_command(&FzfBuildParams {
            mode: Mode::Command,
            pattern: "TODO",
            paths: &paths,
            rg_opts: "-i",
            config_args: "-TT",
            type_args: "--type-add=T:*_test.go",
            history_file: "/tmp/hist",
            vscode_port: None,
            alt_editor: "wormhole",
            host: &host,
            light: false,
        });

        assert!(args.contains(&"rg -i TODO src".to_string()));
        assert!(args.contains(&"-TT".to_string()));
        assert_eq!(find_binding(&args, "result").unwrap(), "result:ignore");
        assert!(
            args.contains(&"[[ -n {1} ]] && '/opt/my tools/delta' rg _preview {1} {2}".to_string())
        );
        let start = find_binding(&args, "start").unwrap();
        assert!(start.contains("'/opt/my tools/delta' --grep-output-type classic"));
        assert!(start.contains("'/opt/my tools/delta' rg _abbrev-home"));
        assert!(start.contains("--type-add=T:*_test.go"));
    }

    #[test]
    fn fzf_uses_its_light_colors_in_a_light_terminal_unless_fzf_opts_say_otherwise() {
        let host = test_host();
        let args = |light: bool| {
            build_rgi_fzf_command_with_options(
                &FzfBuildParams {
                    mode: Mode::Command,
                    pattern: "foo",
                    paths: &[],
                    rg_opts: "",
                    config_args: "",
                    type_args: "",
                    history_file: "/tmp/hist",
                    vscode_port: None,
                    alt_editor: "helix",
                    host: &host,
                    light,
                },
                &Options {
                    fzf_opts: Some("--color=hl:red".into()),
                    ..Options::default()
                },
            )
            .unwrap()
        };
        let light = args(true);
        assert_eq!(
            light[light.len() - 2..],
            ["--color=light".to_string(), "--color=hl:red".to_string()]
        );
        assert!(!args(false).contains(&"--color=light".to_string()));
    }

    #[test]
    fn build_fzf_args_with_options_overrides_preview_window_fzf_opts_and_delta_feature() {
        let host = test_host();
        let options = Options {
            preview_window: Some("right,50%,~3".into()),
            fzf_opts: Some("--border=rounded --height=80%".into()),
            delta_feature: Some("rgi".into()),
            ..Options::default()
        };
        let args = build_rgi_fzf_command_with_options(
            &FzfBuildParams {
                mode: Mode::Command,
                pattern: "foo",
                paths: &[],
                rg_opts: "",
                config_args: "",
                type_args: "",
                history_file: "/tmp/hist",
                vscode_port: None,
                alt_editor: "helix",
                host: &host,
                light: false,
            },
            &options,
        )
        .unwrap();

        let pw_idx = args.iter().position(|a| a == "--preview-window").unwrap();
        assert_eq!(args[pw_idx + 1], "right,50%,~3");
        assert_eq!(args[args.len() - 2], "--border=rounded");
        assert_eq!(args[args.len() - 1], "--height=80%");
        let start = find_binding(&args, "start").unwrap();
        assert!(
            start.contains("DELTA_FEATURES=") && start.contains("rgi"),
            "expected DELTA_FEATURES with rgi in start binding:\n{start}"
        );
    }

    #[test]
    fn merge_delta_feature_preserves_existing_and_avoids_duplicates() {
        assert_eq!(merge_delta_feature("", "rgi"), "+rgi");
        assert_eq!(merge_delta_feature("+dark", "rgi"), "+dark rgi");
        assert_eq!(
            merge_delta_feature("side-by-side", "rgi"),
            "side-by-side rgi"
        );
        assert_eq!(merge_delta_feature("+rgi", "rgi"), "+rgi");
    }

    #[test]
    fn build_fzf_args_vscode_port_disables_preview_and_binds_focus_and_enter() {
        let host = test_host();
        let args = build_rgi_fzf_command(&FzfBuildParams {
            mode: Mode::Command,
            pattern: "foo",
            paths: &[],
            rg_opts: "",
            config_args: "",
            type_args: "",
            history_file: "/tmp/hist",
            vscode_port: Some("4567"),
            alt_editor: "wormhole",
            host: &host,
            light: false,
        });

        assert!(!args.contains(&"--preview".to_string()));
        assert_eq!(
            find_binding(&args, "focus").unwrap(),
            "focus:execute-silent([[ -n {1} ]] && rgi _vscode-open {1} {2} 0)"
        );
        assert!(find_binding(&args, "enter")
            .unwrap()
            .contains("rgi _vscode-open {1} {2} 1"));
    }

    #[test]
    fn build_fzf_args_pattern_mode() {
        let host = test_host();
        let paths = vec!["src".to_string()];
        let args = build_rgi_fzf_command(&FzfBuildParams {
            mode: Mode::Pattern,
            pattern: "TODO",
            paths: &paths,
            rg_opts: "-i",
            config_args: "",
            type_args: "",
            history_file: "/tmp/hist",
            vscode_port: None,
            alt_editor: "wormhole",
            host: &host,
            light: false,
        });

        assert!(args.contains(&"TODO".to_string()));
        assert!(find_binding(&args, "start")
            .unwrap()
            .contains("rg --json -i -- {q} src"));
        assert!(find_binding(&args, "change")
            .unwrap()
            .contains("rg --json -i -- {q} src"));
        assert_eq!(
            find_binding(&args, "tab").unwrap(),
            "tab:execute:rgi _switch-mode command {q} -i src"
        );
    }

    #[test]
    fn parse_ripgrep_config_splits_types_and_filters() {
        let dir = tempfile::tempdir().unwrap();
        let rc = dir.path().join(".ripgreprc");
        fs::write(
            &rc,
            "# comment\n--type-add\nT:*_test.go\n--type-add=M:*.md\n--smart-case\n-g\n!*.lock\n",
        )
        .unwrap();
        let (types, filters) = parse_ripgrep_config(rc.to_str().unwrap());
        assert_eq!(types, "--type-add 'T:*_test.go' --type-add=M:*.md");
        assert_eq!(filters, "--smart-case -g '!*.lock'");
    }

    #[test]
    fn find_rgi_config_walks_up_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".rgi"), "# defaults\n-i\n-g '!*.lock'\n").unwrap();
        let nested = dir.path().join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(find_rgi_config_in(&nested), "-i -g '!*.lock'");
    }
}
