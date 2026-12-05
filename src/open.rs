//! `_open`: open a file at a given line in the user's editor.

use std::path::Path;
use std::process::Command;

use crate::{expand_tilde, find_executable, is_executable, resolve_absolute_path, Host};

pub fn run(args: &[String], host: &Host) -> Result<i32, Box<dyn std::error::Error>> {
    let raw_file = args.first().map(String::as_str).unwrap_or("");
    let line = args.get(1).map(String::as_str).unwrap_or("");
    let explicit_editor = args.get(2).map(String::as_str).filter(|s| !s.is_empty());

    let file = resolve_absolute_path(&expand_tilde(raw_file));
    let editor = select_editor(explicit_editor);

    // If editor is an absolute path to an executable, invoke it directly as `<editor> <file> <line>`.
    if editor.starts_with('/') && is_executable(Path::new(&editor)) {
        let status = Command::new(&editor).args([&file, line]).status()?;
        return Ok(status.code().unwrap_or(1));
    }

    match editor.as_str() {
        "delta" => {
            let mut cmd = Command::new(&host.delta_exe);
            cmd.arg("tui");
            if !line.is_empty() {
                cmd.args(["--line", line]);
            }
            cmd.arg(&file);
            let status = cmd.status()?;
            Ok(status.code().unwrap_or(1))
        }
        "emacs" | "emacsclient" => {
            if find_executable("emacsclient").is_none() {
                eprintln!(
                    "Error: emacsclient not found. Please ensure Emacs server is running and emacsclient is installed."
                );
                return Ok(1);
            }
            let status = Command::new("emacsclient")
                .args([
                    "--no-wait",
                    "--eval",
                    &format!("(find-file \"{file}\")"),
                    "--eval",
                    &format!("(goto-line {line})"),
                    "--eval",
                    "(recenter-top-bottom)",
                    "--eval",
                    "(select-frame-set-input-focus (selected-frame))",
                    "--eval",
                    "(when (functionp 'pulse-momentary-highlight-one-line) (let ((pulse-delay 0.05)) (pulse-momentary-highlight-one-line (point) 'highlight)))",
                ])
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        "idea" | "intellij" => {
            let status = Command::new("open")
                .arg(format!("idea://open?file={file}&line={line}"))
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        "pycharm" | "charm" => {
            if find_executable("charm").is_none() {
                eprintln!(
                    "Error: PyCharm command 'charm' not found. Please install PyCharm command-line launcher."
                );
                return Ok(1);
            }
            let status = Command::new("charm")
                .args(["--line", line, &file])
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        "vscode" | "code" => {
            let status = Command::new("open")
                .arg(format!("vscode://file/{file}:{line}"))
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        "cursor" => {
            let status = Command::new("open")
                .arg(format!("cursor://file/{file}:{line}"))
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        "helix" | "hx" => {
            if find_executable("hx").is_none() {
                eprintln!("Error: Helix editor 'hx' not found. Please install Helix.");
                return Ok(1);
            }
            let status = Command::new("hx").arg(format!("{file}:{line}")).status()?;
            Ok(status.code().unwrap_or(1))
        }
        "zed" => {
            if find_executable("zed").is_none() {
                eprintln!("Error: Zed editor not found. Please install Zed.");
                return Ok(1);
            }
            let status = Command::new("zed").arg(format!("{file}:{line}")).status()?;
            Ok(status.code().unwrap_or(1))
        }
        "wormhole" => {
            let status = Command::new("wormhole")
                .args(["open", &format!("{file}:{line}")])
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        "vim" => {
            let status = Command::new("vim")
                .args([&format!("+{line}"), &file])
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
        other => {
            if find_executable(other).is_some() {
                let status = Command::new(other)
                    .args([&format!("+{line}"), &file])
                    .status()?;
                Ok(status.code().unwrap_or(1))
            } else {
                eprintln!(
                    "Error: Unknown editor '{other}'. Set RGI_EDITOR or EDITOR to one of:\n  \
                     delta, emacs, idea, pycharm, vscode, cursor, helix, zed, wormhole, vim\n  \
                     or an absolute path to an executable that accepts <file> <line> arguments"
                );
                Ok(1)
            }
        }
    }
}

pub fn select_editor(explicit: Option<&str>) -> String {
    if let Some(ed) = explicit.filter(|s| !s.is_empty()) {
        return ed.to_string();
    }
    if let Ok(ed) = std::env::var("RGI_EDITOR") {
        if !ed.is_empty() {
            return ed;
        }
    }
    if let Ok(ed) = std::env::var("EDITOR") {
        if !ed.is_empty() {
            return ed;
        }
    }
    "delta".to_string()
}
